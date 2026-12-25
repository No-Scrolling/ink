use crate::glyph_atlas::{
    AtlasLocation, AtlasSpace, CachedGlyph, CachedMask, GlyphAtlas, MAX_PAGES, MaskUpload,
};
use crate::gpu;
#[cfg(feature = "perf")]
use std::time::Instant;
use std::{
    borrow::Cow,
    ops::Range,
};

use ink_protocol::hash_map::{FxHashMap, FxHashSet};
#[cfg(any(feature = "image", not(target_os = "android")))]
use ink_error::{Context, error};
use ink_error::Result;
use bytemuck::{Pod, Zeroable};
use ink_core::{
    Colour, ImageAssetEncoding, ImageData, ImageFit, ImageRun, Rect, Scene, SmolStr,
    FontWeight, TextAlign, TextRun, is_emoji_grapheme, primary_font, tabular_digit_width,
    visual_styled_text_width,
};
#[cfg(feature = "perf")]
use ink_core::{PerfTraceSection, perf_trace_counter};

use crate::system_glyph::{
    ATLAS_SIZE as SYSTEM_GLYPH_ATLAS_SIZE, CachedSystemGlyph, SystemGlyphAtlas, SystemGlyphRequest,
};

const MAX_QUADS: usize = 64;
const MAX_GLYPHS: usize = 512;
const IMAGE_CACHE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
struct QuadInstance {
    rect: [f32; 4],
    colour: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
struct LineInstance {
    ends: [f32; 4],
    clip: [f32; 4],
    colour: [f32; 4],
    /// Radius in pixels, then the pixel-to-clip-space scale.
    shape: [f32; 4],
}

#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
struct TextInstance {
    rect: [f32; 4],
    uv: [f32; 4],
    colour: [f32; 4],
    /// Page origin and reciprocal page size. A zero scale marks ordinary UVs.
    atlas_transform: [f32; 4],
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct TransformUniform {
    translation: [f32; 4],
}

/// Instances of one type and their GPU buffer, which only changed instances are written to.
/// Every instance attribute is a vec4, so one copy of the code serves all types.
struct InstanceBuffer {
    buffer: Option<gpu::Buffer>,
    capacity: usize,
    stride: usize,
    snapshot: Vec<[u32; 4]>,
    /// Whether the instances differ from those of the last frame compared.
    changed: bool,
}

impl InstanceBuffer {
    #[cfg(feature = "perf")]
    fn capacity_bytes(&self) -> usize {
        self.capacity * self.stride * 16
    }

    #[cfg(feature = "perf")]
    fn snapshot_capacity_bytes(&self) -> usize {
        self.snapshot.capacity() * 16
    }

    fn new<T: Pod>(device: &gpu::Device, capacity: usize) -> Self {
        Self {
            buffer: Some(device.buffer(capacity * size_of::<T>(), false)),
            capacity,
            ..Self::lazy::<T>()
        }
    }

    fn lazy<T: Pod>() -> Self {
        Self {
            buffer: None,
            capacity: 0,
            stride: size_of::<T>() / 16,
            snapshot: Vec::new(),
            changed: false,
        }
    }

    fn buffer(&self) -> &gpu::Buffer {
        self.buffer
            .as_ref()
            .expect("instances uploaded before drawing")
    }

    fn write<T: Pod>(&mut self, device: &gpu::Device, queue: &gpu::Queue, instances: &[T]) -> usize {
        debug_assert_eq!(size_of::<T>(), self.stride * 16);
        self.write_vectors(device, queue, bytemuck::cast_slice(instances))
    }

    fn write_vectors(&mut self, device: &gpu::Device, queue: &gpu::Queue, vectors: &[[u32; 4]]) -> usize {
        let count = vectors.len() / self.stride;
        let resized = count > self.capacity;
        if resized {
            self.capacity = count.next_power_of_two();
            self.buffer = Some(device.buffer(self.capacity * self.stride * 16, false));
        }
        let start = if resized {
            0
        } else {
            let first = self.snapshot
                .iter()
                .zip(vectors)
                .position(|(current, next)| current != next)
                .unwrap_or(self.snapshot.len().min(vectors.len()));
            first - first % self.stride
        };
        let end = if resized || self.snapshot.len() != vectors.len() {
            vectors.len()
        } else {
            self.snapshot
                .iter()
                .zip(vectors)
                .rposition(|(current, next)| current != next)
                .map_or(start, |index| (index + 1).next_multiple_of(self.stride))
        };
        self.changed |= start < end || self.snapshot.len() != vectors.len();
        let uploaded_bytes = if start < end {
            queue.write_buffer(
                self.buffer(),
                (start * 16) as u64,
                bytemuck::cast_slice(&vectors[start..end]),
            );
            (end - start) * 16
        } else {
            0
        };
        self.snapshot.clear();
        self.snapshot.extend_from_slice(vectors);
        uploaded_bytes
    }
}

#[derive(Default)]
struct PreparedScene {
    revision: u64,
    image_revision: u64,
    width: u32,
    height: u32,
    ready: bool,
    quads: Vec<ink_core::Quad>,
    lines: Vec<ink_core::Line>,
    #[cfg(any(feature = "image", not(target_os = "android")))]
    images: Vec<PreparedImageRun>,
    #[cfg(any(feature = "image", not(target_os = "android")))]
    preloaded_images: Vec<(u64, u64)>,
    quad_fixed: Range<u32>,
    quad_scroll: Range<u32>,
    line_fixed: Range<u32>,
    line_scroll: Range<u32>,
    text: TextPlan,
    previous_text: Option<TextPlan>,
    #[cfg(any(feature = "image", not(target_os = "android")))]
    image_draws: Vec<ImageDraw>,
    text_runs: Vec<PreparedTextRun>,
}

#[derive(Default)]
struct TextPlan {
    runs: Vec<TextRun>,
    masks: Vec<PreparedMaskRun>,
    pages: [u64; MAX_PAGES],
    instances: Vec<TextInstance>,
    draws: Vec<TextDraw>,
    system_instances: Vec<TextInstance>,
    system_draws: Vec<SystemGlyphDraw>,
    atlas_batches: Vec<Vec<MaskUpload>>,
}

impl TextPlan {
    fn matches(&self, scene: &Scene) -> bool {
        self.runs == scene.text && prepared_masks_match(&self.masks, &scene.masks)
    }

    fn can_revisit(&self) -> bool {
        self.atlas_batches.is_empty()
            && self.system_draws.is_empty()
            && self.runs.len() + self.masks.len() <= MAX_GLYPHS
            && self.instances.len() <= MAX_GLYPHS
    }
}

#[derive(Clone, Copy, PartialEq)]
struct PreparedMaskRun {
    id: u64,
    rect: Rect,
    clip: Rect,
    colour: Colour,
    scrolling: bool,
}

impl From<&ink_core::MaskRun> for PreparedMaskRun {
    fn from(run: &ink_core::MaskRun) -> Self {
        Self {
            id: run.mask.id,
            rect: run.rect,
            clip: run.clip,
            colour: run.colour,
            scrolling: run.scrolling,
        }
    }
}

#[cfg(any(feature = "image", not(target_os = "android")))]
#[derive(Clone, Copy, PartialEq)]
struct PreparedImageRun {
    avatar: Option<bool>,
    id: u64,
    generation: u64,
    zoom_id: Option<usize>,
    rect: Rect,
    clip: Rect,
    fit: ImageFit,
    scrolling: bool,
    transform: ink_core::ImageTransform,
}

#[cfg(any(feature = "image", not(target_os = "android")))]
impl From<&ImageRun> for PreparedImageRun {
    fn from(run: &ImageRun) -> Self {
        Self {
            avatar: run.avatar,
            id: run.image.id(),
            generation: run.image.generation(),
            zoom_id: run.zoom_id,
            rect: run.rect,
            clip: run.clip,
            fit: run.fit,
            scrolling: run.scrolling,
            transform: run.transform,
        }
    }
}

struct PreparedTextRun {
    run: TextRun,
    text: Vec<AtlasInstance>,
    pages: [u64; MAX_PAGES],
    system_glyphs: Vec<SystemGlyphInstances>,
}

struct AtlasInstance {
    location: AtlasLocation,
    instance: TextInstance,
}

struct TextDraw {
    location: AtlasLocation,
    instances: Range<u32>,
    scrolling: bool,
}

struct TextGeometry {
    runs: Vec<PreparedTextRun>,
    instances: Vec<TextInstance>,
    draws: Vec<TextDraw>,
}

impl TextGeometry {
    fn push(&mut self, location: AtlasLocation, instance: TextInstance, scrolling: bool) {
        let start = self.instances.len() as u32;
        self.instances.push(instance);
        if let Some(draw) = self.draws.last_mut()
            && draw.location == location
            && draw.scrolling == scrolling
        {
            draw.instances.end += 1;
        } else {
            self.draws.push(TextDraw {
                location,
                instances: start..start + 1,
                scrolling,
            });
        }
    }
}

struct SystemGlyphInstances {
    page: usize,
    instances: Vec<TextInstance>,
}

#[cfg(any(feature = "image", not(target_os = "android")))]
struct CachedImage {
    texture: gpu::Texture,
    bind_group: gpu::BindGroup,
    width: u32,
    height: u32,
    generation: u64,
    bytes: usize,
    last_used: u64,
}

#[cfg(any(feature = "image", not(target_os = "android")))]
struct ImageCache {
    images: FxHashMap<u64, CachedImage>,
    transient: FxHashSet<u64>,
    policy_changed: bool,
    policy: crate::merlin::Merlin,
    frame: u64,
    #[cfg(feature = "perf")]
    cache_misses: u64,
    #[cfg(feature = "perf")]
    uploaded_bytes: u64,
}

#[cfg(any(feature = "image", not(target_os = "android")))]
impl ImageCache {
    fn new() -> Self {
        Self {
            images: FxHashMap::default(),
            transient: FxHashSet::default(),
            policy_changed: false,
            policy: crate::merlin::Merlin::new(IMAGE_CACHE_BYTES),
            frame: 0,
            #[cfg(feature = "perf")]
            cache_misses: 0,
            #[cfg(feature = "perf")]
            uploaded_bytes: 0,
        }
    }

    fn prepare(
        &mut self,
        device: &gpu::Device,
        queue: &gpu::Queue,
        image: &ImageData,
    ) -> Result<&CachedImage> {
        let id = image.id();
        let generation = image.generation();
        let mut first_access = self.images.get(&id).is_none_or(|cached| cached.last_used != self.frame);
        if let ImageData::Remote(image) = image
            && let Some(cached) = self.images.get_mut(&id)
            && cached.generation != generation
            && cached.width == image.width && cached.height == image.height
        {
            queue.write_texture_shared(&cached.texture, [0, 0], [image.width, image.height], image.pixels.clone());
            cached.generation = generation;
            #[cfg(feature = "perf")]
            { self.uploaded_bytes += image.pixels.len() as u64; }
        }
        if self
            .images
            .get(&id)
            .is_some_and(|cached| cached.generation != generation)
        {
            self.images.remove(&id);
            self.transient.remove(&id);
            self.policy.forget(id);
            first_access = true;
        }
        if !self.images.contains_key(&id) {
            let (pixels, width, height) = match image {
                ImageData::Asset(asset) => match asset.encoding {
                    ImageAssetEncoding::RgbaZlib => (
                        Cow::Owned(
                            miniz_oxide::inflate::decompress_to_vec_zlib(asset.bytes.as_ref())
                                .map_err(|error| {
                                    error!("an Ink image could not be decompressed: {error:?}")
                                })?,
                        ),
                        asset.width,
                        asset.height,
                    ),
                    #[cfg(not(target_os = "android"))]
                    ImageAssetEncoding::Jpeg => {
                        let (width, height, pixels) = decode_encoded_image(asset.bytes.as_ref())?;
                        (Cow::Owned(pixels), width, height)
                    }
                },
                ImageData::Remote(image) => (
                    Cow::Borrowed(image.pixels.as_ref()),
                    image.width,
                    image.height,
                ),
            };
            if width == 0 || height == 0 {
                return Err(error!("an Ink image has invalid dimensions"));
            }
            let expected_length = width as usize * height as usize * 4;
            if pixels.len() != expected_length {
                return Err(error!("an Ink image has invalid pixel data"));
            }
            let texture = device.texture(width, height, false);
            match image {
                ImageData::Remote(image) => queue.write_texture_shared(&texture, [0, 0], [width, height], image.pixels.clone()),
                ImageData::Asset(_) => queue.write_texture(&texture, [0, 0], [width, height], &pixels),
            }
            let bind_group = texture.bind_group();
            self.images.insert(
                id,
                CachedImage {
                    texture,
                    bind_group,
                    width,
                    height,
                    generation,
                    bytes: expected_length,
                    last_used: self.frame,
                },
            );
            #[cfg(feature = "perf")]
            {
                self.cache_misses += 1;
                self.uploaded_bytes += expected_length as u64;
            }
        }
        if first_access && self.policy.access(id, self.images[&id].bytes) {
            self.policy_changed = true;
        }
        self.images
            .get_mut(&id)
            .map(|image| {
                image.last_used = self.frame;
                &*image
            })
            .context("an Ink image was not cached")
    }

    fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    #[cfg(feature = "perf")]
    fn take_perf(&mut self) -> (u64, u64) {
        (
            std::mem::take(&mut self.cache_misses),
            std::mem::take(&mut self.uploaded_bytes),
        )
    }

    fn trim(&mut self, protected: &FxHashSet<u64>) {
        // Rejected images remain available for their current draw, then retire when unpinned.
        for id in self.transient.iter().copied().filter(|id| !protected.contains(id)).collect::<Vec<_>>() {
            self.images.remove(&id);
        }
        if !std::mem::take(&mut self.policy_changed) {
            return;
        }
        self.images.retain(|id, _| {
            if self.policy.contains(*id) {
                self.transient.remove(id);
                true
            } else if protected.contains(id) {
                self.transient.insert(*id);
                true
            } else {
                self.transient.remove(id);
                false
            }
        });
    }
}

#[cfg(not(target_os = "android"))]
#[cfg(not(feature = "offscreen"))]
fn decode_encoded_image(_bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    Err(error!("encoded bundled images require Android"))
}

#[cfg(all(not(target_os = "android"), feature = "offscreen"))]
fn decode_encoded_image(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    let image = image::load_from_memory(bytes).map_err(ink_error::Error::caused_by)?.into_rgba8();
    Ok((image.width(), image.height(), image.into_raw()))
}

#[cfg(any(feature = "image", not(target_os = "android")))]
struct ImageDraw {
    id: u64,
    instances: Range<u32>,
    scrolling: bool,
}

struct SystemGlyphDraw {
    page: usize,
    instances: Range<u32>,
    scrolling: bool,
}

#[derive(Debug)]
pub enum RenderOutcome {
    Presented,
    /// The frame on the screen already shows the scene, so none was drawn.
    Unchanged,
    Skipped,
    SurfaceLost,
    Deferred,
    NeedsSystemGlyph(SystemGlyphRequest),
}

#[cfg(feature = "perf")]
#[derive(Clone, Copy, Debug, Default)]
pub struct RenderPerfMetrics {
    pub gpu_ns: Option<u64>,
    pub prepare_ns: u64,
    pub upload_ns: u64,
    pub acquire_ns: u64,
    pub encode_ns: u64,
    pub submit_present_ns: u64,
    pub frame_ns: u64,
    pub instances: u64,
    pub uploaded_bytes: u64,
    pub draw_calls: u64,
    pub cache_misses: u64,
    pub glyph_rasterisations: u64,
    pub glyph_raster_cache_hits: u64,
    pub staging_allocations: u64,
    pub staging_allocation_bytes: u64,
    pub staging_upload_bytes: u64,
    pub staging_buffer_capacity_bytes: u64,
}

#[cfg(feature = "perf")]
pub struct RenderMemoryMetrics {
    pub instance_buffer_capacity_bytes: usize,
    pub instance_snapshot_capacity_bytes: usize,
    pub font_texture_bytes: usize,
    pub glyph_raster_cache_bytes: usize,
    pub image_texture_bytes: usize,
    pub system_glyph_texture_bytes: usize,
    pub font_cache_characters: usize,
    pub font_cache_fallback_characters: usize,
    pub font_cache_missing_characters: usize,
    pub retained_staging_buffer_capacity_bytes: usize,
    pub retained_staging_memory_bytes: u64,
    pub in_flight_staging_buffer_capacity_bytes: usize,
}

pub struct Renderer {
    surface: gpu::Surface,
    device: gpu::Device,
    queue: gpu::Queue,
    config: gpu::SurfaceConfiguration,
    fixed_transform: gpu::BindGroup,
    scroll_transform: gpu::BindGroup,
    scroll_transform_buffer: gpu::Buffer,
    quad_pipeline: gpu::RenderPipeline,
    quad_buffer: InstanceBuffer,
    overlay_buffer: InstanceBuffer,
    overlay_instances: Vec<QuadInstance>,
    /// Created when a scene first draws a path.
    line_pipeline: Option<gpu::RenderPipeline>,
    line_buffer: InstanceBuffer,
    text_pipeline: gpu::RenderPipeline,
    text_buffer: InstanceBuffer,
    #[cfg(any(feature = "image", not(target_os = "android")))]
    image_buffer: InstanceBuffer,
    #[cfg(any(feature = "image", not(target_os = "android")))]
    image_cache: ImageCache,
    system_glyph_buffer: InstanceBuffer,
    system_glyph_atlas: SystemGlyphAtlas,
    glyph_atlas: GlyphAtlas,
    prepared: PreparedScene,
    /// How the frame on the screen was drawn, or none when the next one must be drawn.
    shown: Option<Vec<u32>>,
    #[cfg(feature = "text-input")]
    editor: Option<crate::editor::EditorTexture>,
    #[cfg(feature = "text-input")]
    editor_buffer: InstanceBuffer,
    #[cfg(feature = "perf")]
    perf: RenderPerfMetrics,
}

impl Renderer {
    /// # Safety
    /// `window` must point to a live Android `ANativeWindow` retained until this renderer is dropped.
    pub unsafe fn new(window: *mut std::ffi::c_void, width: u32, height: u32) -> Result<Self> {
        unsafe { Self::with_pipeline_cache(window, width, height, &[]) }
    }

    /// Like [`Self::new`], seeding pipeline compilation from [`Self::pipeline_cache_data`] of an earlier run.
    ///
    /// # Safety
    /// `window` must point to a live Android `ANativeWindow` retained until this renderer is dropped or detached.
    pub unsafe fn with_pipeline_cache(window: *mut std::ffi::c_void, width: u32, height: u32, pipeline_cache: &[u8]) -> Result<Self> {
        let surface = unsafe { gpu::Surface::new(window, width, height, pipeline_cache)? };
        Self::from_surface(surface, width, height)
    }

    /// Prepare Android resources without a window, using the preferred sRGB format.
    /// Attach validates presentation support; callers can fall back to a window-specific renderer.
    pub fn prepare_android(pipeline_cache: &[u8]) -> Result<Self> {
        Self::from_surface(gpu::Surface::prepare(pipeline_cache)?, 1, 1)
    }

    /// Present to `window`. Uploaded glyphs, images and prepared geometry are kept.
    ///
    /// # Safety
    /// `window` must point to a live Android `ANativeWindow` retained until [`Self::detach`] or drop.
    pub unsafe fn attach(&mut self, window: *mut std::ffi::c_void, width: u32, height: u32) -> Result<()> {
        self.invalidate();
        unsafe { self.surface.attach(window, width, height)? };
        self.config.width = width;
        self.config.height = height;
        Ok(())
    }

    /// Release the window while retaining the device and cached resources.
    pub fn detach(&mut self) {
        self.surface.detach();
    }

    pub fn attached(&self) -> bool {
        self.surface.attached()
    }

    pub fn pipeline_cache_data(&self) -> Result<Vec<u8>> {
        self.device.pipeline_cache_data()
    }

    #[cfg(feature = "offscreen")]
    pub fn offscreen(width: u32, height: u32) -> Result<Self> {
        Self::from_surface(gpu::Surface::offscreen(width, height)?, width, height)
    }

    /// Draw to the page's WebGPU canvas.
    #[cfg(target_arch = "wasm32")]
    pub fn web(width: u32, height: u32) -> Result<Self> {
        Self::from_surface(gpu::Surface::web(), width, height)
    }

    #[cfg(feature = "offscreen")]
    pub fn pixels(&mut self) -> Result<Vec<u8>> {
        self.surface.pixels()
    }

    #[cfg(feature = "offscreen")]
    pub fn device_name(&self) -> String {
        self.surface.device_name()
    }

    fn from_surface(surface: gpu::Surface, width: u32, height: u32) -> Result<Self> {
        let device = surface.device();
        let queue = device.clone();
        let config = gpu::SurfaceConfiguration {
            width,
            height,
            format: surface.format(),
        };
        let pipeline_span = crate::StartupSpan::new("pipelines");
        let quad_pipeline = device.pipeline(config.format, gpu::PipelineKind::Quad)?;
        let text_pipeline = device.pipeline(config.format, gpu::PipelineKind::Text)?;
        drop(pipeline_span);
        let fixed_transform_buffer = transform_buffer(&device, "Ink fixed transform");
        let scroll_transform_buffer = transform_buffer(&device, "Ink scroll transform");
        let fixed_transform = fixed_transform_buffer.bind_group();
        let scroll_transform = scroll_transform_buffer.bind_group();
        queue.write_buffer(
            &fixed_transform_buffer,
            0,
            bytemuck::bytes_of(&TransformUniform {
                translation: [0.0; 4],
            }),
        );
        let quad_buffer = InstanceBuffer::new::<QuadInstance>(&device, MAX_QUADS);
        let overlay_buffer = InstanceBuffer::new::<QuadInstance>(&device, 3);
        let text_buffer = InstanceBuffer::new::<TextInstance>(&device, MAX_GLYPHS);
        #[cfg(any(feature = "image", not(target_os = "android")))]
        let image_buffer = InstanceBuffer::lazy::<TextInstance>();
        let system_glyph_atlas = SystemGlyphAtlas::new();
        #[cfg(any(feature = "image", not(target_os = "android")))]
        let image_cache = ImageCache::new();
        let system_glyph_buffer = InstanceBuffer::lazy::<TextInstance>();
        let atlas_span = crate::StartupSpan::new("atlas");
        let glyph_atlas = GlyphAtlas::new()?;
        drop(atlas_span);

        Ok(Self {
            surface,
            device,
            queue,
            config,
            fixed_transform,
            scroll_transform,
            scroll_transform_buffer,
            quad_pipeline,
            quad_buffer,
            overlay_buffer,
            overlay_instances: Vec::with_capacity(2),
            line_pipeline: None,
            line_buffer: InstanceBuffer::lazy::<LineInstance>(),
            text_pipeline,
            text_buffer,
        #[cfg(any(feature = "image", not(target_os = "android")))]
            image_buffer,
        #[cfg(any(feature = "image", not(target_os = "android")))]
            image_cache,
            system_glyph_buffer,
            system_glyph_atlas,
            glyph_atlas,
            prepared: PreparedScene::default(),
            shown: None,
            #[cfg(feature = "text-input")]
            editor: None,
            #[cfg(feature = "text-input")]
            editor_buffer: InstanceBuffer::lazy::<TextInstance>(),
            #[cfg(feature = "perf")]
            perf: RenderPerfMetrics::default(),
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.invalidate();
        self.config.width = width;
        self.config.height = height;
        self.surface.resize(self.config.width, self.config.height);
    }

    /// Draw the next frame even if it looks like the one on the screen, for a window which
    /// lost that one or waits for a new buffer.
    pub fn invalidate(&mut self) {
        self.shown = None;
    }

    /// Show `image` over the frames of `scene` that follow, or nothing.
    #[cfg(feature = "text-input")]
    pub fn set_editor(&mut self, image: Option<&crate::EditorImage>, scene: &Scene) -> Result<()> {
        let look = image.map(|image| image.look(scene));
        if self.editor.as_ref().map(|editor| editor.look) == look {
            return Ok(());
        }
        self.surface.wait_for_frame()?;
        self.shown = None;
        self.editor = image.zip(look).map(|(image, look)| {
            let rect = image.rect();
            let [left, top] = position(scene, rect.x, rect.y);
            let [right, bottom] = position(scene, rect.x + rect.width, rect.y + rect.height);
            self.editor_buffer.write(&self.device, &self.queue, &[TextInstance {
                rect: [left, top, right, bottom],
                uv: [0.0, 0.0, 1.0, 1.0],
                colour: [1.0; 4],
                atlas_transform: [0.0; 4],
            }]);
            crate::editor::EditorTexture::prepare(self.editor.take(), &self.device, image, look)
        });
        Ok(())
    }

    pub fn frame_ready(&self) -> bool {
        // Let render report device errors through its existing recovery path.
        self.surface.frame_ready().unwrap_or(true)
    }

    pub fn render(&mut self, scene: &Scene) -> Result<RenderOutcome> {
        if !self.surface.attached() {
            return Ok(RenderOutcome::Skipped);
        }
        match self.render_frame(scene) {
            Err(error) if gpu::surface_lost(&error) => Ok(RenderOutcome::SurfaceLost),
            result => result,
        }
    }

    fn render_frame(&mut self, scene: &Scene) -> Result<RenderOutcome> {
        #[cfg(feature = "perf")]
        let frame_started = Instant::now();
        #[cfg(feature = "perf")]
        let frame_trace = PerfTraceSection::new(b"Ink frame\0");
        // Shared buffers and cached textures cannot change until the previous draw completes.
        #[cfg(feature = "perf")]
        let wait_trace = PerfTraceSection::new(b"Ink previous frame\0");
        self.surface.wait_for_frame()?;
        #[cfg(feature = "perf")]
        drop(wait_trace);
        if scene.width == 0 || scene.height == 0 {
            return Ok(RenderOutcome::Skipped);
        }
        if self.config.width != scene.width || self.config.height != scene.height {
            self.resize(scene.width, scene.height);
        }
        if self.system_glyph_atlas.begin_scene(scene, &self.queue) {
            // The remaining pages got new numbers, which the frame on the screen does not use.
            self.invalidate();
            self.prepared.ready = false;
            self.prepared.text_runs.clear();
        }
        if !self.prepared.ready || self.prepared.revision != scene.revision {
            if let Some(request) = self.system_glyph_atlas.request(scene, &self.queue) {
                return Ok(RenderOutcome::NeedsSystemGlyph(request));
            }
            #[cfg(feature = "perf")]
            let prepare_started = Instant::now();
            #[cfg(feature = "perf")]
            let prepare_trace = PerfTraceSection::new(b"Ink prepare\0");
            if let Err(error) = self.prepare(scene) {
                self.prepared.ready = false;
                return Err(error);
            }
            #[cfg(feature = "perf")]
            {
                drop(prepare_trace);
                self.perf.prepare_ns += elapsed_ns(prepare_started);
            }
        } else if self.prepared.image_revision != scene.image_revision {
            #[cfg(feature = "perf")]
            let prepare_started = Instant::now();
            #[cfg(feature = "perf")]
            let prepare_trace = PerfTraceSection::new(b"Ink prepare\0");
            self.refresh_images(scene)?;
            #[cfg(feature = "perf")]
            {
                drop(prepare_trace);
                self.perf.prepare_ns += elapsed_ns(prepare_started);
            }
        }
        // Some runs (such as animation labels) first resolve their glyphs during preparation.
        #[cfg(target_arch = "wasm32")]
        if ink_core::fallback_fonts_needed() {
            return Ok(RenderOutcome::Deferred);
        }
        #[cfg(feature = "perf")]
        let upload_started = Instant::now();
        #[cfg(feature = "perf")]
        let upload_trace = PerfTraceSection::new(b"Ink upload\0");
        let scroll_y = if scene.height == 0 {
            0.0
        } else {
            (scene.scroll_offset - scene.scroll_origin) * 2.0 / scene.height as f32
        };
        self.queue.write_buffer(
            &self.scroll_transform_buffer,
            0,
            bytemuck::bytes_of(&TransformUniform {
                translation: [0.0, scroll_y, 0.0, 0.0],
            }),
        );
        self.overlay_instances.clear();
        push_scrollbar_instances(scene, &mut self.overlay_instances);
        let overlay_end = self.overlay_instances.len() as u32;
        let _overlay_uploaded_bytes =
            self.overlay_buffer
                .write(&self.device, &self.queue, &self.overlay_instances);
        #[cfg(feature = "perf")]
        {
            drop(upload_trace);
            self.perf.upload_ns += elapsed_ns(upload_started);
            self.perf.uploaded_bytes +=
                (size_of::<TransformUniform>() + _overlay_uploaded_bytes) as u64;
            #[cfg(any(feature = "image", not(target_os = "android")))]
            let (image_misses, image_bytes) = self.image_cache.take_perf();
            #[cfg(not(any(feature = "image", not(target_os = "android"))))]
            let (image_misses, image_bytes) = (0, 0);
            let (glyph_misses, glyph_bytes) = self.glyph_atlas.take_perf();
            let (system_glyph_misses, system_glyph_bytes) = self.system_glyph_atlas.take_perf();
            self.perf.cache_misses += image_misses + glyph_misses + system_glyph_misses;
            self.perf.uploaded_bytes += image_bytes + glyph_bytes + system_glyph_bytes;
        }

        // A streamed page is overwritten while its frame is drawn, so it cannot be compared.
        let streaming_text = !self.prepared.text.atlas_batches.is_empty();
        let drawing = (!streaming_text).then(|| self.drawing(scene, scroll_y, overlay_end));
        let contents_changed = self.take_content_changes();
        // Taken until the new frame is on its way, so that one which fails is drawn again.
        let shown = self.shown.take();
        if drawing.is_some() && drawing == shown && !contents_changed && !self.surface.outdated() {
            self.shown = shown;
            #[cfg(feature = "perf")]
            { self.perf.frame_ns += elapsed_ns(frame_started); }
            return Ok(RenderOutcome::Unchanged);
        }

        #[cfg(feature = "perf")]
        let acquire_started = Instant::now();
        #[cfg(feature = "perf")]
        let acquire_trace = PerfTraceSection::new(b"Ink acquire\0");
        let Some(mut pass) = self.surface.begin(scene.light, streaming_text)? else {
            return Ok(RenderOutcome::Deferred);
        };
        #[cfg(feature = "perf")]
        {
            drop(acquire_trace);
            self.perf.acquire_ns += elapsed_ns(acquire_started);
        }
        #[cfg(feature = "perf")]
        let upload_started = Instant::now();
        #[cfg(feature = "perf")]
        let upload_trace = PerfTraceSection::new(b"Ink upload\0");
        pass.upload(&self.queue);
        #[cfg(feature = "perf")]
        {
            drop(upload_trace);
            self.perf.upload_ns += elapsed_ns(upload_started);
        }
        #[cfg(feature = "perf")]
        let encode_started = Instant::now();
        #[cfg(feature = "perf")]
        let encode_trace = PerfTraceSection::new(b"Ink encode\0");
        {
            if !self.prepared.quad_fixed.is_empty() {
                pass.set_pipeline(&self.quad_pipeline);
                pass.set_bind_group(0, &self.fixed_transform);
                pass.set_vertex_buffer(0, self.quad_buffer.buffer());
                pass.draw(0..6, self.prepared.quad_fixed.clone());
            }
            if !self.prepared.quad_scroll.is_empty() {
                pass.set_pipeline(&self.quad_pipeline);
                pass.set_bind_group(0, &self.scroll_transform);
                pass.set_vertex_buffer(0, self.quad_buffer.buffer());
                set_scroll_scissor(&mut pass, scene);
                pass.draw(0..6, self.prepared.quad_scroll.clone());
                reset_scissor(&mut pass, scene);
            }
        #[cfg(any(feature = "image", not(target_os = "android")))]
            if !self.prepared.image_draws.is_empty() {
                pass.set_pipeline(&self.text_pipeline);
                pass.set_vertex_buffer(0, self.image_buffer.buffer());
                for draw in &self.prepared.image_draws {
                    let image = self
                        .image_cache
                        .images
                        .get(&draw.id)
                        .expect("prepared image stays cached");
                    pass.set_bind_group(
                        0,
                        if draw.scrolling {
                            &self.scroll_transform
                        } else {
                            &self.fixed_transform
                        },
                    );
                    pass.set_bind_group(1, &image.bind_group);
                    if draw.scrolling {
                        set_scroll_scissor(&mut pass, scene);
                    } else {
                        reset_scissor(&mut pass, scene);
                    }
                    pass.draw(0..6, draw.instances.clone());
                }
                reset_scissor(&mut pass, scene);
            }
            if !self.prepared.text.system_draws.is_empty() {
                pass.set_pipeline(&self.text_pipeline);
                pass.set_vertex_buffer(0, self.system_glyph_buffer.buffer());
                for draw in &self.prepared.text.system_draws {
                    pass.set_bind_group(
                        0,
                        if draw.scrolling {
                            &self.scroll_transform
                        } else {
                            &self.fixed_transform
                        },
                    );
                    pass.set_bind_group(1, self.system_glyph_atlas.bind_group(draw.page));
                    if draw.scrolling {
                        set_scroll_scissor(&mut pass, scene);
                    } else {
                        reset_scissor(&mut pass, scene);
                    }
                    pass.draw(0..6, draw.instances.clone());
                }
                reset_scissor(&mut pass, scene);
            }
            if !self.prepared.text.draws.is_empty() {
                pass.set_pipeline(&self.text_pipeline);
                pass.set_vertex_buffer(0, self.text_buffer.buffer());
                let mut batch = 0;
                let mut scrolling = None;
                for draw in &self.prepared.text.draws {
                    if draw.location.batch != 0 && draw.location.batch != batch {
                        batch = draw.location.batch;
                        pass.reload_mask_texture(
                            &self.queue,
                            self.glyph_atlas.texture(draw.location.page),
                            &self.prepared.text.atlas_batches[batch - 1],
                        );
                        pass.set_pipeline(&self.text_pipeline);
                        pass.set_vertex_buffer(0, self.text_buffer.buffer());
                        scrolling = None;
                    }
                    if scrolling != Some(draw.scrolling) {
                        scrolling = Some(draw.scrolling);
                        if draw.scrolling {
                            pass.set_bind_group(0, &self.scroll_transform);
                            set_scroll_scissor(&mut pass, scene);
                        } else {
                            pass.set_bind_group(0, &self.fixed_transform);
                        }
                    }
                    pass.set_bind_group(1, self.glyph_atlas.bind_group(draw.location.page));
                    pass.draw(0..6, draw.instances.clone());
                }
                if scrolling == Some(true) {
                    reset_scissor(&mut pass, scene);
                }
            }
            if ink_core::draws_lines() && let Some(pipeline) = &self.line_pipeline {
                if !self.prepared.line_fixed.is_empty() {
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &self.fixed_transform);
                    pass.set_vertex_buffer(0, self.line_buffer.buffer());
                    pass.draw(0..6, self.prepared.line_fixed.clone());
                }
                if !self.prepared.line_scroll.is_empty() {
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &self.scroll_transform);
                    pass.set_vertex_buffer(0, self.line_buffer.buffer());
                    set_scroll_scissor(&mut pass, scene);
                    pass.draw(0..6, self.prepared.line_scroll.clone());
                    reset_scissor(&mut pass, scene);
                }
            }
            if overlay_end > 0 {
                pass.set_pipeline(&self.quad_pipeline);
                pass.set_bind_group(0, &self.fixed_transform);
                pass.set_vertex_buffer(0, self.overlay_buffer.buffer());
                pass.draw(0..6, 0..overlay_end);
            }
            #[cfg(feature = "text-input")]
            if let Some(editor) = &self.editor {
                pass.set_pipeline(&self.text_pipeline);
                pass.set_bind_group(0, &self.fixed_transform);
                pass.set_bind_group(1, &editor.bind_group);
                pass.set_vertex_buffer(0, self.editor_buffer.buffer());
                pass.draw(0..6, 0..1);
            }
        }

        #[cfg(feature = "perf")]
        {
            drop(encode_trace);
            self.perf.encode_ns += elapsed_ns(encode_started);
            let range_length = |range: &Range<u32>| u64::from(range.end - range.start);
            let mut instances = range_length(&self.prepared.quad_fixed)
                + range_length(&self.prepared.quad_scroll)
                + range_length(&self.prepared.line_fixed)
                + range_length(&self.prepared.line_scroll)
                + self.prepared.text.draws.iter().map(|draw| range_length(&draw.instances)).sum::<u64>()
                + u64::from(overlay_end);
            #[cfg(any(feature = "image", not(target_os = "android")))]
            { instances += self
                .prepared
                .image_draws
                .iter()
                .map(|draw| range_length(&draw.instances))
                .sum::<u64>(); }
            instances += self
                .prepared.text
                .system_draws
                .iter()
                .map(|draw| range_length(&draw.instances))
                .sum::<u64>();
            #[cfg(any(feature = "image", not(target_os = "android")))]
            let image_draw_calls = self.prepared.image_draws.len() as u64;
            #[cfg(not(any(feature = "image", not(target_os = "android"))))]
            let image_draw_calls = 0;
            let draw_calls = u64::from(!self.prepared.quad_fixed.is_empty())
                + u64::from(!self.prepared.quad_scroll.is_empty())
                + image_draw_calls
                + self.prepared.text.system_draws.len() as u64
                + self.prepared.text.draws.len() as u64
                + u64::from(overlay_end > 0);
            self.perf.instances += instances;
            self.perf.draw_calls += draw_calls;
            perf_trace_counter(b"Ink instances\0", instances);
            perf_trace_counter(b"Ink uploaded bytes\0", self.perf.uploaded_bytes);
            perf_trace_counter(b"Ink draw calls\0", draw_calls);
            perf_trace_counter(b"Ink cache misses\0", self.perf.cache_misses);
        }
        #[cfg(feature = "perf")]
        let submit_present_started = Instant::now();
        #[cfg(feature = "perf")]
        let submit_present_trace = PerfTraceSection::new(b"Ink submit and present\0");
        let presented = pass.finish()?;
        #[cfg(feature = "perf")]
        {
            drop(submit_present_trace);
            self.perf.submit_present_ns += elapsed_ns(submit_present_started);
            self.perf.frame_ns += elapsed_ns(frame_started);
            drop(frame_trace);
        }
        if !presented {
            return Ok(RenderOutcome::Deferred);
        }
        self.shown = drawing;
        Ok(RenderOutcome::Presented)
    }

    /// Whether buffers or textures hold something else than when this was last asked.
    fn take_content_changes(&mut self) -> bool {
        let mut changed = self.device.take_texture_changes();
        for buffer in [
            &mut self.quad_buffer,
            &mut self.overlay_buffer,
            &mut self.line_buffer,
            &mut self.text_buffer,
            &mut self.system_glyph_buffer,
            #[cfg(any(feature = "image", not(target_os = "android")))]
            &mut self.image_buffer,
        ] {
            changed |= std::mem::take(&mut buffer.changed);
        }
        changed
    }

    /// Everything a frame depends on besides the contents of its buffers and textures.
    /// Whatever `render_frame` passes to a draw must be here.
    fn drawing(&self, scene: &Scene, scroll_y: f32, overlay_end: u32) -> Vec<u32> {
        let prepared = &self.prepared;
        let clip = scene.scroll_clip.map_or([f32::NAN; 4], |clip| [clip.x, clip.y, clip.width, clip.height]);
        let mut drawing = vec![scene.width, scene.height, scene.light as u32, scroll_y.to_bits(), overlay_end];
        drawing.extend(clip.map(f32::to_bits));
        for range in [&prepared.quad_fixed, &prepared.quad_scroll, &prepared.line_fixed, &prepared.line_scroll] {
            drawing.extend([range.start, range.end]);
        }
        let mut draw = |texture: u64, instances: &Range<u32>, scrolling: bool| {
            drawing.extend([texture as u32, (texture >> 32) as u32, instances.start, instances.end, scrolling as u32]);
        };
        // The number of draws keeps those of one kind apart from those of the next.
        #[cfg(any(feature = "image", not(target_os = "android")))]
        {
            draw(prepared.image_draws.len() as u64, &(0..0), false);
            for image in &prepared.image_draws {
                draw(image.id, &image.instances, image.scrolling);
            }
        }
        draw(prepared.text.system_draws.len() as u64, &(0..0), false);
        for glyphs in &prepared.text.system_draws {
            draw(glyphs.page as u64, &glyphs.instances, glyphs.scrolling);
        }
        for glyphs in &prepared.text.draws {
            draw(glyphs.location.page as u64, &glyphs.instances, glyphs.scrolling);
        }
        drawing
    }

    #[cfg(feature = "perf")]
    pub fn take_perf_metrics(&mut self) -> RenderPerfMetrics {
        self.perf.gpu_ns = self.surface.gpu_ns.take();
        self.perf.glyph_rasterisations = std::mem::take(&mut self.glyph_atlas.rasters.rasterisations);
        self.perf.glyph_raster_cache_hits = std::mem::take(&mut self.glyph_atlas.rasters.hits);
        let uploads = std::mem::take(&mut self.surface.upload_perf);
        self.perf.staging_allocations = uploads.staging_allocations;
        self.perf.staging_allocation_bytes = uploads.staging_allocation_bytes;
        self.perf.staging_upload_bytes = uploads.staging_upload_bytes;
        self.perf.staging_buffer_capacity_bytes = uploads.staging_buffer_capacity_bytes;
        std::mem::take(&mut self.perf)
    }

    #[cfg(feature = "presentation-timing")]
    pub fn presentation_times(&self) -> Result<Option<Vec<(u32, u64)>>> {
        self.surface.presentation_times()
    }

    #[cfg(feature = "presentation-timing")]
    pub fn present_id(&self) -> u32 {
        self.surface.present_id
    }

    #[cfg(feature = "perf")]
    pub fn memory_metrics(&self) -> RenderMemoryMetrics {
        let (retained_staging_buffer_capacity_bytes, retained_staging_memory_bytes,
            in_flight_staging_buffer_capacity_bytes) = self.surface.staging_memory();
        let (font_cache_fallback_characters, font_cache_missing_characters) = self.glyph_atlas.characters
            .values().fold((0, 0), |(fallback, missing), character| {
                (fallback + usize::from(character.font_index > 0), missing + usize::from(character.id.0 == 0))
            });
        #[cfg(any(feature = "image", not(target_os = "android")))]
        let (image_buffer_bytes, image_snapshot_bytes, image_texture_bytes) = (
            self.image_buffer.capacity_bytes(), self.image_buffer.snapshot_capacity_bytes(),
            self.image_cache.images.values().map(|image| image.bytes).sum(),
        );
        #[cfg(not(any(feature = "image", not(target_os = "android"))))]
        let (image_buffer_bytes, image_snapshot_bytes, image_texture_bytes) = (0, 0, 0);
        RenderMemoryMetrics {
            retained_staging_buffer_capacity_bytes,
            retained_staging_memory_bytes,
            in_flight_staging_buffer_capacity_bytes,
            font_cache_characters: self.glyph_atlas.characters.len(),
            font_cache_fallback_characters,
            font_cache_missing_characters,
            glyph_raster_cache_bytes: self.glyph_atlas.rasters.bytes,
            instance_buffer_capacity_bytes: self.quad_buffer.capacity_bytes()
                + self.overlay_buffer.capacity_bytes()
                + self.text_buffer.capacity_bytes()
                + image_buffer_bytes
                + self.system_glyph_buffer.capacity_bytes(),
            instance_snapshot_capacity_bytes: self.quad_buffer.snapshot_capacity_bytes()
                + self.overlay_buffer.snapshot_capacity_bytes()
                + self.text_buffer.snapshot_capacity_bytes()
                + image_snapshot_bytes
                + self.system_glyph_buffer.snapshot_capacity_bytes()
                + (self.prepared.text.instances.capacity()
                    + self.prepared.text.system_instances.capacity()
                    + self.prepared.previous_text.as_ref().map_or(0, |text| text.instances.capacity()))
                    * size_of::<TextInstance>(),
            font_texture_bytes: self.glyph_atlas.texture_bytes(),
            image_texture_bytes,
            system_glyph_texture_bytes: self.system_glyph_atlas.texture_capacity_bytes(),
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub fn fallback_fonts_changed(&mut self) {
        self.invalidate();
        self.glyph_atlas.characters.retain(|_, glyph| glyph.id.0 != 0);
        self.prepared.ready = false;
        self.prepared.text_runs.clear();
    }

    pub fn install_system_glyph(&mut self, request_id: u64, pixels: Option<&[u8]>) -> Result<()> {
        self.surface.wait_for_frame()?;
        self.prepared.previous_text = None;
        self.system_glyph_atlas
            .install(&self.device, &self.queue, request_id, pixels)
    }

    fn prepare(&mut self, scene: &Scene) -> Result<()> {
        let viewport_changed =
            self.prepared.width != scene.width || self.prepared.height != scene.height;
        if viewport_changed {
            self.prepared.text_runs.clear();
        }
        if !self.prepared.ready || viewport_changed || self.prepared.quads != scene.quads {
            let mut quads = quad_instances(scene, false);
            let fixed_end = quads.len() as u32;
            quads.extend(quad_instances(scene, true));
            let _uploaded_bytes = self.quad_buffer.write(&self.device, &self.queue, &quads);
            #[cfg(feature = "perf")]
            {
                self.perf.uploaded_bytes += _uploaded_bytes as u64;
            }
            self.prepared.quad_fixed = 0..fixed_end;
            self.prepared.quad_scroll = fixed_end..quads.len() as u32;
            self.prepared.quads.clone_from(&scene.quads);
        }
        if ink_core::draws_lines() && (!self.prepared.ready || viewport_changed || self.prepared.lines != scene.lines) {
            if !scene.lines.is_empty() && self.line_pipeline.is_none() {
                self.line_pipeline = Some(self.device.pipeline(self.config.format, gpu::PipelineKind::Line)?);
            }
            let mut lines = Vec::with_capacity(scene.lines.len());
            lines.extend(line_instances(scene, false));
            let fixed_end = lines.len() as u32;
            lines.extend(line_instances(scene, true));
            let _uploaded_bytes = self.line_buffer.write(&self.device, &self.queue, &lines);
            #[cfg(feature = "perf")]
            {
                self.perf.uploaded_bytes += _uploaded_bytes as u64;
            }
            self.prepared.line_fixed = 0..fixed_end;
            self.prepared.line_scroll = fixed_end..lines.len() as u32;
            self.prepared.lines.clone_from(&scene.lines);
        }

        if !self.prepared.ready || viewport_changed || !self.prepared.text.matches(scene) {
            self.glyph_atlas.begin_frame();
            if self.prepared.ready
                && !viewport_changed
                && self.prepared.previous_text.as_ref().is_some_and(|text| {
                    text.matches(scene) && self.glyph_atlas.reuse(&text.pages)
                })
            {
                let previous = self.prepared.previous_text.as_mut().unwrap();
                std::mem::swap(&mut self.prepared.text, previous);
            } else {
                let text = self.prepare_text(scene)?;
                let old = std::mem::replace(&mut self.prepared.text, text);
                self.prepared.previous_text =
                    (self.prepared.ready && !viewport_changed && old.can_revisit()).then_some(old);
            }

            let _text_uploaded_bytes = self.text_buffer.write(
                &self.device,
                &self.queue,
                &self.prepared.text.instances,
            );
            let _system_uploaded_bytes = self.system_glyph_buffer.write(
                &self.device,
                &self.queue,
                &self.prepared.text.system_instances,
            );
            #[cfg(feature = "perf")]
            {
                self.perf.uploaded_bytes += (_text_uploaded_bytes + _system_uploaded_bytes) as u64;
            }
        }

        #[cfg(any(feature = "image", not(target_os = "android")))]
        if !self.prepared.ready
            || viewport_changed
            || self.prepared.image_revision != scene.image_revision
            || !self.prepared.preloaded_images.iter().copied().eq(scene.preloaded_images.iter().map(|image| (image.id(), image.generation())))
            || !prepared_images_match(&self.prepared.images, &scene.images)
        {
            self.refresh_images(scene)?;
        }

        self.prepared.revision = scene.revision;
        self.prepared.image_revision = scene.image_revision;
        self.prepared.width = scene.width;
        self.prepared.height = scene.height;
        self.prepared.ready = true;
        Ok(())
    }

    #[cfg(not(any(feature = "image", not(target_os = "android"))))]
    fn refresh_images(&mut self, scene: &Scene) -> Result<()> {
        self.prepared.image_revision = scene.image_revision;
        Ok(())
    }

    #[cfg(any(feature = "image", not(target_os = "android")))]
    fn refresh_images(&mut self, scene: &Scene) -> Result<()> {
        let (images, draws) = self.image_scene_instances(scene)?;
        let _uploaded_bytes = self.image_buffer.write(&self.device, &self.queue, &images);
        #[cfg(feature = "perf")]
        {
            self.perf.uploaded_bytes += _uploaded_bytes as u64;
        }
        self.prepared.image_draws = draws;
        self.prepared.images.clear();
        self.prepared
            .images
            .extend(scene.images.iter().map(PreparedImageRun::from));
        self.prepared.image_revision = scene.image_revision;
        Ok(())
    }

    #[cfg(any(feature = "image", not(target_os = "android")))]
    fn image_scene_instances(
        &mut self,
        scene: &Scene,
    ) -> Result<(Vec<TextInstance>, Vec<ImageDraw>)> {
        self.prepared.preloaded_images = scene.preloaded_images.iter().map(|image| (image.id(), image.generation())).collect();
        self.image_cache.begin_frame();
        let (mut images, mut draws) = self.image_instances(scene, false)?;
        let (scroll_images, mut scroll_draws) = self.image_instances(scene, true)?;
        for image in &scene.preloaded_images {
            self.image_cache.prepare(&self.device, &self.queue, image)?;
        }
        let scroll_start = images.len() as u32;
        images.extend(scroll_images);
        for draw in &mut scroll_draws {
            draw.instances.start += scroll_start;
            draw.instances.end += scroll_start;
        }
        draws.extend(scroll_draws);
        self.image_cache
            .trim(&draws.iter().map(|draw| draw.id).chain(scene.preloaded_images.iter().map(ImageData::id)).collect::<FxHashSet<_>>());
        Ok((images, draws))
    }

    fn prepare_text(&mut self, scene: &Scene) -> Result<TextPlan> {
        let (geometry, atlas_batches) = self.prepare_text_geometry(scene)?;
        let TextGeometry {
            runs,
            instances,
            draws,
        } = geometry;
        let mut pages = [0; MAX_PAGES];
        let mut groups = FxHashMap::<(bool, usize), Vec<TextInstance>>::default();
        for run in &runs {
            for glyphs in &run.system_glyphs {
                groups
                    .entry((run.run.scrolling, glyphs.page))
                    .or_default()
                    .extend_from_slice(&glyphs.instances);
            }
        }
        let mut groups = groups.into_iter().collect::<Vec<_>>();
        groups.sort_unstable_by_key(|(key, _)| *key);
        let mut system_instances = Vec::new();
        let mut system_draws = Vec::with_capacity(groups.len());
        for ((scrolling, page), instances) in groups {
            let start = system_instances.len() as u32;
            system_instances.extend(instances);
            system_draws.push(SystemGlyphDraw {
                page,
                instances: start..system_instances.len() as u32,
                scrolling,
            });
        }
        if atlas_batches.is_empty() {
            for draw in &draws {
                pages[draw.location.page] = self.glyph_atlas.generation(draw.location.page);
            }
            self.prepared.text_runs = runs;
        }
        Ok(TextPlan {
            runs: scene.text.clone(),
            masks: scene.masks.iter().map(PreparedMaskRun::from).collect(),
            pages,
            instances,
            draws,
            system_instances,
            system_draws,
            atlas_batches,
        })
    }

    fn prepare_text_geometry(
        &mut self,
        scene: &Scene,
    ) -> Result<(TextGeometry, Vec<Vec<MaskUpload>>)> {
        // The full-size page is only needed while rendering an oversized glyph or mask.
        if self.glyph_atlas.is_large() {
            self.glyph_atlas.resize(&self.queue, false);
            self.prepared.text_runs.clear();
        }
        let mut streaming = false;
        loop {
            let geometry = self.text_geometry(scene);
            let batches = if streaming {
                self.glyph_atlas.end_stream()
            } else {
                Vec::new()
            };
            match geometry {
                Ok(geometry) => return Ok((geometry, batches)),
                Err(error) => match error.downcast_ref() {
                    Some(AtlasSpace::LargerPage) => {
                        self.glyph_atlas.resize(&self.queue, true);
                        streaming = false;
                    }
                    Some(AtlasSpace::AllPagesInUse) => {
                        self.glyph_atlas.begin_stream(&self.queue);
                        streaming = true;
                    }
                    None => return Err(error),
                },
            }
        }
    }

    fn text_geometry(&mut self, scene: &Scene) -> Result<TextGeometry> {
        let mut geometry = TextGeometry {
            runs: self.prepare_text_runs(scene)?,
            instances: Vec::new(),
            draws: Vec::new(),
        };
        for scrolling in [false, true] {
            // Consecutive instances can share a draw. Keep the original blend order
            // within each scrolling layer, even when the atlas location changes.
            for index in 0..geometry.runs.len() {
                if geometry.runs[index].run.scrolling == scrolling {
                    for instance_index in 0..geometry.runs[index].text.len() {
                        let AtlasInstance { location, instance } =
                            geometry.runs[index].text[instance_index];
                        geometry.push(location, instance, scrolling);
                    }
                }
            }
            for run in scene.masks.iter().filter(|run| run.scrolling == scrolling) {
                let mask = self.glyph_atlas.mask(&self.queue, &run.mask, run.rect.width)?;
                if let Some(instance) =
                    mask_quad(scene, run.rect, run.clip, mask, run.colour, self.glyph_atlas.size)
                {
                    geometry.push(mask.location, instance, scrolling);
                }
            }
        }
        Ok(geometry)
    }

    fn prepare_text_runs(&mut self, scene: &Scene) -> Result<Vec<PreparedTextRun>> {
        let mut previous = FxHashMap::<SmolStr, Vec<PreparedTextRun>>::default();
        for prepared in std::mem::take(&mut self.prepared.text_runs) {
            previous
                .entry(prepared.run.text.clone())
                .or_default()
                .push(prepared);
        }
        scene
            .text
            .iter()
            .map(|run| {
                if let Some(candidates) = previous.get_mut(&run.text)
                    && let Some(index) = candidates.iter().position(|prepared| {
                        let old = &prepared.run;
                        old == run
                            || (old.font_size == run.font_size
                                && old.colour == run.colour
                                && old.align == run.align
                                && old.style == run.style
                                && old.rect.width == run.rect.width
                                && old.rect.height == run.rect.height
                                && contains(old.clip, old.rect)
                                && contains(run.clip, run.rect))
                    })
                    && self.glyph_atlas.reuse(&candidates[index].pages)
                {
                    let mut prepared = candidates.swap_remove(index);
                    let dx = (run.rect.x - prepared.run.rect.x) * 2.0 / scene.width as f32;
                    let dy = (prepared.run.rect.y - run.rect.y) * 2.0 / scene.height as f32;
                    for instance in prepared.text.iter_mut().map(|glyph| &mut glyph.instance).chain(
                        prepared
                            .system_glyphs
                            .iter_mut()
                            .flat_map(|glyphs| &mut glyphs.instances),
                    ) {
                        instance.rect[0] += dx;
                        instance.rect[2] += dx;
                        instance.rect[1] += dy;
                        instance.rect[3] += dy;
                    }
                    prepared.run.clone_from(run);
                    return Ok(prepared);
                }
                self.prepare_text_run(scene, run)
            })
            .collect()
    }

    fn prepare_text_run(&mut self, scene: &Scene, run: &TextRun) -> Result<PreparedTextRun> {
        // Every weight shares the family's vertical metrics; the regular face sets the baseline.
        let font = primary_font(FontWeight::Regular).1;
        let visual_text = ink_core::visual_text(&run.text);
        let mut instances = Vec::new();
        let mut pages = [0; MAX_PAGES];
        let mut system_glyphs = FxHashMap::<usize, Vec<TextInstance>>::default();
        let clip = intersect(run.rect, run.clip);
        if clip.width > 0.0 && clip.height > 0.0 {
            let size = run.font_size.round().clamp(1.0, u16::MAX as f32) as u16;
            let justified_space = if run.align == TextAlign::Justify {
                let spaces = ink_core::text_graphemes(&visual_text)
                    .filter(|grapheme| grapheme.chars().all(char::is_whitespace))
                    .count();
                (spaces > 0).then(|| {
                    (run.rect.width
                        - visual_styled_text_width(&visual_text, size as f32, run.style))
                    .max(0.0)
                        / spaces as f32
                })
            } else {
                None
            };
            let mut pen_x = match run.align {
                TextAlign::Start | TextAlign::Justify => run.rect.x,
                TextAlign::Centre => {
                    let width =
                        visual_styled_text_width(&visual_text, size as f32, run.style);
                    run.rect.x + (run.rect.width - width).max(0.0) / 2.0
                }
                TextAlign::End => {
                    let width =
                        visual_styled_text_width(&visual_text, size as f32, run.style);
                    run.rect.x + (run.rect.width - width).max(0.0)
                }
            };
            let baseline = run.rect.y + (run.rect.height - size as f32) / 2.0 + font.ascent(size as f32);
            // Letter spacing surrounds each grapheme, so the first starts half a space in.
            let spacing = run.style.letter_spacing_pixels(size as f32);
            pen_x += spacing / 2.0;
            let mut previous = None;
            for grapheme in ink_core::text_graphemes(&visual_text) {
                if is_emoji_grapheme(grapheme) {
                    if let Some(glyph) = self.system_glyph_atlas.glyph(grapheme, size) {
                        let glyph_size = size as f32 * 0.9;
                        push_system_glyph_quad(
                            system_glyphs.entry(glyph.page).or_default(),
                            scene,
                            Rect {
                                x: pen_x + (size as f32 - glyph_size) / 2.0,
                                y: run.rect.y + (run.rect.height - glyph_size) / 2.0,
                                width: glyph_size,
                                height: glyph_size,
                            },
                            clip,
                            glyph,
                        );
                    }
                    pen_x += size as f32 + spacing;
                    previous = None;
                    continue;
                }
                for character in grapheme.chars() {
                    let cached = self.glyph_atlas.character(&self.queue, character, run.style.weight(), size)?;
                    let font_index = cached.font_index;
                    let id = cached.id;
                    let tabular = run.style.tabular_numbers() && character.is_ascii_digit();
                    let glyph_advance = cached.advance;
                    let advance = if tabular {
                        tabular_digit_width(size as f32, run.style.weight())
                    } else {
                        glyph_advance
                    };
                    if tabular {
                        previous = None;
                    }
                    if let Some((previous_index, previous_glyph)) = previous {
                        if previous_index == font_index {
                            pen_x += cached.font.kern(previous_glyph, id, size as f32);
                        }
                    }
                    if let Some(glyph) = cached.bitmap
                        && let Some(instance) = text_quad(
                            scene,
                            clip,
                            Rect {
                                x: pen_x + glyph.offset_x + (advance - glyph_advance) / 2.0,
                                y: baseline + glyph.offset_y,
                                width: glyph.width as f32,
                                height: glyph.height as f32,
                            },
                            glyph,
                            run.colour,
                            self.glyph_atlas.size,
                        )
                    {
                        let location = glyph.location;
                        pages[location.page] = self.glyph_atlas.generation(location.page);
                        instances.push(AtlasInstance { location, instance });
                    }
                    pen_x += advance;
                    previous = if tabular {
                        None
                    } else {
                        Some((font_index, id))
                    };
                }
                pen_x += spacing;
                if grapheme.chars().all(char::is_whitespace) {
                    pen_x += justified_space.unwrap_or_default();
                }
            }
        }
        Ok(PreparedTextRun {
            run: run.clone(),
            text: instances,
            pages,
            system_glyphs: system_glyphs
                .into_iter()
                .map(|(page, instances)| SystemGlyphInstances { page, instances })
                .collect(),
        })
    }

    #[cfg(any(feature = "image", not(target_os = "android")))]
    fn image_instances(
        &mut self,
        scene: &Scene,
        scrolling: bool,
    ) -> Result<(Vec<TextInstance>, Vec<ImageDraw>)> {
        let mut instances = Vec::with_capacity(scene.images.len());
        let mut draws: Vec<ImageDraw> = Vec::with_capacity(scene.images.len());
        for run in scene.images.iter().filter(|run| run.scrolling == scrolling) {
            let image = self
                .image_cache
                .prepare(&self.device, &self.queue, &run.image)?;
            let start = instances.len() as u32;
            push_image_quad(&mut instances, scene, run, image.width, image.height);
            let end = instances.len() as u32;
            if start == end {
                continue;
            }
            if let Some(previous) = draws.last_mut()
                && previous.id == run.image.id()
            {
                previous.instances.end = end;
                continue;
            }
            draws.push(ImageDraw {
                id: run.image.id(),
                instances: start..end,
                scrolling,
            });
        }
        Ok((instances, draws))
    }
}

fn prepared_masks_match(prepared: &[PreparedMaskRun], current: &[ink_core::MaskRun]) -> bool {
    prepared.len() == current.len()
        && prepared
            .iter()
            .zip(current)
            .all(|(prepared, current)| *prepared == PreparedMaskRun::from(current))
}

#[cfg(any(feature = "image", not(target_os = "android")))]
fn prepared_images_match(prepared: &[PreparedImageRun], current: &[ImageRun]) -> bool {
    prepared.len() == current.len()
        && prepared
            .iter()
            .zip(current)
            .all(|(prepared, current)| *prepared == PreparedImageRun::from(current))
}

fn transform_buffer(device: &gpu::Device, _label: &'static str) -> gpu::Buffer {
    device.buffer(size_of::<TransformUniform>(), true)
}
fn quad_instances(scene: &Scene, scrolling: bool) -> Vec<QuadInstance> {
    let mut instances = Vec::with_capacity(scene.quads.len());
    for quad in scene
        .quads
        .iter()
        .filter(|quad| quad.scrolling == scrolling)
    {
        push_quad_instance(&mut instances, scene, quad);
    }
    instances
}

fn push_quad_instance(instances: &mut Vec<QuadInstance>, scene: &Scene, quad: &ink_core::Quad) {
    let rect = intersect(quad.rect, quad.clip);
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let [left, top] = position(scene, rect.x, rect.y);
    let [right, bottom] = position(scene, rect.x + rect.width, rect.y + rect.height);
    let colour = colour(quad.colour);
    instances.push(QuadInstance {
        rect: [left, top, right, bottom],
        colour,
    });
}

fn line_instances(scene: &Scene, scrolling: bool) -> impl Iterator<Item = LineInstance> {
    let scale = [2.0 / scene.width as f32, 2.0 / scene.height as f32];
    scene
        .lines
        .iter()
        .filter(move |line| line.scrolling == scrolling)
        .map(move |line| LineInstance {
            ends: [line.from[0], line.from[1], line.to[0], line.to[1]],
            clip: [line.clip.x, line.clip.y, line.clip.x + line.clip.width, line.clip.y + line.clip.height],
            colour: colour(line.colour),
            shape: [line.width / 2.0, scale[0], scale[1], 0.0],
        })
}

fn push_scrollbar_instances(scene: &Scene, instances: &mut Vec<QuadInstance>) {
    let Some(scrollbar) = scene.scroll_bar else {
        return;
    };
    if scene.scroll_bar_alpha <= 0.0 {
        return;
    }
    let thumb = scrollbar.thumb_rect(scene.scroll_offset, scene.scroll_max);
    let clip = scene.scroll_clip.unwrap_or(scrollbar.track);
    let colour = Colour { alpha: scene.scroll_bar_alpha, ..scene.colour(Colour::WHITE) };
    for quad in [
        ink_core::Quad {
            rect: scrollbar.track,
            clip,
            colour,
            scrolling: false,
        },
        ink_core::Quad {
            rect: thumb,
            clip,
            colour,
            scrolling: false,
        },
    ] {
        push_quad_instance(instances, scene, &quad);
    }
}

fn set_scroll_scissor(pass: &mut gpu::RenderPass<'_>, scene: &Scene) {
    let Some(clip) = scene.scroll_clip else {
        return;
    };
    let x = clip.x.max(0.0).floor() as u32;
    let y = clip.y.max(0.0).floor() as u32;
    let right = (clip.x + clip.width)
        .min(scene.width as f32)
        .ceil()
        .max(x as f32) as u32;
    let bottom = (clip.y + clip.height)
        .min(scene.height as f32)
        .ceil()
        .max(y as f32) as u32;
    pass.set_scissor_rect(x, y, right - x, bottom - y);
}

fn reset_scissor(pass: &mut gpu::RenderPass<'_>, scene: &Scene) {
    pass.set_scissor_rect(0, 0, scene.width, scene.height);
}

fn text_quad(
    scene: &Scene,
    clip: Rect,
    rect: Rect,
    glyph: CachedGlyph,
    glyph_colour: Colour,
    atlas_size: u32,
) -> Option<TextInstance> {
    let left = rect.x.max(clip.x);
    let top = rect.y.max(clip.y);
    let right = (rect.x + rect.width).min(clip.x + clip.width);
    let bottom = (rect.y + rect.height).min(clip.y + clip.height);
    if left >= right || top >= bottom {
        return None;
    }

    let atlas_left = glyph.atlas_x as f32 / atlas_size as f32;
    let atlas_top = glyph.atlas_y as f32 / atlas_size as f32;
    let atlas_width = glyph.width as f32;
    let atlas_height = glyph.height as f32;
    let u0 = (left - rect.x) / rect.width * atlas_width;
    let v0 = (top - rect.y) / rect.height * atlas_height;
    let u1 = (right - rect.x) / rect.width * atlas_width;
    let v1 = (bottom - rect.y) / rect.height * atlas_height;
    let top_left = position(scene, left, top);
    let bottom_right = position(scene, right, bottom);
    let [ndc_left, ndc_top] = top_left;
    let [ndc_right, ndc_bottom] = bottom_right;
    let colour = colour(glyph_colour);
    Some(TextInstance {
        rect: [ndc_left, ndc_top, ndc_right, ndc_bottom],
        uv: [u0, v0, u1, v1],
        colour,
        atlas_transform: [atlas_left, atlas_top, 1.0 / atlas_size as f32, 0.0],
    })
}

fn mask_quad(
    scene: &Scene,
    rect: Rect,
    clip: Rect,
    mask: CachedMask,
    mask_colour: Colour,
    atlas_size: u32,
) -> Option<TextInstance> {
    let visible = intersect(rect, clip);
    if visible.width <= 0.0 || visible.height <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0 {
        return None;
    }
    let atlas_left = mask.atlas_x as f32 / atlas_size as f32;
    let atlas_top = mask.atlas_y as f32 / atlas_size as f32;
    let atlas_width = mask.width as f32;
    let atlas_height = mask.height as f32;
    let (u0, v0, u1, v1) = if mask.width == 1 && mask.height == 1 {
        // Stretching a single texel would filter in its empty neighbours, so solid fills
        // sample only its centre.
        let (u, v) = (atlas_width / 2.0, atlas_height / 2.0);
        (u, v, u, v)
    } else {
        (
            (visible.x - rect.x) / rect.width * atlas_width,
            (visible.y - rect.y) / rect.height * atlas_height,
            (visible.x + visible.width - rect.x) / rect.width * atlas_width,
            (visible.y + visible.height - rect.y) / rect.height * atlas_height,
        )
    };
    let [ndc_left, ndc_top] = position(scene, visible.x, visible.y);
    let [ndc_right, ndc_bottom] =
        position(scene, visible.x + visible.width, visible.y + visible.height);
    let colour = colour(mask_colour);
    Some(TextInstance {
        rect: [ndc_left, ndc_top, ndc_right, ndc_bottom],
        uv: [u0, v0, u1, v1],
        colour,
        atlas_transform: [atlas_left, atlas_top, 1.0 / atlas_size as f32, 0.0],
    })
}

fn push_image_quad(
    instances: &mut Vec<TextInstance>,
    scene: &Scene,
    run: &ImageRun,
    image_width: u32,
    image_height: u32,
) {
    let mut rect = run.rect;
    let clip = if run.zoom_id.is_some() {
        intersect(run.clip, run.rect)
    } else {
        run.clip
    };
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    let image_aspect = if run.transform.rotation == 90 || run.transform.rotation == 270 {
        image_height as f32 / image_width as f32
    } else {
        image_width as f32 / image_height as f32
    };
    let rect_aspect = rect.width / rect.height;
    let (mut u0, mut v0, mut u1, mut v1) = (0.0, 0.0, 1.0, 1.0);
    match run.fit {
        ImageFit::Cover if run.zoom_id.is_some() && image_aspect > rect_aspect => {
            let width = rect.height * image_aspect;
            rect.x += (rect.width - width) / 2.0;
            rect.width = width;
        }
        ImageFit::Cover if run.zoom_id.is_some() => {
            let height = rect.width / image_aspect;
            rect.y += (rect.height - height) / 2.0;
            rect.height = height;
        }
        ImageFit::Cover if image_aspect > rect_aspect => {
            let visible = rect_aspect / image_aspect;
            u0 = (1.0 - visible) / 2.0;
            u1 = 1.0 - u0;
        }
        ImageFit::Cover => {
            let visible = image_aspect / rect_aspect;
            v0 = (1.0 - visible) / 2.0;
            v1 = 1.0 - v0;
        }
        ImageFit::Contain if image_aspect > rect_aspect => {
            let height = rect.width / image_aspect;
            rect.y += (rect.height - height) / 2.0;
            rect.height = height;
        }
        ImageFit::Contain => {
            let width = rect.height * image_aspect;
            rect.x += (rect.width - width) / 2.0;
            rect.width = width;
        }
    }

    rect = Rect {
        x: rect.x * run.transform.scale + run.transform.translation_x,
        y: rect.y * run.transform.scale + run.transform.translation_y,
        width: rect.width * run.transform.scale,
        height: rect.height * run.transform.scale,
    };

    let visible = intersect(rect, clip);
    if visible.width <= 0.0 || visible.height <= 0.0 {
        return;
    }
    let source_width = u1 - u0;
    let source_height = v1 - v0;
    let clipped_u0 = u0 + (visible.x - rect.x) / rect.width * source_width;
    let clipped_v0 = v0 + (visible.y - rect.y) / rect.height * source_height;
    let clipped_u1 = u0 + (visible.x + visible.width - rect.x) / rect.width * source_width;
    let clipped_v1 = v0 + (visible.y + visible.height - rect.y) / rect.height * source_height;
    let [left, top] = position(scene, visible.x, visible.y);
    let [right, bottom] = position(scene, visible.x + visible.width, visible.y + visible.height);
    // Avatar images reuse the tint attribute for centre and signed radii.
    // Negative Y selects circular clipping; negative X adds the unread ring.
    let colour = if let Some(unread) = run.avatar {
        let [cx, cy] = position(scene, rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
        [cx, cy, rect.width / scene.width as f32 * if unread { -1.0 } else { 1.0 }, -rect.height / scene.height as f32]
    } else if run.transform.rotation != 0 {
        // Negative blue selects UV rotation; negative alpha remains avatar-only.
        [run.transform.rotation as f32, 0.0, -1.0, 1.0]
    } else { [1.0; 4] };
    instances.push(TextInstance {
        rect: [left, top, right, bottom],
        uv: [clipped_u0, clipped_v0, clipped_u1, clipped_v1],
        colour,
        atlas_transform: [0.; 4],
    });
}

fn push_system_glyph_quad(
    instances: &mut Vec<TextInstance>,
    scene: &Scene,
    rect: Rect,
    clip: Rect,
    glyph: CachedSystemGlyph,
) {
    let visible = intersect(rect, clip);
    if visible.width <= 0.0 || visible.height <= 0.0 {
        return;
    }
    let atlas_size = SYSTEM_GLYPH_ATLAS_SIZE as f32;
    let u0 = glyph.atlas_x as f32 / atlas_size;
    let v0 = glyph.atlas_y as f32 / atlas_size;
    let glyph_uv_size = glyph.size as f32 / atlas_size;
    let clipped_u0 = u0 + (visible.x - rect.x) / rect.width * glyph_uv_size;
    let clipped_v0 = v0 + (visible.y - rect.y) / rect.height * glyph_uv_size;
    let clipped_u1 = u0 + (visible.x + visible.width - rect.x) / rect.width * glyph_uv_size;
    let clipped_v1 = v0 + (visible.y + visible.height - rect.y) / rect.height * glyph_uv_size;
    let [left, top] = position(scene, visible.x, visible.y);
    let [right, bottom] = position(scene, visible.x + visible.width, visible.y + visible.height);
    let colour = [1.0; 4];
    instances.push(TextInstance {
        rect: [left, top, right, bottom],
        uv: [clipped_u0, clipped_v0, clipped_u1, clipped_v1],
        colour,
        atlas_transform: [0.; 4],
    });
}

fn position(scene: &Scene, x: f32, y: f32) -> [f32; 2] {
    [
        x / scene.width as f32 * 2.0 - 1.0,
        1.0 - y / scene.height as f32 * 2.0,
    ]
}

fn contains(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.width <= outer.x + outer.width
        && inner.y + inner.height <= outer.y + outer.height
}

fn intersect(first: Rect, second: Rect) -> Rect {
    let left = first.x.max(second.x);
    let top = first.y.max(second.y);
    let right = (first.x + first.width).min(second.x + second.width);
    let bottom = (first.y + first.height).min(second.y + second.height);
    Rect {
        x: left,
        y: top,
        width: (right - left).max(0.0),
        height: (bottom - top).max(0.0),
    }
}

fn colour(colour: Colour) -> [f32; 4] {
    [colour.red, colour.green, colour.blue, colour.alpha]
}

#[cfg(feature = "perf")]
fn elapsed_ns(started: Instant) -> u64 {
    started.elapsed().as_nanos() as u64
}
