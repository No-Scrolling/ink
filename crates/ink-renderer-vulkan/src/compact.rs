use crate::glyph_atlas::{
    AtlasLocation, AtlasSpace, CachedGlyph, CachedMask, GlyphAtlas, MAX_PAGES, MaskUpload,
};
use crate::gpu;
#[cfg(feature = "perf")]
use std::time::Instant;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

use ab_glyph::{Font, PxScale, ScaleFont};
#[cfg(any(feature = "image", not(target_os = "android")))]
use anyhow::Context;
#[cfg(any(feature = "image", not(target_os = "android")))]
use ink_core::IMAGE_CACHE_BYTES;
use anyhow::{Result, anyhow};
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

// Keep the decoder's allocation or a reference to the remote frame until
// the GPU staging buffer is ready. Neither path needs an intermediate copy.
pub(crate) enum Pixels {
    Decoded(Vec<u8>),
    Shared(std::sync::Arc<[u8]>),
}

impl AsRef<[u8]> for Pixels {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Decoded(bytes) => bytes,
            Self::Shared(bytes) => bytes,
        }
    }
}

const INITIAL_QUADS: usize = if ink_core::COMPILED_SCREEN { 8 } else { 64 };
const MAX_GLYPHS: usize = 512;
const INITIAL_GLYPHS: usize = if ink_core::COMPILED_SCREEN { 32 } else { MAX_GLYPHS };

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

struct InstanceBuffer<T> {
    buffer: Option<gpu::Buffer>,
    capacity: usize,
    instances: Vec<T>,
    label: &'static str,
}

impl<T: Pod + PartialEq> InstanceBuffer<T> {
    #[cfg(feature = "perf")]
    fn capacity_bytes(&self) -> usize {
        self.capacity * size_of::<T>()
    }

    fn new(device: &gpu::Device, label: &'static str, capacity: usize) -> Self {
        Self {
            buffer: Some(raw_instance_buffer::<T>(device, label, capacity)),
            capacity,
            instances: Vec::new(),
            label,
        }
    }

    fn lazy(label: &'static str) -> Self {
        Self {
            buffer: None,
            capacity: 0,
            instances: Vec::new(),
            label,
        }
    }

    fn buffer(&self) -> &gpu::Buffer {
        self.buffer
            .as_ref()
            .expect("instances uploaded before drawing")
    }

    fn write(&mut self, device: &gpu::Device, queue: &gpu::Queue, instances: &[T]) -> usize {
        let resized = instances.len() > self.capacity;
        if resized {
            self.capacity = instances.len().next_power_of_two();
            self.buffer = Some(raw_instance_buffer::<T>(device, self.label, self.capacity));
        }
        let start = if resized {
            0
        } else {
            self.instances
                .iter()
                .zip(instances)
                .position(|(current, next)| current != next)
                .unwrap_or(self.instances.len().min(instances.len()))
        };
        if start == instances.len() {
            self.instances.truncate(start);
            return 0;
        }
        let end = if resized || self.instances.len() != instances.len() {
            instances.len()
        } else {
            self.instances
                .iter()
                .zip(instances)
                .rposition(|(current, next)| current != next)
                .map_or(start, |index| index + 1)
        };
        self.write_range(queue, instances, start..end)
    }

    fn write_range(&mut self, queue: &gpu::Queue, instances: &[T], range: Range<usize>) -> usize {
        let Range { start, end } = range;
        queue.write_buffer(
            self.buffer(),
            (start * size_of::<T>()) as u64,
            bytemuck::cast_slice(&instances[start..end]),
        );
        if self.instances.len() == instances.len() {
            self.instances[start..end].copy_from_slice(&instances[start..end]);
        } else {
            self.instances.truncate(start);
            self.instances.extend_from_slice(&instances[start..]);
        }
        (end - start) * size_of::<T>()
    }
}

#[derive(Clone, Copy, PartialEq)]
struct View {
    light: bool,
    clip: Option<Rect>,
    offset: f32,
    bar: Option<ink_core::ScrollBar>,
    bar_visible: bool,
}

impl View {
    fn content_damage(self, previous: Option<Self>, scene: &Scene, mut changes: Damage) -> Option<Damage> {
        if changes.left >= changes.right || changes.top >= changes.bottom {
            return None;
        }
        let previous = previous?;
        // Include any simultaneous scroll or thumb fade, including its last frame.
        if self != previous || self.bar_visible {
            changes.include(self.scroll_damage(previous, scene)?);
        }
        Some(changes)
    }

    fn scroll_damage(self, previous: Self, scene: &Scene) -> Option<Damage> {
        if self.light != previous.light || self.clip != previous.clip || self.bar != previous.bar {
            return None;
        }
        if self.offset != previous.offset {
            return Damage::bounds(scene, self.clip?);
        }
        // The thumb can be wider than its track. Include the whole lane even on
        // the last fade frame, when there are no overlay instances left to draw.
        let bar = self.bar?;
        let width = bar.thumb_width.max(bar.track.width);
        Damage::bounds(scene, Rect {
            x: bar.track.x - (width - bar.track.width) * 0.5 - 1.,
            y: bar.track.y - 1.,
            width: width + 2.,
            height: bar.track.height + 2.,
        })
    }
}

// Pixel bounds of the region to clear and redraw.
#[derive(Clone, Copy)]
pub(crate) struct Damage {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Damage {
    pub const EMPTY: Self = Self { left: u32::MAX, top: u32::MAX, right: 0, bottom: 0 };

    fn bounds(scene: &Scene, rect: Rect) -> Option<Self> {
        let left = rect.x.floor() as u32;
        let top = rect.y.floor() as u32;
        let right = ((rect.x + rect.width).ceil() as u32).min(scene.width);
        let bottom = ((rect.y + rect.height).ceil() as u32).min(scene.height);
        (left < right && top < bottom).then_some(Self { left, top, right, bottom })
    }

    pub fn include(&mut self, other: Self) {
        self.left = self.left.min(other.left);
        self.top = self.top.min(other.top);
        self.right = self.right.max(other.right);
        self.bottom = self.bottom.max(other.bottom);
    }

    #[cfg(any(feature = "image", not(target_os = "android")))]
    fn image(&mut self, scene: &Scene, run: PreparedImageRun) {
        let mut rect = if run.transform == Default::default() {
            intersect(run.rect, run.clip)
        } else {
            // Zoom and rotation can move the image anywhere within its clip.
            run.clip
        };
        if run.scrolling {
            rect.y -= scene.scroll_offset - scene.scroll_origin;
        }
        if let Some(area) = Self::bounds(scene, rect) {
            self.include(area);
        }
    }

    fn glyph(&mut self, scene: &Scene, [left, top, right, bottom]: [f32; 4]) {
        let x = scene.width as f32 * 0.5;
        let y = scene.height as f32 * 0.5;
        self.include(Self {
            left: ((1. + left) * x - 1.) as u32,
            top: ((1. - top) * y - 1.) as u32,
            right: ((1. + right) * x + 2.) as u32,
            bottom: ((1. - bottom) * y + 2.) as u32,
        });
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
    width: u16,
    height: u16,
    rect: Rect,
    clip: Rect,
    colour: Colour,
    scrolling: bool,
}

impl From<&ink_core::MaskRun> for PreparedMaskRun {
    fn from(run: &ink_core::MaskRun) -> Self {
        Self {
            id: run.mask.id,
            width: run.mask.width,
            height: run.mask.height,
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

const GLYPHS_PER_BLOCK: u32 = 16;

// Vertical bounds in the same clip space as the vertex shader.
#[derive(Clone, Copy)]
struct Band {
    bottom: f32,
    top: f32,
}

impl Band {
    fn enclosing(instances: &[TextInstance]) -> Self {
        let mut band = Self { bottom: f32::INFINITY, top: f32::NEG_INFINITY };
        for instance in instances {
            band.bottom = band.bottom.min(instance.rect[3]);
            band.top = band.top.max(instance.rect[1]);
        }
        band
    }

    fn overlaps(self, other: Self) -> bool {
        self.top >= other.bottom && self.bottom <= other.top
    }
}

struct TextDraw {
    location: AtlasLocation,
    instances: Range<u32>,
    scrolling: bool,
    // Vertical bounds in clip space, in original blend order.
    blocks: Vec<Band>,
}

impl TextDraw {
    fn update_blocks(&mut self, instances: &[TextInstance]) {
        let range = self.instances.start as usize..self.instances.end as usize;
        self.blocks.clear();
        self.blocks.extend(instances[range].chunks(GLYPHS_PER_BLOCK as usize).map(Band::enclosing));
    }

    fn visible(&self, rows: Band) -> Range<u32> {
        // Trim only whole blocks. Masks and labels can overlap or appear in any order.
        let visible = |&block: &Band| rows.overlaps(block);
        let Some(first) = self.blocks.iter().position(visible) else { return 0..0 };
        let last = self.blocks.iter().rposition(visible).unwrap();
        let start = self.instances.start + first as u32 * GLYPHS_PER_BLOCK;
        let end = self.instances.start + (last as u32 + 1) * GLYPHS_PER_BLOCK;
        start..end.min(self.instances.end)
    }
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
                blocks: Vec::new(),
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
    images: HashMap<u64, CachedImage>,
    transient: HashSet<u64>,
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
            images: HashMap::new(),
            transient: HashSet::new(),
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
            queue.write_pixels(&cached.texture, [0, 0], [image.width, image.height], Pixels::Shared(image.pixels.clone()));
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
                        Pixels::Decoded(
                            miniz_oxide::inflate::decompress_to_vec_zlib(asset.bytes.as_ref())
                                .map_err(|error| {
                                    anyhow!("an Ink image could not be decompressed: {error:?}")
                                })?,
                        ),
                        asset.width,
                        asset.height,
                    ),
                    ImageAssetEncoding::Jpeg => {
                        let (width, height, pixels) = decode_encoded_image(asset.bytes.as_ref())?;
                        (Pixels::Decoded(pixels), width, height)
                    }
                },
                ImageData::Remote(image) => (
                    Pixels::Shared(image.pixels.clone()),
                    image.width,
                    image.height,
                ),
            };
            if width == 0 || height == 0 {
                return Err(anyhow!("an Ink image has invalid dimensions"));
            }
            let expected_length = width as usize * height as usize * 4;
            if pixels.as_ref().len() != expected_length {
                return Err(anyhow!("an Ink image has invalid pixel data"));
            }
            let texture = device.texture(width, height, false);
            queue.write_pixels(&texture, [0, 0], [width, height], pixels);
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

    fn trim(&mut self, protected: &HashSet<u64>) {
        // Rejected images remain available for their current draw, then retire when unpinned.
        for id in self.transient.extract_if(|id| !protected.contains(id)).collect::<Vec<_>>() {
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
        // Draws rejected by the policy still occupy GPU memory. Charge them
        // against cold textures, never against the current frame's pins.
        if self.transient.is_empty() { return; }
        let mut bytes = self.images.values().map(|image| image.bytes).sum::<usize>();
        if bytes <= self.policy.capacity() { return; }
        let mut cold: Vec<_> = self.images.iter()
            .filter(|(id, _)| !protected.contains(id))
            .map(|(&id, image)| (image.last_used, id))
            .collect();
        cold.sort_unstable();
        for (_, id) in cold {
            self.policy.forget(id);
            bytes -= self.images.remove(&id).unwrap().bytes;
            if bytes <= self.policy.capacity() { break; }
        }
    }
}

#[cfg(target_os = "android")]
fn decode_encoded_image(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    crate::android_image::decode(bytes)
}

#[cfg(not(target_os = "android"))]
#[cfg(not(feature = "offscreen"))]
fn decode_encoded_image(_bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    Err(anyhow!("encoded bundled images require Android"))
}

#[cfg(all(not(target_os = "android"), feature = "offscreen"))]
fn decode_encoded_image(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    let image = image::load_from_memory(bytes)?.into_rgba8();
    Ok((image.width(), image.height(), image.into_raw()))
}

#[cfg(any(feature = "image", not(target_os = "android")))]
struct ImageDraw {
    rows: Band,
    id: u64,
    instances: Range<u32>,
    scrolling: bool,
}

struct SystemGlyphDraw {
    rows: Band,
    page: usize,
    instances: Range<u32>,
    scrolling: bool,
}

#[derive(Debug)]
pub enum RenderOutcome {
    Presented,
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
    pub render_area_pixels: u64,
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
    scroll_translation: Option<f32>,
    quad_pipeline: gpu::RenderPipeline,
    quad_buffer: InstanceBuffer<QuadInstance>,
    overlay_buffer: InstanceBuffer<QuadInstance>,
    overlay_instances: Vec<QuadInstance>,
    /// Created when a scene first draws a path.
    line_pipeline: Option<gpu::RenderPipeline>,
    line_buffer: InstanceBuffer<LineInstance>,
    text_pipeline: gpu::RenderPipeline,
    text_buffer: InstanceBuffer<TextInstance>,
    #[cfg(any(feature = "image", not(target_os = "android")))]
    image_buffer: InstanceBuffer<TextInstance>,
    #[cfg(any(feature = "image", not(target_os = "android")))]
    image_cache: ImageCache,
    system_glyph_buffer: InstanceBuffer<TextInstance>,
    system_glyph_atlas: SystemGlyphAtlas,
    glyph_atlas: GlyphAtlas,
    prepared: PreparedScene,
    last_view: Option<View>,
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
        unsafe { self.surface.attach(window, width, height)? };
        self.config.width = width;
        self.config.height = height;
        Ok(())
    }

    /// Adjust retention without touching any textures in use by a submitted frame.
    /// The next image preparation retires evictions after waiting for its fence.
    #[cfg(any(feature = "image", not(target_os = "android")))]
    pub fn set_image_cache_budget(&mut self, bytes: usize) {
        self.image_cache.policy_changed |= self.image_cache.policy.resize(bytes.min(IMAGE_CACHE_BYTES));
    }

    /// Release the window while retaining the device and current draws.
    pub fn detach(&mut self) {
        self.surface.detach();
        #[cfg(any(feature = "image", not(target_os = "android")))]
        if !self.surface.attached() {
            self.set_image_cache_budget(8 * 1024 * 1024);
            let pinned = self.prepared.image_draws.iter().map(|draw| draw.id)
                .chain(self.prepared.preloaded_images.iter().map(|&(id, _)| id)).collect();
            self.image_cache.trim(&pinned);
        }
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
        let quad_buffer = InstanceBuffer::new(&device, "Ink quad instances", INITIAL_QUADS);
        let overlay_buffer = InstanceBuffer::new(&device, "Ink overlay instances", 3);
        let text_buffer = InstanceBuffer::new(&device, "Ink text instances", INITIAL_GLYPHS);
        #[cfg(any(feature = "image", not(target_os = "android")))]
        let image_buffer = InstanceBuffer::lazy("Ink image instances");
        let system_glyph_atlas = SystemGlyphAtlas::new();
        #[cfg(any(feature = "image", not(target_os = "android")))]
        let image_cache = ImageCache::new();
        let system_glyph_buffer = InstanceBuffer::lazy("Ink system glyph instances");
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
            scroll_translation: None,
            quad_pipeline,
            quad_buffer,
            overlay_buffer,
            overlay_instances: Vec::with_capacity(2),
            line_pipeline: None,
            line_buffer: InstanceBuffer::lazy("Ink line instances"),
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
            last_view: None,
            #[cfg(feature = "perf")]
            perf: RenderPerfMetrics::default(),
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.resize(self.config.width, self.config.height);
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
        // A failed, deferred or interrupted draw breaks the chain of edits.
        let previous = self.last_view.take();
        let view = View {
            light: scene.light,
            clip: scene.scroll_clip,
            offset: scene.scroll_offset - scene.scroll_origin,
            bar: scene.scroll_bar,
            bar_visible: scene.scroll_bar.is_some() && scene.scroll_bar_alpha > 0.,
        };
        let mut damage = None;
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
        if !ink_core::ASCII_SCREEN && self.system_glyph_atlas.begin_scene(scene, &self.queue) {
            self.prepared.ready = false;
            self.prepared.text_runs.clear();
        }
        if !self.prepared.ready || self.prepared.revision != scene.revision {
            if !ink_core::ASCII_SCREEN && let Some(request) = self.system_glyph_atlas.request(scene, &self.queue) {
                return Ok(RenderOutcome::NeedsSystemGlyph(request));
            }
            #[cfg(feature = "perf")]
            let prepare_started = Instant::now();
            #[cfg(feature = "perf")]
            let prepare_trace = PerfTraceSection::new(b"Ink prepare\0");
            match self.prepare(scene) {
                Ok(changes) => damage = view.content_damage(previous, scene, changes),
                Err(error) => {
                    self.prepared.ready = false;
                    return Err(error);
                }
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
            let mut changes = Damage::EMPTY;
            self.refresh_images(scene, &mut changes)?;
            damage = view.content_damage(previous, scene, changes);
            #[cfg(feature = "perf")]
            {
                drop(prepare_trace);
                self.perf.prepare_ns += elapsed_ns(prepare_started);
            }
        } else if let Some(previous) = previous {
            damage = view.scroll_damage(previous, scene);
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
        let scroll_y = (scene.scroll_offset - scene.scroll_origin) * 2.0 / scene.height as f32;
        if self.scroll_translation != Some(scroll_y) {
            self.queue.write_buffer(
                &self.scroll_transform_buffer,
                0,
                bytemuck::bytes_of(&TransformUniform {
                    translation: [0.0, scroll_y, 0.0, 0.0],
                }),
            );
            self.scroll_translation = Some(scroll_y);
            #[cfg(feature = "perf")]
            { self.perf.uploaded_bytes += size_of::<TransformUniform>() as u64; }
        }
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
            self.perf.uploaded_bytes += _overlay_uploaded_bytes as u64;
            #[cfg(any(feature = "image", not(target_os = "android")))]
            let (image_misses, image_bytes) = self.image_cache.take_perf();
            #[cfg(not(any(feature = "image", not(target_os = "android"))))]
            let (image_misses, image_bytes) = (0, 0);
            let (glyph_misses, glyph_bytes) = self.glyph_atlas.take_perf();
            let (system_glyph_misses, system_glyph_bytes) = self.system_glyph_atlas.take_perf();
            self.perf.cache_misses += image_misses + glyph_misses + system_glyph_misses;
            self.perf.uploaded_bytes += image_bytes + glyph_bytes + system_glyph_bytes;
        }

        #[cfg(feature = "perf")]
        let acquire_started = Instant::now();
        #[cfg(feature = "perf")]
        let acquire_trace = PerfTraceSection::new(b"Ink acquire\0");
        #[cfg(feature = "perf")]
        let (mut texture_instances, mut texture_draws) = (0_u64, 0_u64);
        let streaming_text = !self.prepared.text.atlas_batches.is_empty();
        let Some(mut pass) = self.surface.begin(scene.light, streaming_text, damage)? else {
            return Ok(RenderOutcome::Deferred);
        };
        #[cfg(feature = "perf")]
        {
            #[cfg(not(target_arch = "wasm32"))]
            { self.perf.render_area_pixels += pass.render_area_pixels(); }
            drop(acquire_trace);
            self.perf.acquire_ns += elapsed_ns(acquire_started);
        }
        #[cfg(feature = "perf")]
        let upload_started = Instant::now();
        #[cfg(feature = "perf")]
        let upload_trace = PerfTraceSection::new(b"Ink upload\0");
        // The acquired image can have older damage than the current scene.
        #[cfg(not(target_arch = "wasm32"))]
        let (top, bottom) = pass.render_rows();
        #[cfg(target_arch = "wasm32")]
        let (top, bottom) = (0, scene.height);
        let band = |top: u32, bottom: u32| Band {
            top: 1. - top as f32 * 2. / scene.height as f32,
            bottom: 1. - bottom as f32 * 2. / scene.height as f32,
        };
        let fixed = band(top, bottom);
        let mut moving = match scene.scroll_clip.and_then(|clip| Damage::bounds(scene, clip)) {
            Some(clip) => band(top.max(clip.top), bottom.min(clip.bottom)),
            None => fixed,
        };
        moving.top -= scroll_y;
        moving.bottom -= scroll_y;
        let visible_rows = |scrolling: bool| if scrolling { moving } else { fixed };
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
                    if !visible_rows(draw.scrolling).overlaps(draw.rows) { continue; }
                    #[cfg(feature = "perf")]
                    {
                        texture_instances += draw.instances.len() as u64;
                        texture_draws += 1;
                    }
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
            if !ink_core::ASCII_SCREEN && !self.prepared.text.system_draws.is_empty() {
                pass.set_pipeline(&self.text_pipeline);
                pass.set_vertex_buffer(0, self.system_glyph_buffer.buffer());
                for draw in &self.prepared.text.system_draws {
                    if !visible_rows(draw.scrolling).overlaps(draw.rows) { continue; }
                    #[cfg(feature = "perf")]
                    {
                        texture_instances += draw.instances.len() as u64;
                        texture_draws += 1;
                    }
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
                    let instances = draw.visible(visible_rows(draw.scrolling));
                    if instances.is_empty() { continue; }
                    #[cfg(feature = "perf")]
                    {
                        texture_instances += instances.len() as u64;
                        texture_draws += 1;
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
                    pass.draw(0..6, instances);
                }
                reset_scissor(&mut pass, scene);
            }
            if !ink_core::COMPILED_SCREEN && let Some(pipeline) = &self.line_pipeline {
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
        }

        #[cfg(feature = "perf")]
        {
            drop(encode_trace);
            self.perf.encode_ns += elapsed_ns(encode_started);
            let range_length = |range: &Range<u32>| u64::from(range.end - range.start);
            let instances = range_length(&self.prepared.quad_fixed)
                + range_length(&self.prepared.quad_scroll)
                + range_length(&self.prepared.line_fixed)
                + range_length(&self.prepared.line_scroll)
                + texture_instances
                + u64::from(overlay_end);
            let draw_calls = u64::from(!self.prepared.quad_fixed.is_empty())
                + u64::from(!self.prepared.quad_scroll.is_empty())
                + texture_draws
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
        if presented {
            self.last_view = Some(view);
        }
        #[cfg(feature = "perf")]
        {
            drop(submit_present_trace);
            self.perf.submit_present_ns += elapsed_ns(submit_present_started);
            self.perf.frame_ns += elapsed_ns(frame_started);
            drop(frame_trace);
        }
        Ok(if presented { RenderOutcome::Presented } else { RenderOutcome::Deferred })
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
    pub fn presentation_times(&mut self) -> Result<Option<Vec<(u32, u64)>>> {
        self.surface.presentation_times()
    }

    #[cfg(feature = "display-timing")]
    pub fn display_queued(&mut self, target: u64, period: u64) -> bool {
        self.surface.display_queued(target, period)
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
        let (image_buffer_bytes, image_instances, image_texture_bytes) = (
            self.image_buffer.capacity_bytes(), self.image_buffer.instances.capacity(),
            self.image_cache.images.values().map(|image| image.bytes).sum(),
        );
        #[cfg(not(any(feature = "image", not(target_os = "android"))))]
        let (image_buffer_bytes, image_instances, image_texture_bytes) = (0, 0, 0);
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
            instance_snapshot_capacity_bytes: (self.quad_buffer.instances.capacity()
                + self.overlay_buffer.instances.capacity())
                * size_of::<QuadInstance>()
                + (self.text_buffer.instances.capacity()
                    + image_instances
                    + self.system_glyph_buffer.instances.capacity()
                    + self.prepared.text.instances.capacity()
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

    fn prepare(&mut self, scene: &Scene) -> Result<Damage> {
        let mut other_changes = false;
        let mut damage = Damage::EMPTY;
        let viewport_changed =
            self.prepared.width != scene.width || self.prepared.height != scene.height;
        if viewport_changed {
            self.prepared.text_runs.clear();
        }
        if !self.prepared.ready || viewport_changed || self.prepared.quads != scene.quads {
            other_changes = true;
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
        if !ink_core::COMPILED_SCREEN && (!self.prepared.ready || viewport_changed || self.prepared.lines != scene.lines) {
            other_changes = true;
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

        if !self.prepared.ready
            || viewport_changed
            || (!self.prepared.text.matches(scene) && !self.patch_text(scene, &mut damage)?)
        {
            other_changes = true;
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
            self.refresh_images(scene, &mut damage)?;
        }

        self.prepared.revision = scene.revision;
        self.prepared.image_revision = scene.image_revision;
        self.prepared.width = scene.width;
        self.prepared.height = scene.height;
        self.prepared.ready = true;
        Ok(if other_changes { Damage::EMPTY } else { damage })
    }

    #[cfg(not(any(feature = "image", not(target_os = "android"))))]
    fn refresh_images(&mut self, scene: &Scene, _: &mut Damage) -> Result<()> {
        self.prepared.image_revision = scene.image_revision;
        Ok(())
    }

    #[cfg(any(feature = "image", not(target_os = "android")))]
    fn refresh_images(&mut self, scene: &Scene, damage: &mut Damage) -> Result<()> {
        let (images, draws) = self.image_scene_instances(scene)?;
        let _uploaded_bytes = self.image_buffer.write(&self.device, &self.queue, &images);
        #[cfg(feature = "perf")]
        {
            self.perf.uploaded_bytes += _uploaded_bytes as u64;
        }
        self.prepared.image_draws = draws;
        let runs = &mut self.prepared.images;
        for (i, next) in scene.images.iter().map(PreparedImageRun::from).enumerate() {
            if let Some(old) = runs.get_mut(i) {
                if *old == next {
                    continue;
                }
                damage.image(scene, *old);
                *old = next;
            } else {
                runs.push(next);
            }
            damage.image(scene, next);
        }
        for old in runs.drain(scene.images.len()..) {
            damage.image(scene, old);
        }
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
            .trim(&draws.iter().map(|draw| draw.id).chain(scene.preloaded_images.iter().map(ImageData::id)).collect::<HashSet<_>>());
        Ok((images, draws))
    }

    // Fixed text and masks precede scrolling text. When a few labels keep
    // their glyph slots and atlas bindings, both draw ranges still fit.
    fn patch_text(&mut self, scene: &Scene, damage: &mut Damage) -> Result<bool> {
        let plan = &self.prepared.text;
        if scene.text.len() != plan.runs.len()
            || scene.text.len() != self.prepared.text_runs.len()
            || !plan.atlas_batches.is_empty()
            || self.glyph_atlas.is_large()
            || !prepared_masks_match(&plan.masks, &scene.masks)
        {
            return Ok(false);
        }
        let mut changed = Vec::new();
        let scroll_start = plan.draws.iter().find(|draw| draw.scrolling)
            .map_or(plan.instances.len(), |draw| draw.instances.start as usize);
        let mut offsets = [0, scroll_start];
        for (index, old) in self.prepared.text_runs.iter().enumerate() {
            // A cached screen can have a different set of reusable runs.
            if old.run != plan.runs[index] {
                return Ok(false);
            }
            let next = &scene.text[index];
            if old.run != *next {
                if old.run.scrolling != next.scrolling
                    || (next.scrolling && scene.scroll_offset != scene.scroll_origin)
                    || !old.system_glyphs.is_empty()
                    || changed.len() >= scene.text.len().div_ceil(2)
                {
                    return Ok(false);
                }
                changed.push((index, offsets[old.run.scrolling as usize]));
            }
            offsets[old.run.scrolling as usize] += old.text.len();
        }

        self.glyph_atlas.begin_frame();
        if !self.glyph_atlas.reuse(&plan.pages) {
            return Ok(false);
        }
        // Validate every edit before changing the retained plan or its buffers.
        let mut replacements = Vec::with_capacity(changed.len());
        for (index, start) in changed {
            let next = match self.prepare_text_run(scene, &scene.text[index]) {
                Ok(next) => next,
                Err(error) if error.is::<AtlasSpace>() => return Ok(false),
                Err(error) => return Err(error),
            };
            let old = &self.prepared.text_runs[index];
            let bindings = old.text.iter().map(|g| g.location);
            if !next.system_glyphs.is_empty() || !bindings.eq(next.text.iter().map(|g| g.location)) {
                return Ok(false);
            }
            replacements.push((index, start, next));
        }
        let mut bounds_changed = [false; 2];
        for (index, start, next) in replacements {
            let range = start..start + next.text.len();
            let instances = &mut self.prepared.text.instances;
            for (instance, glyph) in instances[range.clone()].iter_mut().zip(&next.text) {
                if *instance != glyph.instance {
                    bounds_changed[next.run.scrolling as usize] |= instance.rect[1] != glyph.instance.rect[1]
                        || instance.rect[3] != glyph.instance.rect[3];
                    damage.glyph(scene, instance.rect);
                    damage.glyph(scene, glyph.instance.rect);
                    *instance = glyph.instance;
                }
            }
            if self.text_buffer.instances[range.clone()] != instances[range.clone()] {
                let _bytes = self.text_buffer.write_range(&self.queue, instances, range);
                #[cfg(feature = "perf")]
                {
                    self.perf.uploaded_bytes += _bytes as u64;
                }
            }
            self.prepared.text.runs[index].clone_from(&next.run);
            self.prepared.text_runs[index] = next;
        }
        for draw in &mut self.prepared.text.draws {
            if bounds_changed[draw.scrolling as usize] {
                draw.update_blocks(&self.prepared.text.instances);
            }
        }
        Ok(true)
    }

    fn prepare_text(&mut self, scene: &Scene) -> Result<TextPlan> {
        let (geometry, atlas_batches) = self.prepare_text_geometry(scene)?;
        let TextGeometry {
            runs,
            instances,
            draws,
        } = geometry;
        let mut pages = [0; MAX_PAGES];
        let (system_instances, system_draws) = Self::system_draws(&runs);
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

    fn system_draws(runs: &[PreparedTextRun]) -> (Vec<TextInstance>, Vec<SystemGlyphDraw>) {
        if ink_core::ASCII_SCREEN {
            return (Vec::new(), Vec::new());
        }
        let mut groups = HashMap::<(bool, usize), Vec<TextInstance>>::new();
        for run in runs {
            for glyphs in &run.system_glyphs {
                groups
                    .entry((run.run.scrolling, glyphs.page))
                    .or_default()
                    .extend_from_slice(&glyphs.instances);
            }
        }
        let mut groups = groups.into_iter().collect::<Vec<_>>();
        groups.sort_by_key(|((scrolling, page), _)| (*scrolling, *page));
        let mut system_instances = Vec::new();
        let mut system_draws = Vec::with_capacity(groups.len());
        for ((scrolling, page), instances) in groups {
            let start = system_instances.len() as u32;
            let rows = Band::enclosing(&instances);
            system_instances.extend(instances);
            system_draws.push(SystemGlyphDraw {
                rows,
                page,
                instances: start..system_instances.len() as u32,
                scrolling,
            });
        }
        (system_instances, system_draws)
    }

    fn prepare_text_geometry(
        &mut self,
        scene: &Scene,
    ) -> Result<(TextGeometry, Vec<Vec<MaskUpload>>)> {
        // The full-size page is only needed while rendering an oversized glyph or mask.
        if self.glyph_atlas.is_large() {
            self.glyph_atlas.restore_pages(&self.queue);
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
                    Some(AtlasSpace::LargerPage(size)) => {
                        self.glyph_atlas.resize(&self.queue, *size);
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
                let mask = self.glyph_atlas.mask(&self.queue, &run.mask)?;
                if let Some(instance) =
                    mask_quad(scene, run.rect, run.clip, mask, run.colour, self.glyph_atlas.size)
                {
                    geometry.push(mask.location, instance, scrolling);
                }
            }
        }
        for draw in &mut geometry.draws {
            draw.update_blocks(&geometry.instances);
        }
        Ok(geometry)
    }

    fn prepare_text_runs(&mut self, scene: &Scene) -> Result<Vec<PreparedTextRun>> {
        let mut previous = HashMap::<SmolStr, Vec<PreparedTextRun>>::new();
        // Consume duplicates from the tail in their original order. Swapping a
        // distant label into the next slot adds rounding to unchanged glyphs.
        for prepared in std::mem::take(&mut self.prepared.text_runs).into_iter().rev() {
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
                    && let Some(index) = candidates.iter().rposition(|prepared| {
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
                    if prepared.run == *run { return Ok(prepared); }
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
        let mut system_glyphs = HashMap::<usize, Vec<TextInstance>>::new();
        let clip = intersect(run.rect, run.clip);
        if clip.width > 0.0 && clip.height > 0.0 {
            let size = run.font_size.round().clamp(1.0, u16::MAX as f32) as u16;
            let scaled = font.as_scaled(PxScale::from(size as f32));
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
            let baseline = run.rect.y + (run.rect.height - scaled.height()) / 2.0 + scaled.ascent();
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
                    let cached = self.glyph_atlas.character(&self.queue, character, run.style.weight, size)?;
                    let font_index = cached.font_index;
                    let scaled = cached.font.as_scaled(PxScale::from(size as f32));
                    let id = cached.id;
                    let tabular = run.style.tabular_numbers && character.is_ascii_digit();
                    let glyph_advance = cached.advance;
                    let advance = if tabular {
                        tabular_digit_width(size as f32, run.style.weight)
                    } else {
                        glyph_advance
                    };
                    if tabular {
                        previous = None;
                    }
                    if let Some((previous_index, previous_glyph)) = previous {
                        if previous_index == font_index {
                            pen_x += scaled.kern(previous_glyph, id);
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
            let rows = Band::enclosing(&instances[start as usize..]);
            if let Some(previous) = draws.last_mut()
                && previous.id == run.image.id()
            {
                previous.rows.top = previous.rows.top.max(rows.top);
                previous.rows.bottom = previous.rows.bottom.min(rows.bottom);
                previous.instances.end = end;
                continue;
            }
            draws.push(ImageDraw {
                rows,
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

fn raw_instance_buffer<T>(
    device: &gpu::Device,
    _label: &'static str,
    instances: usize,
) -> gpu::Buffer {
    device.buffer(instances.max(1) * size_of::<T>(), false)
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
    if let Some(r) = Damage::bounds(scene, clip) {
        pass.set_scissor_rect(r.left, r.top, r.right - r.left, r.bottom - r.top);
    } else {
        pass.set_scissor_rect(0, 0, 0, 0);
    }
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
