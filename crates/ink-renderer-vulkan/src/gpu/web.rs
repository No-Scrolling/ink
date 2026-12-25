//! WebGPU resources for browser builds. The page owns the device; Rust names resources by handle.
//!
//! WebGPU orders queue writes before later submissions, so uploads go straight to the queue
//! and frames never wait for one another.
use crate::glyph_atlas::MaskUpload;
use ink_error::{Result, error};
use std::{ops::Range, rc::Rc, sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}}};

#[link(wasm_import_module = "ink_gpu")]
unsafe extern "C" {
    fn buffer_create(size: u32, uniform: u32) -> u32;
    fn buffer_write(id: u32, offset: u32, bytes: *const u8, length: u32);
    fn texture_create(width: u32, height: u32, mask: u32) -> u32;
    fn texture_write(
        id: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        bytes: *const u8,
        length: u32,
    );
    fn texture_clear(id: u32);
    fn release(id: u32);
    fn frame_begin(light: u32) -> u32;
    fn frame_pause();
    fn frame_resume();
    fn set_pipeline(kind: u32);
    fn set_bind_group(index: u32, id: u32);
    fn set_vertex_buffer(id: u32);
    fn set_scissor(x: u32, y: u32, width: u32, height: u32);
    fn draw(vertices: u32, instances: u32, first_vertex: u32, first_instance: u32);
    fn frame_end();
}

pub type TextureFormat = u32;
pub type Queue = Device;

pub fn surface_lost(_error: &ink_error::Error) -> bool {
    false
}

pub struct SurfaceConfiguration {
    pub width: u32,
    pub height: u32,
    pub format: TextureFormat,
}

/// A page resource, released when the last Rust handle drops.
struct Handle {
    id: u32,
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { release(self.id) }
    }
}

/// Whether a texture was written since the last frame compared.
static TEXTURES_CHANGED: AtomicBool = AtomicBool::new(false);

#[derive(Clone)]
pub struct Device;

#[derive(Clone)]
pub struct Buffer(Rc<Handle>);

#[derive(Clone)]
pub struct Texture(Rc<TextureInner>);
struct TextureInner {
    handle: Handle,
    width: u32,
    height: u32,
    channels: usize,
}

pub enum BindGroup {
    Uniform(Buffer),
    Texture(Texture),
}
impl BindGroup {
    fn id(&self) -> u32 {
        match self {
            Self::Uniform(buffer) => buffer.0.id,
            Self::Texture(texture) => texture.0.handle.id,
        }
    }
}
impl Buffer {
    pub fn bind_group(&self) -> BindGroup {
        BindGroup::Uniform(self.clone())
    }
}
impl Texture {
    pub fn bind_group(&self) -> BindGroup {
        BindGroup::Texture(self.clone())
    }
}

#[derive(Clone, Copy)]
pub enum PipelineKind {
    Quad,
    Text,
    Line,
}

pub struct RenderPipeline(PipelineKind);

impl Device {
    pub fn buffer(&self, size: usize, uniform: bool) -> Buffer {
        let id = unsafe { buffer_create(size as u32, uniform as u32) };
        Buffer(Rc::new(Handle { id }))
    }

    pub fn write_buffer(&self, buffer: &Buffer, offset: u64, bytes: &[u8]) {
        unsafe {
            buffer_write(
                buffer.0.id,
                offset as u32,
                bytes.as_ptr(),
                bytes.len() as u32,
            )
        }
    }

    pub fn texture(&self, width: u32, height: u32, mask: bool) -> Texture {
        let id = unsafe { texture_create(width, height, mask as u32) };
        Texture(Rc::new(TextureInner {
            handle: Handle { id },
            width,
            height,
            channels: if mask { 1 } else { 4 },
        }))
    }

    pub fn write_texture(&self, texture: &Texture, origin: [u32; 2], size: [u32; 2], bytes: &[u8]) {
        let inner = &texture.0;
        assert!(origin[0] + size[0] <= inner.width && origin[1] + size[1] <= inner.height);
        assert_eq!(
            bytes.len(),
            size[0] as usize * size[1] as usize * inner.channels
        );
        TEXTURES_CHANGED.store(true, Relaxed);
        unsafe {
            texture_write(
                inner.handle.id,
                origin[0],
                origin[1],
                size[0],
                size[1],
                bytes.as_ptr(),
                bytes.len() as u32,
            )
        }
    }

    pub fn write_texture_shared(
        &self,
        texture: &Texture,
        origin: [u32; 2],
        size: [u32; 2],
        pixels: Arc<[u8]>,
    ) {
        self.write_texture(texture, origin, size, &pixels);
    }

    pub fn clear_texture(&self, texture: &Texture) {
        TEXTURES_CHANGED.store(true, Relaxed);
        unsafe { texture_clear(texture.0.handle.id) }
    }

    /// Writes reach the queue immediately, so there is nothing pending to discard.
    pub fn discard_texture_uploads(&self, _textures: &[&Texture]) {}

    pub fn take_texture_changes(&self) -> bool {
        TEXTURES_CHANGED.swap(false, Relaxed)
    }

    pub fn pipeline_cache_data(&self) -> Result<Vec<u8>> {
        Ok(Vec::new())
    }

    pub fn pipeline(&self, _format: TextureFormat, kind: PipelineKind) -> Result<RenderPipeline> {
        Ok(RenderPipeline(kind))
    }
}

pub struct Surface {
    attached: bool,
}

impl Surface {
    pub fn web() -> Self {
        Self { attached: true }
    }

    /// # Safety
    /// Browser builds have no native windows; this always fails.
    pub unsafe fn new(
        _window: *mut std::ffi::c_void,
        _width: u32,
        _height: u32,
        _cache: &[u8],
    ) -> Result<Self> {
        Err(error!("native windows are unavailable in browsers"))
    }

    pub fn prepare(_cache: &[u8]) -> Result<Self> {
        Err(error!("native windows are unavailable in browsers"))
    }

    /// # Safety
    /// Browser builds have no native windows; this always fails.
    pub unsafe fn attach(
        &mut self,
        _window: *mut std::ffi::c_void,
        _width: u32,
        _height: u32,
    ) -> Result<()> {
        Err(error!("native windows are unavailable in browsers"))
    }

    pub fn attached(&self) -> bool {
        self.attached
    }

    pub fn detach(&mut self) {
        self.attached = false;
    }

    pub fn device(&self) -> Device {
        Device
    }

    pub fn format(&self) -> TextureFormat {
        0
    }

    /// The page sizes the canvas to the scene.
    pub fn resize(&mut self, _width: u32, _height: u32) {}

    pub fn outdated(&self) -> bool {
        false
    }

    pub fn frame_ready(&self) -> Result<bool> {
        Ok(true)
    }

    pub fn wait_for_frame(&mut self) -> Result<()> {
        Ok(())
    }

    pub fn begin(&mut self, light: bool, _stream: bool) -> Result<Option<RenderPass<'_>>> {
        Ok((unsafe { frame_begin(light as u32) } != 0).then_some(RenderPass { _surface: self }))
    }
}

pub struct RenderPass<'a> {
    _surface: &'a mut Surface,
}

impl RenderPass<'_> {
    pub fn upload(&mut self, _queue: &Queue) {}

    pub fn reload_mask_texture(&mut self, queue: &Queue, texture: &Texture, writes: &[MaskUpload]) {
        unsafe { frame_pause() };
        queue.clear_texture(texture);
        for write in writes {
            queue.write_texture(texture, write.origin, write.size, &write.pixels);
        }
        unsafe { frame_resume() };
    }

    pub fn set_pipeline(&mut self, pipeline: &RenderPipeline) {
        unsafe { set_pipeline(pipeline.0 as u32) }
    }

    pub fn set_bind_group(&mut self, index: u32, group: &BindGroup) {
        unsafe { set_bind_group(index, group.id()) }
    }

    pub fn set_vertex_buffer(&mut self, _index: u32, buffer: &Buffer) {
        unsafe { set_vertex_buffer(buffer.0.id) }
    }

    pub fn set_scissor_rect(&mut self, x: u32, y: u32, width: u32, height: u32) {
        unsafe { set_scissor(x, y, width, height) }
    }

    pub fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        unsafe {
            draw(
                vertices.end - vertices.start,
                instances.end - instances.start,
                vertices.start,
                instances.start,
            )
        }
    }

    pub fn finish(&mut self) -> Result<bool> {
        unsafe { frame_end() }
        Ok(true)
    }
}
