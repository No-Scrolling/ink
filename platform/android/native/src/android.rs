use std::ffi::{CString, c_char, c_int};
use std::sync::{Arc, Mutex, Once, OnceLock};
#[cfg(feature = "benchmark")]
use std::time::Instant;

#[cfg(feature = "benchmark")]
use ink_core::PerfTraceSection;
use ink_core::{
    CameraPortal, CameraPreviewKind, ControllerId, Engine, ImageUpdate, MapPortal, NativeRequestKind, primary_font_data,
    PointerOutcome, Rect, ResourceError, ResourceErrorKind, TextEdit, TextInputAction,
};
use ink_renderer_vulkan::{RenderOutcome, Renderer};
use crate::java::{Env, JByteArray, JByteBuffer, JClass, JIntArray, JObject, JString, jboolean, jfloat, jint, jlong};
#[cfg(feature = "audio")]
use crate::java::JShortArray;
use ndk::native_window::NativeWindow;

#[path = "assets.rs"]
mod assets;
#[cfg(feature = "network")]
#[path = "idna.rs"]
mod idna;
#[cfg(any(feature = "store", feature = "crypto"))]
#[path = "data.rs"]
mod data;
#[path = "javascript.rs"]
mod javascript;

#[cfg(feature = "background")]
#[path = "worker.rs"]
mod worker;

const ANDROID_LOG_INFO: c_int = 4;
const ANDROID_LOG_WARN: c_int = 5;
pub(crate) const ANDROID_LOG_ERROR: c_int = 6;
const POINTER_CHANGED: jint = 1;
const POINTER_ACTIVATED: jint = 1 << 1;
const POINTER_CAPTURED: jint = 1 << 2;
const POINTER_HAPTIC: jint = 1 << 3;
const SCROLL_CHANGED: jint = 1;
const SCROLL_PENDING: jint = 2;
const LOG_TAG: &[u8] = b"Ink\0";
static PANIC_HOOK: Once = Once::new();

fn pointer_result(outcome: PointerOutcome) -> jint {
    (if outcome.changed { POINTER_CHANGED } else { 0 })
        | (if outcome.haptic { POINTER_HAPTIC } else { 0 })
        | (if outcome.activated {
            POINTER_ACTIVATED
        } else {
            0
        })
        | (if outcome.captured {
            POINTER_CAPTURED
        } else {
            0
        })
}

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

#[cfg(feature = "image")]
#[path = "image.rs"]
mod image;

struct AndroidEngine {
    engine: Engine,
    script: Option<javascript::ScriptRuntime>,
    javascript_error: Option<String>,
    surface: Option<AttachedSurface>,
    /// A device kept while no window is attached, so returning to the app skips Vulkan setup.
    idle_renderer: Option<DetachedRenderer>,
    /// Compiled pipelines saved by an earlier launch.
    pipeline_cache: Option<std::path::PathBuf>,
    preparing_renderer: Option<RendererPreparation>,
    sent_camera_portal: Option<(Option<CameraPortal>, bool)>,
    sent_map_portal: Option<Option<MapPortal>>,
    sent_video_portal: Option<Option<MapPortal>>,
    #[cfg(feature = "audio")]
    audio: crate::audio::AudioRuntime,
    #[cfg(feature = "benchmark")]
    update_ns: u64,
}

struct AttachedSurface {
    renderer: Renderer,
    _window: NativeWindow,
}

// Vulkan buffers and their window move together. A worker or the engine mutex owns them exclusively.
unsafe impl Send for AttachedSurface {}

impl AttachedSurface {
    /// Release the window after its swapchain, keeping the device.
    fn detach(self) -> DetachedRenderer {
        let Self { mut renderer, _window } = self;
        renderer.detach();
        DetachedRenderer(renderer)
    }
}

/// A renderer without a window, owned exclusively by a worker or under the engine mutex.
struct DetachedRenderer(Renderer);
unsafe impl Send for DetachedRenderer {}

/// The worker exclusively owns Vulkan objects until it ends and is joined.
/// Dropping the handle cancels delivery without joining a driver call on the UI thread.
struct RendererPreparation {
    // Absent when the thread could not start. A channel here would add 4 KB of code to every app.
    worker: Option<std::thread::JoinHandle<ink_error::Result<PreparedRenderer>>>,
    window_bound: bool,
}

enum PreparedRenderer {
    Detached(DetachedRenderer),
    Attached(AttachedSurface),
}

impl RendererPreparation {
    fn start(cache: Option<std::path::PathBuf>, window: Option<(NativeWindow, u32, u32)>) -> Self {
        let window_bound = window.is_some();
        let worker = std::thread::Builder::new().name("Ink Vulkan".into()).spawn(move || {
            let _span = ink_renderer_vulkan::StartupSpan::new("renderer_prepare");
            // An unjoined worker drops its resources as it ends, after any driver operation.
            (|| -> ink_error::Result<PreparedRenderer> {
                let saved = cache.as_ref().and_then(|path| std::fs::read(path).ok()).unwrap_or_default();
                let prepared = if let Some((window, width, height)) = window {
                    let renderer = unsafe { Renderer::with_pipeline_cache(window.ptr().as_ptr().cast(), width, height, &saved)? };
                    PreparedRenderer::Attached(AttachedSurface { renderer, _window: window })
                } else {
                    PreparedRenderer::Detached(DetachedRenderer(Renderer::prepare_android(&saved)?))
                };
                let renderer = match &prepared {
                    PreparedRenderer::Detached(DetachedRenderer(renderer)) => renderer,
                    PreparedRenderer::Attached(surface) => &surface.renderer,
                };
                if let Some(path) = cache {
                    save_pipeline_cache(path, saved, renderer.pipeline_cache_data().unwrap_or_default());
                }
                Ok(prepared)
            })()
        });
        let worker = worker.map_err(|error| android_log(ANDROID_LOG_ERROR, &format!("could not start Vulkan worker: {error}"))).ok();
        Self { worker, window_bound }
    }
}

/// Save new pipeline cache contents off the UI thread, replacing the file atomically.
fn save_pipeline_cache(path: std::path::PathBuf, saved: Vec<u8>, data: Vec<u8>) {
    static CACHE_WRITE: Mutex<()> = Mutex::new(());
    if data.is_empty() || data == saved {
        return;
    }
    std::thread::spawn(move || {
        let Ok(_write) = CACHE_WRITE.lock() else { return; };
        let temporary = path.with_extension("partial");
        if std::fs::write(&temporary, &data).and_then(|()| std::fs::rename(&temporary, &path)).is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
    });
}

/// Vulkan preparation started before the process's first engine, keyed by pipeline cache path.
struct Prewarm {
    closed: bool,
    preparation: Option<(Option<std::path::PathBuf>, RendererPreparation)>,
}

static PREWARMED_RENDERER: Mutex<Prewarm> = Mutex::new(Prewarm { closed: false, preparation: None });

fn pipeline_cache_path(directory: &str) -> Option<std::path::PathBuf> {
    (!directory.is_empty()).then(|| std::path::Path::new(directory).join("ink-vulkan-pipelines.bin"))
}

impl AndroidEngine {
    fn new(cache: Option<std::path::PathBuf>) -> Self {
        let prewarmed = PREWARMED_RENDERER.lock().ok().and_then(|mut prewarm| {
            prewarm.closed = true;
            prewarm.preparation.take()
        }).and_then(|(path, preparation)| (path == cache).then_some(preparation));
        let preparing_renderer = Some(prewarmed.unwrap_or_else(|| RendererPreparation::start(cache.clone(), None)));
        Self {
            engine: Engine::new(),
            script: None,
            javascript_error: None,
            surface: None,
            idle_renderer: None,
            preparing_renderer,
            pipeline_cache: cache,
            sent_camera_portal: None,
            sent_map_portal: None,
            sent_video_portal: None,
            #[cfg(feature = "audio")]
            audio: crate::audio::AudioRuntime::default(),
            #[cfg(feature = "benchmark")]
            update_ns: 0,
        }
    }

    fn detach(&mut self) {
        if self.preparing_renderer.as_ref().is_some_and(|pending| pending.window_bound) {
            self.preparing_renderer = None;
        }
        if let Some(surface) = self.surface.take() {
            self.idle_renderer = Some(surface.detach());
        }
    }

    fn attach(&mut self, env: &Env<'_>, surface: &JObject<'_>, width: u32, height: u32) -> bool {
        self.engine.set_viewport(width, height);
        if let Some(pending) = &self.preparing_renderer {
            if pending.worker.as_ref().is_some_and(|worker| !worker.is_finished()) {
                return false;
            }
            let prepared = self.preparing_renderer.take().and_then(|pending| pending.worker)
                .and_then(|worker| worker.join().ok())
                .unwrap_or_else(|| Err(ink_error::error!("Vulkan worker stopped")));
            match prepared {
                Ok(PreparedRenderer::Detached(renderer)) => self.idle_renderer = Some(renderer),
                Ok(PreparedRenderer::Attached(mut surface)) => {
                    surface.renderer.resize(width, height);
                    self.surface = Some(surface);
                }
                Err(error) => {
                    android_log(ANDROID_LOG_WARN, &format!("Vulkan preparation failed: {error:#}"));
                    return false;
                }
            }
        }
        if self.surface.is_none() {
            let Some(window) = (unsafe { NativeWindow::from_surface(env.as_raw().cast(), surface.as_raw().cast()) }) else {
                android_log(ANDROID_LOG_ERROR, "ANativeWindow_fromSurface returned null");
                return false;
            };
            if let Some(DetachedRenderer(mut renderer)) = self.idle_renderer.take() {
                match unsafe { renderer.attach(window.ptr().as_ptr().cast(), width, height) } {
                    Ok(()) => self.surface = Some(AttachedSurface { renderer, _window: window }),
                    Err(error) => {
                        android_log(ANDROID_LOG_WARN, &format!("recreating Vulkan device: {error:#}"));
                        self.preparing_renderer = Some(RendererPreparation::start(self.pipeline_cache.clone(), Some((window, width, height))));
                        return false;
                    }
                }
            } else {
                self.preparing_renderer = Some(RendererPreparation::start(self.pipeline_cache.clone(), Some((window, width, height))));
                return false;
            }
        }
        android_log(ANDROID_LOG_INFO, &format!("attached Vulkan surface {width}x{height}"));
        true
    }

    fn resize(&mut self, width: u32, height: u32) {
        if !self.engine.set_viewport(width, height) {
            return;
        }
        if let Some(surface) = &mut self.surface {
            surface.renderer.resize(width, height);
        }
        self.notify_layout_inputs();
    }

    fn notify_layout_inputs(&mut self) {
        if let Some(script) = &mut self.script
            && let Err(error) = script.notify_inputs(&mut self.engine)
        {
            android_log(
                ANDROID_LOG_ERROR,
                &format!("JavaScript layout update failed: {error:#}"),
            );
            self.script = None;
        }
    }

    fn pointer(&mut self, action: i32, id: i32, x: f32, y: f32) -> jint {
        let _affinity = ink_runtime::cpu_affinity::prefer_performance();
        #[cfg(feature = "bridge-timing")]
        if action == 1 {
            android_log(
                ANDROID_LOG_INFO,
                &format!("InputUp ns={}", benchmark_time_ns()),
            );
        }
        #[cfg(feature = "benchmark")]
        let update_trace = (action == 1).then(|| PerfTraceSection::new(b"Ink pointer update\0"));
        #[cfg(feature = "benchmark")]
        let started = Instant::now();
        let outcome = match action {
            0 => self.engine.pointer_down(id, x, y),
            1 => self.engine.pointer_up(id, x, y),
            2 => self.engine.pointer_move(id, x, y),
            4 => self.engine.pointer_long_press(id, x, y), // POINTER_LONG_PRESS in MainActivity.
            3 => self.engine.pointer_cancel(),
            _ => PointerOutcome::default(),
        };
        if outcome.changed
            && let Some(script) = &mut self.script
            && let Err(error) = script.notify_inputs(&mut self.engine)
        {
            android_log(
                ANDROID_LOG_ERROR,
                &format!("JavaScript input failed: {error:#}"),
            );
            self.script = None;
        }
        #[cfg(feature = "benchmark")]
        if action == 1 && outcome.changed {
            self.update_ns = elapsed_ns(started);
        }
        #[cfg(feature = "benchmark")]
        drop(update_trace);
        pointer_result(outcome)
    }

    fn image_pinch_begin(&mut self, x: f32, y: f32) -> jint {
        if self.engine.image_pinch_begin(x, y) {
            POINTER_CAPTURED
        } else {
            0
        }
    }

    fn image_zoom_target(&self, x: f32, y: f32) -> Option<u64> {
        self.engine.image_zoom_target(x, y)
    }

    fn image_pinch_update(&mut self, scale: f32, x: f32, y: f32) -> jint {
        POINTER_CAPTURED
            | if self.engine.image_pinch_update(scale, x, y) {
                POINTER_CHANGED
            } else {
                0
            }
    }

    fn image_double_tap(&mut self, x: f32, y: f32) -> jint {
        pointer_result(self.engine.image_double_tap(x, y))
    }

    fn scroll_by(&mut self, delta: f32) -> jint {
        let _affinity = ink_runtime::cpu_affinity::prefer_performance();
        let changed = self.engine.scroll_by(delta);
        if changed
            && let Some(script) = &mut self.script
            && let Err(error) = script.notify_inputs(&mut self.engine)
        {
            android_log(
                ANDROID_LOG_ERROR,
                &format!("JavaScript scroll failed: {error:#}"),
            );
            self.script = None;
        }
        if changed { SCROLL_CHANGED }
        else if delta > 0.0 && self.script.as_ref().is_some_and(|script| script.scroll_pending(&self.engine)) { SCROLL_PENDING }
        else { 0 }
    }

    fn back(&mut self) -> bool {
        self.engine.back()
    }

    fn edit_text(&mut self, edit: TextEdit) -> bool {
        if let Some(script) = &mut self.script {
            return match script.edit_text(&mut self.engine, edit) {
                Ok(changed) => changed,
                Err(error) => {
                    android_log(
                        ANDROID_LOG_ERROR,
                        &format!("JavaScript input failed: {error:#}"),
                    );
                    self.script = None;
                    true
                }
            };
        }
        false
    }

    #[cfg(feature = "audio")]
    fn publish_audio(&mut self) -> bool {
        let mut changed = false;
        for (controller, value, notify) in self.audio.take_updates() {
                let id = (controller.index() as i64).unsigned_abs();
                let value = javascript::state_json(value);
                changed |= self.engine.update_capture_state(id, &value);
                if notify && let Some(script) = &self.script
                    && let Err(error) =
                        script.notify_controller(id, value)
                {
                    android_log(
                        ANDROID_LOG_ERROR,
                        &format!("Audio state delivery failed: {error:#}"),
                    );
                }
        }
        changed
    }

    #[cfg(feature = "image")]
    fn complete_native_image(
        &mut self,
        request_id: u64,
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    ) -> bool {
        self.engine
            .complete_native_image(request_id, width, height, pixels, None)
            .changed()
    }

    fn fail_native(&mut self, request_id: u64, error: ResourceError) -> bool {
        self.engine.fail_native(request_id, error)
    }

    fn render(&mut self) -> RenderOutcome {
        let _affinity = ink_runtime::cpu_affinity::prefer_performance();
        // Keep the last complete frame until the new content is ready.
        if !self.engine.list_viewports_ready() || !self.engine.camera_review_ready() || !self.engine.screen_images_ready() {
            return RenderOutcome::Skipped;
        }
        let Some(surface) = &mut self.surface else {
            return RenderOutcome::Skipped;
        };
        let mut surface_lost = false;
        let mut presented = false;
        let mut deferred = false;
        match surface.renderer.render(self.engine.scene()) {
            Ok(RenderOutcome::Presented) => {
                presented = true;
                #[cfg(feature = "bridge-timing")]
                android_log(ANDROID_LOG_INFO, &format!("InkImageFrame {}", serde_json::json!({
                    "version": 1, "scene": self.engine.scene().revision,
                    "image_revision": self.engine.scene().image_revision,
                    "scroll_y": self.engine.scroll_offset(), "ns": benchmark_time_ns(),
                })));
                #[cfg(all(feature = "bridge-timing", not(feature = "presentation-timing")))]
                android_log(
                    ANDROID_LOG_INFO,
                    &format!("Submitted scene={} ns={}", self.engine.scene().revision, benchmark_time_ns()),
                );
                #[cfg(feature = "presentation-timing")]
                {
                    android_log(
                        ANDROID_LOG_INFO,
                        &format!(
                            "Presented id={} scene={} scroll_y={} ns={}",
                            surface.renderer.present_id(),
                            self.engine.scene().revision,
                            self.engine.scroll_offset(),
                            benchmark_time_ns()
                        ),
                    );
                    match surface.renderer.presentation_times() {
                        Ok(Some(times)) => {
                            for (id, actual_ns) in times {
                                android_log(
                                    ANDROID_LOG_INFO,
                                    &format!("Presentation id={id} actual_ns={actual_ns}"),
                                );
                            }
                        }
                        Ok(None) => {
                            android_log(ANDROID_LOG_INFO, "Presentation timing unavailable")
                        }
                        Err(error) => {
                            android_log(ANDROID_LOG_WARN, &format!("Presentation timing: {error}"))
                        }
                    }
                }
            }
            Ok(RenderOutcome::Skipped) => {
                android_log(ANDROID_LOG_WARN, "surface skipped dirty frame");
            }
            Ok(RenderOutcome::Deferred) => deferred = true,
            Ok(RenderOutcome::SurfaceLost) => {
                android_log(ANDROID_LOG_ERROR, "Vulkan surface was lost");
                surface_lost = true;
            }
            Ok(RenderOutcome::NeedsSystemGlyph(request)) => return RenderOutcome::NeedsSystemGlyph(request),
            Err(error) => {
                android_log(
                    ANDROID_LOG_ERROR,
                    &format!("failed to render dirty frame: {error:#}"),
                );
            }
        }
        #[cfg(feature = "memory-diagnostics")]
        {
            let memory = surface.renderer.memory_metrics();
            android_log(
                ANDROID_LOG_INFO,
                &format!(
                    "InkMemory {}",
                    serde_json::json!({
                        "version": 1,
                        "revision": option_env!("INK_BENCHMARK_REVISION").unwrap_or("unknown"),
                        "native": self.script.as_ref().and_then(|script| {
                            serde_json::from_str::<serde_json::Value>(&ink_protocol::json::write(&script.memory_diagnostics())).ok()
                        }),
                        "renderer": {
                            "instance_buffer_capacity_bytes": memory.instance_buffer_capacity_bytes,
                            "instance_snapshot_capacity_bytes": memory.instance_snapshot_capacity_bytes,
                            "font_texture_bytes": memory.font_texture_bytes,
                            "image_texture_bytes": memory.image_texture_bytes,
                            "system_glyph_texture_bytes": memory.system_glyph_texture_bytes,
                            "font_cache_characters": memory.font_cache_characters,
                            "font_cache_fallback_characters": memory.font_cache_fallback_characters,
                            "font_cache_missing_characters": memory.font_cache_missing_characters,
                        },
                    })
                ),
            );
        }
        #[cfg(feature = "benchmark")]
        {
            let core = self.engine.take_perf_metrics();
            let renderer = surface.renderer.take_perf_metrics();
            android_log(
                ANDROID_LOG_INFO,
                &format!(
                    "Perf revision={} update_ns={} measure_ns={} relayout_ns={} nodes_measured={} full_rebuilds={} incremental_rebuilds={} prepare_ns={} upload_ns={} acquire_ns={} encode_ns={} submit_present_ns={} frame_ns={} instances={} uploaded_bytes={} draw_calls={} cache_misses={}",
                    option_env!("INK_BENCHMARK_REVISION").unwrap_or("unknown"),
                    self.update_ns,
                    core.measure_ns,
                    core.relayout_ns,
                    core.nodes_measured,
                    core.full_rebuilds,
                    core.incremental_rebuilds,
                    renderer.prepare_ns,
                    renderer.upload_ns,
                    renderer.acquire_ns,
                    renderer.encode_ns,
                    renderer.submit_present_ns,
                    renderer.frame_ns,
                    renderer.instances,
                    renderer.uploaded_bytes,
                    renderer.draw_calls,
                    renderer.cache_misses,
                ),
            );
            if let Some(ns) = renderer.gpu_ns {
                android_log(ANDROID_LOG_INFO, &format!("GPU command_span_ns={ns}"));
            }
            self.update_ns = 0;
        }
        if surface_lost {
            self.detach();
        }
        if surface_lost { RenderOutcome::SurfaceLost }
        else if deferred { RenderOutcome::Deferred }
        else if presented { RenderOutcome::Presented }
        else { RenderOutcome::Skipped }
    }

    fn install_system_glyph(&mut self, request_id: u64, pixels: &[u8]) -> bool {
        let Some(surface) = &mut self.surface else {
            return false;
        };
        if let Err(error) = surface
            .renderer
            .install_system_glyph(request_id, (!pixels.is_empty()).then_some(pixels))
        {
            android_log(
                ANDROID_LOG_ERROR,
                &format!("failed to install system glyph: {error:#}"),
            );
            return false;
        }
        true
    }
}

fn integers<const N: usize>(fields: [(&str, i64); N]) -> String {
    ink_protocol::json::write(&ink_protocol::Value::object(fields.map(|(name, value)| (name, value.into()))))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCreate(
    env: Env<'_>,
    _class: JClass<'_>,
    cache_directory: JString<'_>,
    media_previews: jboolean,
) -> jlong {
    let cache = env.string(cache_directory);
    if cfg!(feature = "image") && media_previews && !cache.is_empty() {
        ink_core::media_previews::open(&std::path::Path::new(&cache).join("ink-media-previews"));
    }
    let cache = pipeline_cache_path(&cache);
    PANIC_HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|panic| {
            android_log(ANDROID_LOG_ERROR, &format!("native panic: {panic}"));
        }));
    });
    android_log(ANDROID_LOG_INFO, "created Ink engine");
    let Ok(mut engines) = engines().lock() else { return 0; };
    if engines.next_id == jlong::MAX { return 0; }
    engines.next_id += 1;
    let id = engines.next_id;
    engines.active.insert(id, Arc::new(Mutex::new(AndroidEngine::new(cache))));
    id
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativePrewarm(
    env: Env<'_>,
    _class: JClass<'_>,
    cache_directory: JString<'_>,
) {
    let cache = env.string(cache_directory);
    let cache = pipeline_cache_path(&cache);
    if let Ok(mut prewarm) = PREWARMED_RENDERER.lock()
        && !prewarm.closed
        && prewarm.preparation.is_none()
    {
        prewarm.preparation = Some((cache.clone(), RendererPreparation::start(cache, None)));
    }
    // The first graphics buffer a process allocates looks up the allocator and mapper services.
    // Doing that here keeps it out of the window's first swapchain.
    let desc = ndk_sys::AHardwareBuffer_Desc {
        width: 1,
        height: 1,
        layers: 1,
        format: ndk_sys::AHardwareBuffer_Format::AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM.0,
        usage: (ndk_sys::AHardwareBuffer_UsageFlags::AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT.0
            | ndk_sys::AHardwareBuffer_UsageFlags::AHARDWAREBUFFER_USAGE_COMPOSER_OVERLAY.0) as u64,
        stride: 0,
        rfu0: 0,
        rfu1: 0,
    };
    let mut buffer = std::ptr::null_mut();
    if unsafe { ndk_sys::AHardwareBuffer_allocate(&desc, &mut buffer) } == 0 && !buffer.is_null() {
        unsafe { ndk_sys::AHardwareBuffer_release(buffer) };
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeDiscardPrewarm(_env: Env<'_>, _class: JClass<'_>) {
    if let Ok(mut prewarm) = PREWARMED_RENDERER.lock() {
        prewarm.closed = true;
        prewarm.preparation = None;
    }
}

/// Ink's regular primary face: the system sans-serif when Ink draws it, otherwise Roboto.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativePrimaryFont<'local>(
    env: Env<'local>,
    _class: JClass<'local>,
) -> JByteBuffer<'local> {
    let (data, _) = primary_font_data();
    env.direct_buffer(data)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativePrimaryFontIndex(
    _env: Env<'_>,
    _class: JClass<'_>,
) -> jint {
    primary_font_data().1 as jint
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCameraReviewReady(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jboolean {
    if !cfg!(feature = "camera") { return true as jboolean; }
    engine(handle)
        .map(locked)
        .is_none_or(|engine| engine.engine.camera_review_ready()) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCameraPortal<'local>(
    env: Env<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> JString<'local> {
    if !cfg!(feature = "camera") {
        return env.new_string("");
    }
    let Some(mut engine) = engine(handle).map(locked) else {
        return JString::default();
    };
    let scene = engine.engine.scene();
    let light = scene.light;
    let state = (scene.camera_portal, light);
    if engine.sent_camera_portal == Some(state) {
        return JString::default();
    }
    engine.sent_camera_portal = Some(state);
    let value = state.0.map_or_else(String::new, |portal| {
        let kind = match portal.kind {
            CameraPreviewKind::Photo => "photo",
            CameraPreviewKind::Scanner => "scanner",
        };
        let left = portal.rect.x.round() as i32;
        let top = portal.rect.y.round() as i32;
        let right = (portal.rect.x + portal.rect.width).round() as i32;
        let bottom = (portal.rect.y + portal.rect.height).round() as i32;
        format!(
            "{{\"controller\":{},\"kind\":\"{}\",\"x\":{},\"y\":{},\"width\":{},\"height\":{},\"light\":{}}}",
            portal.controller.index() as i64,
            kind,
            left,
            top,
            (right - left).max(1),
            (bottom - top).max(1),
            light,
        )
    });
    env.new_string(value)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeMapPortal<'local>(
    env: Env<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> JString<'local> {
    if !cfg!(feature = "maps") {
        return env.new_string("");
    }
    let Some(mut engine) = engine(handle).map(locked) else {
        return JString::default();
    };
    let state = engine.engine.scene().map_portal;
    if engine.sent_map_portal == Some(state) {
        return JString::default();
    }
    engine.sent_map_portal = Some(state);
    let value = state.map_or_else(String::new, |portal| {
        integers([
            ("controller", portal.controller.index() as i64),
            ("x", portal.rect.x.round() as i64),
            ("y", portal.rect.y.round() as i64),
            ("width", portal.rect.width.round().max(1.0) as i64),
            ("height", portal.rect.height.round().max(1.0) as i64),
        ])
    });
    env.new_string(value)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeVideoPortal<'local>(
    env: Env<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> JString<'local> {
    if !cfg!(feature = "video") {
        return env.new_string("");
    }
    let Some(mut engine) = engine(handle).map(locked) else {
        return JString::default();
    };
    let state = engine.engine.scene().video_portal;
    if engine.sent_video_portal == Some(state) {
        return JString::default();
    }
    engine.sent_video_portal = Some(state);
    let value = state.map_or_else(String::new, |portal| {
        integers([
            ("controller", portal.controller.index() as i64),
            ("x", portal.rect.x.round() as i64),
            ("y", portal.rect.y.round() as i64),
            ("width", portal.rect.width.round().max(1.0) as i64),
            ("height", portal.rect.height.round().max(1.0) as i64),
            ("clipX", portal.clip.x.round() as i64),
            ("clipY", portal.clip.y.round() as i64),
            ("clipWidth", portal.clip.width.round().max(0.0) as i64),
            ("clipHeight", portal.clip.height.round().max(0.0) as i64),
        ])
    });
    env.new_string(value)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAttachSurface(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    surface: JObject<'_>,
    width: jint,
    height: jint,
) -> jint {
    let Some(engine) = engine(handle) else {
        return 0;
    };
    let mut engine = locked(engine);
    if engine.attach(&env, &surface, dimension(width), dimension(height)) { 1 }
    else if engine.preparing_renderer.is_some() { 2 }
    else { 0 }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeSetKeyboardInset(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    height: jint,
) -> jboolean {
    let Some(engine) = engine(handle) else {
        return false;
    };
    let mut engine = locked(engine);
    let changed = engine.engine.set_keyboard_inset(height.max(0) as u32);
    if changed {
        engine.notify_layout_inputs();
    }
    changed
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeSetDisplayCutouts(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    bounds: JIntArray<'_>,
) -> jboolean {
    let cutouts = env.ints(bounds).unwrap_or_default().chunks_exact(4).map(|bounds| Rect {
        x: bounds[0] as f32,
        y: bounds[1] as f32,
        width: (bounds[2] - bounds[0]).max(0) as f32,
        height: (bounds[3] - bounds[1]).max(0) as f32,
    }).collect();
    let Some(engine) = engine(handle) else {
        return false;
    };
    let mut engine = locked(engine);
    let changed = engine.engine.set_display_cutouts(cutouts);
    if changed {
        engine.notify_layout_inputs();
    }
    changed
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeResize(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    width: jint,
    height: jint,
) {
    let Some(engine) = engine(handle) else {
        return;
    };
    let mut engine = locked(engine);
    engine.resize(dimension(width), dimension(height));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeSetViewportScale(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    scale: jfloat,
) {
    if let Some(engine) = engine(handle) {
        let mut engine = locked(engine);
        if engine.engine.set_viewport_scale(scale) {
            engine.notify_layout_inputs();
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeImageWaitRemaining(
    _env: Env<'_>, _class: JClass<'_>, handle: jlong,
) -> jlong {
    engine(handle).map(locked)
        .map_or(0, |engine| engine.engine.image_wait_remaining_ms() as jlong)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeHasSceneAnimations(
    _env: Env<'_>, _class: JClass<'_>, handle: jlong,
) -> jboolean {
    engine(handle).map(locked)
        .is_some_and(|engine| engine.engine.has_scene_animations()) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeNextSceneFrame(
    _env: Env<'_>, _class: JClass<'_>, handle: jlong,
) -> jlong {
    engine(handle).map(locked)
        .and_then(|engine| engine.engine.next_scene_frame())
        .map_or(-1, |delay| delay.as_millis().min(jlong::MAX as u128) as jlong)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAnimateScene(
    _env: Env<'_>, _class: JClass<'_>, handle: jlong,
) -> jboolean {
    engine(handle).map(locked)
        .is_some_and(|mut engine| engine.engine.animate_scene()) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeFrameReady(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jboolean {
    engine(handle)
        .map(locked)
        .is_some_and(|engine| {
            engine
                .surface
                .as_ref()
                .is_none_or(|surface| surface.renderer.frame_ready())
        }) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCanPresentPointerMove(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    id: jint,
    y: jfloat,
) -> jboolean {
    engine(handle)
        .map(locked)
        .is_some_and(|engine| engine.engine.can_present_pointer_move(id, y)) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativePointer(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    action: jint,
    id: jint,
    x: jfloat,
    y: jfloat,
) -> jint {
    engine(handle)
        .map(locked)
        .map_or(0, |mut engine| engine.pointer(action, id, x, y))
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeImagePinchBegin(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    x: jfloat,
    y: jfloat,
) -> jint {
    engine(handle)
        .map(locked)
        .map_or(0, |mut engine| engine.image_pinch_begin(x, y))
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeImagePinchUpdate(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    scale: jfloat,
    x: jfloat,
    y: jfloat,
) -> jint {
    engine(handle)
        .map(locked)
        .map_or(0, |mut engine| engine.image_pinch_update(scale, x, y))
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeImagePinchEnd(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
) {
    if let Some(engine) = engine(handle)
        && let mut engine = locked(engine)
    {
        engine.engine.image_pinch_end();
    }
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeImageZoomTarget(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    x: jfloat,
    y: jfloat,
) -> jlong {
    engine(handle)
        .map(locked)
        .and_then(|engine| engine.image_zoom_target(x, y))
        .map_or(0, |target| target as jlong)
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeImageDoubleTap(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    x: jfloat,
    y: jfloat,
) -> jint {
    engine(handle)
        .map(locked)
        .map_or(0, |mut engine| engine.image_double_tap(x, y))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeScrollBy(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    delta: jfloat,
) -> jint {
    engine(handle)
        .map(locked)
        .map_or(0, |mut engine| engine.scroll_by(delta))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeRender<'local>(
    env: Env<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> JString<'local> {
    let outcome = if let Some(engine) = engine(handle)
        && let mut engine = locked(engine)
    {
        engine.render()
    } else {
        RenderOutcome::Skipped
    };
    let value = match outcome {
        RenderOutcome::Presented => "presented".to_owned(),
        RenderOutcome::Deferred => "retry".to_owned(),
        RenderOutcome::SurfaceLost => "surface-lost".to_owned(),
        RenderOutcome::NeedsSystemGlyph(request) => format!(
            "{}\n{}\n{}",
            request.id, request.pixel_size, request.grapheme,
        ),
        _ => String::new(),
    };
    env.new_string(value)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeInstallSystemGlyph(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
    pixels: JIntArray<'_>,
) -> jboolean {
    // Bitmap.getPixels returns straight-alpha ARGB; Vulkan samples RGBA.
    let pixels: Vec<u8> = env.ints(pixels).unwrap_or_default()
        .into_iter()
        .flat_map(|pixel| (pixel as u32).rotate_left(8).to_be_bytes())
        .collect();
    if let Some(engine) = engine(handle)
        && let mut engine = locked(engine)
    {
        return engine.install_system_glyph(request_id as u64, &pixels) as jboolean;
    }
    false
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeBack(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jboolean {
    engine(handle)
        .map(locked)
        .is_some_and(|mut engine| engine.back()) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeTextInputState(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jint {
    if !cfg!(feature = "text-input") { return 0; }
    engine(handle)
        .map(locked)
        .map(|engine| {
            let action = match engine.engine.text_input_action() {
                TextInputAction::Return => 0,
                TextInputAction::Search => 1,
                TextInputAction::Done => 2,
            };
            // Match syncTextInput: active, numeric, then the keyboard action.
            engine.engine.text_input_active() as jint
                | ((engine.engine.text_input_numeric() as jint) << 1)
                | (action << 2)
        })
        .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeTextInputContext<'local>(
    env: Env<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> JString<'local> {
    if !cfg!(feature = "text-input") {
        return env.new_string("");
    }
    let value = engine(handle)
        .map(locked)
        .map(|engine| engine.engine.text_input_context())
        .unwrap_or_default();
    env.new_string(value)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeTextInput(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    action: jint,
    value: JString<'_>,
) -> jboolean {
    if !cfg!(feature = "text-input") { return false as jboolean; }
    let edit = match action {
        2 => Some(TextEdit::Submit),
        3 => Some(TextEdit::Dismiss),
        4 if !value.is_null() => Some(TextEdit::Update(
            env.string(value),
        )),
        _ => None,
    };
    let Some(edit) = edit else {
        return false as jboolean;
    };
    engine(handle)
        .map(locked)
        .is_some_and(|mut engine| engine.edit_text(edit)) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeNextRequest<'local>(
    env: Env<'local>, _class: JClass<'local>, handle: jlong,
) -> JString<'local> {
    let value = engine(handle).map(locked).and_then(|mut engine| {
        let started = std::time::Instant::now();
        for _ in 0..32 {
            let request = engine.engine.take_native_request()?;
            if request.module() == "ink" && request.operation() == "event" {
                #[cfg(feature = "bridge-timing")]
                android_log(ANDROID_LOG_INFO, &format!("ReactDispatch ns={}", benchmark_time_ns()));
                if let Some(script) = &engine.script && let Err(error) = script.send(request.event().cloned().unwrap_or_default()) {
                    android_log(ANDROID_LOG_ERROR, &error.to_string());
                }
                engine.engine.complete_native_action(request.id());
                if started.elapsed() < std::time::Duration::from_millis(4) { continue; }
                break;
            }
            return Some(ink_protocol::json::write(&ink_protocol::Value::object([
                ("id", request.id().into()),
                ("kind", match request.kind() {
                    NativeRequestKind::Action => 1, NativeRequestKind::Cancel => 2, NativeRequestKind::Image => 3,
                }.into()),
                ("controller", request.controller().map_or(-1, |id| id.index() as i64).into()),
                ("module", request.module().into()),
                ("operation", request.operation().into()),
                ("payload", request.payload().into()),
                ("timeout", request.timeout_ms().into()),
            ])));
        }
        Some("{\"yield\":true}".to_owned())
    });
    match value {
        Some(value) => env.new_string(value),
        None => JString::default(),
    }
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCompletePixels(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
    width: jint,
    height: jint,
    rgba: JByteArray<'_>,
) -> jboolean {
    if width <= 0 || height <= 0 {
        return false as jboolean;
    }
    let pixels = env.bytes(rgba);
    engine(handle)
        .map(locked)
        .is_some_and(|mut engine| {
            engine.complete_native_image(request_id as u64, width as u32, height as u32, pixels)
        }) as jboolean
}

#[cfg(feature = "image")]
// Returns 0 when unchanged, 1 when the screen changed and 2 when only offscreen images changed.
fn complete_encoded_image(handle: jlong, request_id: jlong, source: image::Source<'_>) -> jint {
    #[cfg(feature = "bridge-timing")]
    let started_ns = benchmark_time_ns();
    #[cfg(feature = "bridge-timing")]
    let source_observation = match &source {
        image::Source::File(path) => serde_json::json!({ "kind": "file", "path": path }),
        image::Source::Asset(_, path) => serde_json::json!({ "kind": "asset", "path": path }),
        image::Source::Bytes(bytes) => serde_json::json!({ "kind": "encoded", "encoded_bytes": bytes.len() }),
    };
    let Some(engine) = engine(handle) else {
        return 0;
    };
    let Some(((width, height, fit, looping), media)) = ({
        let engine = locked(engine.clone());
        engine.engine.image_request_target(request_id as u64)
            .map(|target| (target, engine.engine.media_request_url(request_id as u64).and_then(ink_core::media_previews::media_key)))
    }) else {
        return 0;
    };
    let decoded = image::decode(source, width, height, fit, looping);
    if let (Some(key), Ok((width, height, pixels, _))) = (media, &decoded)
        && let Some(previews) = ink_core::media_previews::previews()
        && !previews.contains(key)
        && let Some(preview) = ink_core::media_previews::square_preview(pixels, *width, *height)
    {
        previews.insert(key, preview);
    }
    let mut engine = locked(engine);
    let update = match decoded {
        Ok((width, height, pixels, animation)) => {
            #[cfg(feature = "bridge-timing")]
            let (decoded_ns, decoded_bytes) = (benchmark_time_ns(), pixels.len());
            let update = engine.engine.complete_native_image(request_id as u64, width, height, pixels, animation);
            #[cfg(feature = "bridge-timing")]
            android_log(ANDROID_LOG_INFO, &format!("InkImageCompletion {}", serde_json::json!({
                "version": 1, "request_id": request_id, "source": source_observation,
                "width": width, "height": height, "decoded_bytes": decoded_bytes,
                "started_ns": started_ns, "decoded_ns": decoded_ns, "accepted_ns": benchmark_time_ns(),
                "accepted": !matches!(update, ImageUpdate::Unchanged),
                "update": match update { ImageUpdate::Visible => "visible", ImageUpdate::Offscreen => "offscreen", ImageUpdate::Unchanged => "unchanged" },
                "scene": engine.engine.scene().revision, "image_revision": engine.engine.scene().image_revision,
            })));
            update
        }
        Err(message) => if engine.fail_native(
            request_id as u64,
            ResourceError::new(ResourceErrorKind::Protocol, message, false),
        ) { ImageUpdate::Visible } else { ImageUpdate::Unchanged },
    };
    match update {
        ImageUpdate::Unchanged => 0,
        ImageUpdate::Visible => 1,
        ImageUpdate::Offscreen => 2,
    }
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCompleteFile(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
    path: JString<'_>,
) -> jint {
    let path = env.string(path);
    complete_encoded_image(handle, request_id, image::Source::File(&path))
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCompleteAsset(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
    assets: JObject<'_>,
    path: JString<'_>,
) -> jint {
    let manager = unsafe { image::AAssetManager_fromJava(env.as_raw().cast(), assets.as_raw().cast()) };
    let path = env.string(path);
    complete_encoded_image(handle, request_id, image::Source::Asset(manager, &path))
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCompleteEncoded(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
    bytes: JByteArray<'_>,
    size: jint,
) -> jint {
    let mut bytes = env.bytes(bytes);
    bytes.truncate(size.max(0) as usize);
    complete_encoded_image(handle, request_id, image::Source::Bytes(bytes))
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeMediaPreviewNeeded(
    env: Env<'_>,
    _class: JClass<'_>,
    url: JString<'_>,
) -> jboolean {
    let url = env.string(url);
    let (Some(key), Some(previews)) = (ink_core::media_previews::media_key(&url), ink_core::media_previews::previews()) else {
        return false as jboolean;
    };
    !previews.contains(key) as jboolean
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeMediaPreviewStore(
    env: Env<'_>,
    _class: JClass<'_>,
    url: JString<'_>,
    bytes: JByteArray<'_>,
) -> jboolean {
    let (url, bytes) = (env.string(url), env.bytes(bytes));
    let (Some(key), Some(previews)) = (ink_core::media_previews::media_key(&url), ink_core::media_previews::previews()) else {
        return false as jboolean;
    };
    let side = ink_core::media_previews::PREVIEW_SIZE;
    let Ok((width, height, pixels, _)) = image::decode(image::Source::Bytes(bytes), side, side, ink_core::ImageFit::Cover, false) else {
        return false as jboolean;
    };
    let Some(preview) = ink_core::media_previews::square_preview(&pixels, width, height) else { return false as jboolean; };
    previews.insert(key, preview);
    true as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeFailRequest(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
    kind: jint,
    message: JString<'_>,
    retryable: jboolean,
) -> jboolean {
    let message = env.string(message);
    let kind = match kind {
        0 => ResourceErrorKind::Unavailable,
        1 => ResourceErrorKind::PermissionDenied,
        2 => ResourceErrorKind::Timeout,
        3 => ResourceErrorKind::Protocol,
        5 => ResourceErrorKind::PermissionBlocked,
        6 => ResourceErrorKind::LocationDisabled,
        7 => ResourceErrorKind::NfcDisabled,
        8 => ResourceErrorKind::Busy,
        _ => ResourceErrorKind::Unexpected,
    };
    engine(handle)
        .map(locked)
        .is_some_and(|mut engine| {
            engine.fail_native(
                request_id as u64,
                ResourceError::new(kind, message, retryable),
            )
        }) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCompleteAction(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
) -> jboolean {
    engine(handle)
        .map(locked)
        .is_some_and(|mut engine| engine.engine.complete_native_action(request_id as u64))
        as jboolean
}

#[cfg(feature = "audio")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAudioActivate(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    controller: jlong,
    kind: JString<'_>,
    config: JString<'_>,
) -> jboolean {
    let kind = env.string(kind);
    let config = env.string(config);
    engine(handle)
        .map(locked)
        .is_some_and(|engine| {
            engine
                .audio
                .activate(ControllerId::new(controller as usize), &kind, &config)
        }) as jboolean
}

#[cfg(feature = "audio")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAudioDeactivate(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    controller: jlong,
) {
    if let Some(engine) = engine(handle).map(locked) {
        engine
            .audio
            .deactivate(ControllerId::new(controller as usize));
    }
}

#[cfg(feature = "audio")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAudioSetEnabled(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    controller: jlong,
    enabled: jboolean,
) -> jboolean {
    engine(handle)
        .map(locked)
        .is_some_and(|engine| {
            engine
                .audio
                .set_enabled(ControllerId::new(controller as usize), enabled)
        }) as jboolean
}

#[cfg(feature = "audio")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAudioObserve(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    controller: jlong,
    observed: jboolean,
) -> jboolean {
    engine(handle)
        .map(locked)
        .is_some_and(|engine| {
            engine.audio.observe(ControllerId::new(controller as usize), observed)
        }) as jboolean
}

#[cfg(feature = "audio")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAudioSamples(
    env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
    samples: JShortArray<'_>,
    sample_rate: jint,
) -> jboolean {
    let samples = env.shorts(samples).unwrap_or_default();
    if let Some(engine) = engine(handle) {
        locked(engine).audio.submit(samples, sample_rate as u32);
        true as jboolean
    } else { false as jboolean }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeDetachSurface(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
) {
    let Some(engine) = engine(handle) else {
        return;
    };
    let mut engine = locked(engine);
    engine.detach();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeDestroy(
    _env: Env<'_>,
    _class: JClass<'_>,
    handle: jlong,
) {
    let retired = engines().lock().ok().and_then(|mut engines| engines.active.remove(&handle));
    if let Some(retired) = retired {
        std::thread::spawn(move || drop(retired));
    }
}

#[derive(Default)]
struct Engines {
    next_id: jlong,
    active: ink_protocol::SmallMap<jlong, Arc<Mutex<AndroidEngine>>>,
}

fn engines() -> &'static Mutex<Engines> {
    static ENGINES: OnceLock<Mutex<Engines>> = OnceLock::new();
    ENGINES.get_or_init(Mutex::default)
}

fn engine(handle: jlong) -> Option<Arc<Mutex<AndroidEngine>>> {
    engines().lock().ok()?.active.get(&handle).cloned()
}

/// A locked engine which keeps itself alive, so that a call can hold one while it is destroyed.
/// The standard lock lets a thread take it again ahead of one that waits, which calls as short and
/// as far apart as Android's do not turn into starvation.
struct Locked {
    // Dropped before the engine it borrows from.
    guard: std::sync::MutexGuard<'static, AndroidEngine>,
    _engine: Arc<Mutex<AndroidEngine>>,
}

impl std::ops::Deref for Locked {
    type Target = AndroidEngine;
    fn deref(&self) -> &AndroidEngine { &self.guard }
}

impl std::ops::DerefMut for Locked {
    fn deref_mut(&mut self) -> &mut AndroidEngine { &mut self.guard }
}

fn locked(engine: Arc<Mutex<AndroidEngine>>) -> Locked {
    // The lock stays where it is for as long as the `Arc` beside the guard holds it.
    let lock: &'static Mutex<AndroidEngine> = unsafe { &*Arc::as_ptr(&engine) };
    // A panic aborts the process, so no lock is left poisoned.
    Locked { guard: lock.lock().unwrap_or_else(|error| error.into_inner()), _engine: engine }
}

fn dimension(value: jint) -> u32 {
    value.max(0) as u32
}

pub(crate) fn android_log(priority: c_int, message: &str) {
    let Ok(message) = CString::new(message.replace('\0', "�")) else {
        return;
    };
    unsafe {
        __android_log_write(priority, LOG_TAG.as_ptr().cast(), message.as_ptr());
    }
}

#[cfg(feature = "bridge-timing")]
fn benchmark_time_ns() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) },
        0
    );
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

#[cfg(feature = "benchmark")]
fn elapsed_ns(started: Instant) -> u64 {
    started.elapsed().as_nanos() as u64
}
