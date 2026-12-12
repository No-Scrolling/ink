use crate::AttachedSurface;
use std::ffi::{CString, c_char, c_int};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Once, OnceLock};
#[cfg(feature = "benchmark")]
use std::time::Instant;

#[cfg(feature = "benchmark")]
use ink_core::PerfTraceSection;
use ink_core::{
    CameraPortal, CameraPreviewKind, ControllerId, Engine, ImageUpdate, MapPortal, NativeRequestKind,
    PointerOutcome, Rect, ResourceError, ResourceErrorKind, TextInputAction,
};
#[cfg(feature = "javascript")]
use ink_core::TextEdit;
use ink_renderer_vulkan::{RenderOutcome, Renderer};
#[cfg(feature = "render-worker")]
use crate::render_worker::RenderWorker;
use jni::EnvUnowned;
use jni::objects::JByteArray;
#[cfg(feature = "audio")]
use jni::objects::JShortArray;
use jni::objects::{JClass, JIntArray, JObject, JString};
use jni::sys::{jboolean, jfloat, jint, jlong};
use ndk::native_window::NativeWindow;

#[cfg(any(feature = "javascript", feature = "store", feature = "crypto", not(feature = "compiled-screen")))]
#[path = "assets.rs"]
mod assets;
#[cfg(any(feature = "store", feature = "crypto"))]
#[path = "data.rs"]
mod data;
#[cfg_attr(feature = "javascript", path = "javascript.rs")]
#[cfg_attr(not(any(feature = "javascript", feature = "compiled-screen")), path = "screen.rs")]
#[cfg_attr(all(not(feature = "javascript"), feature = "compiled-screen"), path = "compiled.rs")]
pub mod application;

#[cfg(feature = "background")]
#[path = "worker.rs"]
mod worker;

const ANDROID_LOG_INFO: c_int = 4;
const ANDROID_LOG_WARN: c_int = 5;
const ANDROID_LOG_ERROR: c_int = 6;
const POINTER_CHANGED: jint = 1;
const POINTER_ACTIVATED: jint = 1 << 1;
const POINTER_CAPTURED: jint = 1 << 2;
const POINTER_HAPTIC: jint = 1 << 3;
const POINTER_SCROLLABLE: jint = 1 << 4;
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

// Only the installed app can consume this slot. An overlay or a development
// generation may start first and uses its own bundle.
#[cfg(any(feature = "javascript", not(feature = "compiled-screen")))]
struct AppPrewarm {
    claimed: bool,
    ready: Option<application::PreparedApp>,
}

#[cfg(any(feature = "javascript", not(feature = "compiled-screen")))]
static APP: parking_lot::Mutex<AppPrewarm> = parking_lot::Mutex::new(AppPrewarm { claimed: false, ready: None });

#[cfg(any(feature = "javascript", not(feature = "compiled-screen")))]
fn take_prewarmed_app() -> Option<application::PreparedApp> {
    let mut app = APP.lock();
    app.claimed = true;
    app.ready.take()
}

struct AndroidEngine {
    engine: Engine,
    script: Option<application::Session>,
    #[cfg(feature = "javascript")]
    javascript_error: Option<String>,
    surface: Option<AttachedSurface>,
    #[cfg(feature = "render-worker")]
    render_worker: Option<RenderWorker<AttachedSurface, anyhow::Result<RenderOutcome>>>,
    #[cfg(all(feature = "render-worker", feature = "benchmark"))]
    dispatched_metrics: Option<(ink_core::CorePerfMetrics, u64)>,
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

impl AttachedSurface {
    fn draw(&mut self, scene: &ink_core::Scene) -> anyhow::Result<RenderOutcome> {
        let _affinity = ink_runtime::cpu_affinity::prefer_performance();
        let result = self.renderer.render(scene);
        // Record submission on the drawing thread, before the next UI vsync.
        #[cfg(feature = "bridge-timing")]
        if matches!(result, Ok(RenderOutcome::Presented)) {
            let submitted = benchmark_time_ns();
            android_log(ANDROID_LOG_INFO, &format!("InkImageFrame {}", serde_json::json!({
                "version": 1, "scene": scene.revision,
                "image_revision": scene.image_revision,
                "scroll_y": scene.scroll_offset, "ns": submitted,
            })));
            #[cfg(not(feature = "presentation-timing"))]
            android_log(
                ANDROID_LOG_INFO,
                &format!("Submitted scene={} ns={}", scene.revision, benchmark_time_ns()),
            );
            #[cfg(feature = "presentation-timing")]
            {
                android_log(
                    ANDROID_LOG_INFO,
                    &format!(
                        "Presented id={} scene={} scroll_y={} ns={}",
                        self.renderer.present_id(),
                        scene.revision,
                        scene.scroll_offset,
                        submitted
                    ),
                );
                self.collect_presentation();
            }
        }
        result
    }

    #[cfg(feature = "presentation-timing")]
    fn collect_presentation(&mut self) {
        match self.renderer.presentation_times() {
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

/// The worker exclusively owns Vulkan objects until the channel transfers them.
/// Dropping the receiver cancels delivery without joining a driver call on the UI thread.
struct RendererPreparation {
    result: std::sync::mpsc::Receiver<anyhow::Result<PreparedRenderer>>,
    window_bound: bool,
}

enum PreparedRenderer {
    Detached(DetachedRenderer),
    Attached(AttachedSurface),
}

impl RendererPreparation {
    fn start(cache: Option<std::path::PathBuf>, window: Option<(NativeWindow, u32, u32)>) -> Self {
        let (sender, result) = std::sync::mpsc::channel();
        let window_bound = window.is_some();
        if let Err(error) = std::thread::Builder::new().name("Ink Vulkan".into()).spawn(move || {
            let _span = ink_renderer_vulkan::StartupSpan::new("renderer_prepare");
            let prepared = (|| -> anyhow::Result<PreparedRenderer> {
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
            })();
            // Failed delivery drops resources here, after any driver operation ends.
            let _ = sender.send(prepared);
        }) {
            android_log(ANDROID_LOG_ERROR, &format!("could not start Vulkan worker: {error}"));
        }
        Self { result, window_bound }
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
            #[cfg(feature = "javascript")]
            javascript_error: None,
            surface: None,
            #[cfg(feature = "render-worker")]
            render_worker: None,
            #[cfg(all(feature = "render-worker", feature = "benchmark"))]
            dispatched_metrics: None,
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
        // Android forbids using the window after surfaceDestroyed returns. The
        // worker only owns a snapshot, so it cannot wait for this engine lock.
        #[cfg(all(feature = "render-worker", feature = "benchmark"))]
        { self.dispatched_metrics = None; }
        #[cfg(feature = "render-worker")]
        if let Some(mut worker) = self.render_worker.take()
            && let Ok(Some((surface, _))) = worker.receive(true)
        {
            self.surface = Some(surface);
        }
        if self.preparing_renderer.as_ref().is_some_and(|pending| pending.window_bound) {
            self.preparing_renderer = None;
        }
        if let Some(surface) = self.surface.take() {
            self.idle_renderer = Some(surface.detach());
            self.engine.trim_idle_images();
        }
    }

    fn attach(&mut self, env: &EnvUnowned<'_>, surface: &JObject<'_>, width: u32, height: u32) -> bool {
        self.engine.set_viewport(width, height);
        if let Some(pending) = &self.preparing_renderer {
            let prepared = match pending.result.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("Vulkan worker stopped")),
                Ok(result) => result,
            };
            self.preparing_renderer = None;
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
            let Some(window) = (unsafe { NativeWindow::from_surface(env.as_raw().cast(), surface.as_raw()) }) else {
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
        let Some(script) = &mut self.script else { return; };
        #[cfg(feature = "javascript")]
        let result = script.notify_inputs(&mut self.engine);
        #[cfg(not(feature = "javascript"))]
        let result = script.viewport_events(&mut self.engine);
        if let Err(error) = result {
            android_log(ANDROID_LOG_ERROR, &format!("screen update failed: {error:#}"));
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
        #[cfg(feature = "presentation-timing")]
        let previous_y = self.engine.scene().scroll_offset;
        let outcome = match action {
            0 => self.engine.pointer_down(id, x, y),
            1 => self.engine.pointer_up(id, x, y),
            2 => self.engine.pointer_move(id, x, y),
            4 => self.engine.pointer_long_press(id, x, y), // POINTER_LONG_PRESS in MainActivity.
            3 => self.engine.pointer_cancel(),
            _ => PointerOutcome::default(),
        };
        #[cfg(feature = "presentation-timing")]
        if action == 2 && previous_y != self.engine.scene().scroll_offset {
            let scene = self.engine.scene();
            android_log(ANDROID_LOG_INFO, &format!(
                "ScrollApplied scene={} scroll_y={} ns={}", scene.revision, scene.scroll_offset, benchmark_time_ns(),
            ));
        }
        if outcome.changed { self.notify_layout_inputs(); }
        #[cfg(feature = "benchmark")]
        if action == 1 && outcome.changed {
            self.update_ns = elapsed_ns(started);
        }
        #[cfg(feature = "benchmark")]
        drop(update_trace);
        pointer_result(outcome) | if self.engine.can_sample_scroll(id) { POINTER_SCROLLABLE } else { 0 }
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
        if changed {
            self.notify_layout_inputs();
            return SCROLL_CHANGED;
        }
        if delta > 0.0 && self.script.as_ref().is_some_and(|script| script.scroll_pending(&self.engine)) { SCROLL_PENDING }
        else { 0 }
    }

    fn back(&mut self) -> bool {
        self.engine.back()
    }

    #[cfg(feature = "javascript")]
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
                let value = application::state_json(value);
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

    // None means the worker still owns the window. Poll before checking live
    // scene readiness, which can change independently of this submission.
    fn render(&mut self, _interactive: bool) -> Option<RenderOutcome> {
        #[cfg(feature = "render-worker")]
        if let Some(worker) = &mut self.render_worker && worker.busy() {
            match worker.receive(false) {
                Ok(None) => return None,
                Ok(Some((surface, result))) => {
                    self.surface = Some(surface);
                    return Some(self.finish_render(result));
                }
                Err(_) => {
                    android_log(ANDROID_LOG_ERROR, "render worker stopped");
                    self.detach();
                    return Some(RenderOutcome::SurfaceLost);
                }
            }
        }
        // Keep the last complete frame until the new content is ready.
        if !self.engine.list_viewports_ready() || !self.engine.camera_review_ready() || !self.engine.screen_images_ready() {
            return Some(RenderOutcome::Skipped);
        }
        #[cfg(feature = "image")]
        if let Some(surface) = &mut self.surface {
            surface.renderer.set_image_cache_budget(self.engine.image_texture_budget());
        }
        #[cfg(feature = "render-worker")]
        if _interactive {
            if let Some(worker) = &mut self.render_worker {
                #[cfg(feature = "benchmark")]
                let _trace = PerfTraceSection::new(b"Ink snapshot and dispatch\0");
                if worker.submit(&mut self.surface, self.engine.scene()) {
                    #[cfg(feature = "benchmark")]
                    {
                        self.dispatched_metrics = Some((self.engine.take_perf_metrics(), std::mem::take(&mut self.update_ns)));
                    }
                    return None;
                }
                self.render_worker = None;
            }
        }
        let Some(surface) = &mut self.surface else {
            return Some(RenderOutcome::Skipped);
        };
        // Drop retained image references when interaction ends.
        #[cfg(feature = "render-worker")]
        if let Some(worker) = &mut self.render_worker {
            worker.discard_snapshot();
        }
        let result = surface.draw(self.engine.scene());
        Some(self.finish_render(result))
    }

    fn finish_render(&mut self, result: anyhow::Result<RenderOutcome>) -> RenderOutcome {
        #[cfg(any(feature = "memory-diagnostics", feature = "benchmark"))]
        let surface = self.surface.as_mut().unwrap();
        #[cfg(all(feature = "render-worker", feature = "benchmark"))]
        let dispatched = self.dispatched_metrics.take();
        let outcome = match result {
            Ok(request @ RenderOutcome::NeedsSystemGlyph(_)) => return request,
            Ok(RenderOutcome::Skipped) => {
                android_log(ANDROID_LOG_WARN, "surface skipped dirty frame");
                RenderOutcome::Skipped
            }
            Ok(outcome) => outcome,
            Err(error) => {
                android_log(ANDROID_LOG_ERROR, &format!("failed to render dirty frame: {error:#}"));
                RenderOutcome::Skipped
            }
        };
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
                        "native": self.script.as_ref().map(|script| script.memory_diagnostics()),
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
            #[cfg(not(feature = "render-worker"))]
            let dispatched = None;
            let (core, update_ns) = dispatched.unwrap_or_else(|| {
                (self.engine.take_perf_metrics(), std::mem::take(&mut self.update_ns))
            });
            let renderer = surface.renderer.take_perf_metrics();
            android_log(
                ANDROID_LOG_INFO,
                &format!(
                    "Perf revision={} update_ns={} measure_ns={} relayout_ns={} nodes_measured={} full_rebuilds={} incremental_rebuilds={} prepare_ns={} upload_ns={} acquire_ns={} encode_ns={} submit_present_ns={} frame_ns={} instances={} uploaded_bytes={} draw_calls={} cache_misses={} render_area_pixels={} staging_allocations={} staging_allocation_bytes={}",
                    option_env!("INK_BENCHMARK_REVISION").unwrap_or("unknown"),
                    update_ns,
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
                    renderer.render_area_pixels,
                    renderer.staging_allocations,
                    renderer.staging_allocation_bytes,
                ),
            );
            if let Some(ns) = renderer.gpu_ns {
                android_log(ANDROID_LOG_INFO, &format!("GPU command_span_ns={ns}"));
            }
        }
        if matches!(outcome, RenderOutcome::SurfaceLost) {
            android_log(ANDROID_LOG_ERROR, "Vulkan surface was lost");
            self.detach();
        }
        outcome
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

// A compiled ASCII screen only exchanges fixed replies, the cache path
// and cutout bounds. Keep the normal JNI adapter for callbacks and unwinding.
const DIRECT_JNI: bool = ink_core::COMPILED_SCREEN && ink_core::ASCII_SCREEN
    && cfg!(all(panic = "abort", not(feature = "render-worker")));

fn static_reply<'local>(env: &mut EnvUnowned<'local>, value: &jni::strings::JNIStr) -> JString<'local> {
    if !DIRECT_JNI {
        return env.with_env(|env| JString::from_jni_str(env, value))
            .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
    }
    // The JVM owns this frame and the returned local reference. JNIStr is
    // terminated modified UTF-8. Any allocation exception propagates to Java.
    use jni::refs::Reference;
    let env = env.as_raw();
    unsafe {
        let jni = &(**env).v1_2;
        let string = (jni.NewStringUTF)(env, value.as_ptr());
        if string.is_null() && !(jni.ExceptionCheck)(env) {
            let class = (jni.FindClass)(env, c"java/lang/RuntimeException".as_ptr());
            if !class.is_null() {
                (jni.ThrowNew)(env, class, c"NewStringUTF returned null".as_ptr());
            }
        }
        JString::kind_from_raw(string)
    }
}

fn cache_directory_string(env: &mut EnvUnowned<'_>, path: &JString<'_>) -> String {
    if !DIRECT_JNI {
        return env.with_env(|env| path.try_to_string(env))
            .resolve::<jni::errors::LogErrorAndDefault>();
    }
    if path.is_null() {
        android_log(ANDROID_LOG_ERROR, "missing cache directory");
        return String::new();
    }
    let env = env.as_raw();
    // A Java string is immutable. Use the reported UTF-16 length for both
    // the destination and region to avoid pinning a GC-managed object.
    unsafe {
        let jni = &(**env).v1_2;
        let len = (jni.GetStringLength)(env, path.as_raw());
        if len == 0 { return String::new(); }
        let mut data = vec![0; len as usize];
        (jni.GetStringRegion)(env, path.as_raw(), 0, len, data.as_mut_ptr());
        if (jni.ExceptionCheck)(env) {
            android_log(ANDROID_LOG_ERROR, "reading cache directory failed");
            return String::new();
        }
        String::from_utf16_lossy(&data)
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCreate(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    cache_directory: JString<'_>,
    media_previews: jboolean,
) -> jlong {
    let cache = cache_directory_string(&mut env, &cache_directory);
    if !ink_core::COMPILED_SCREEN && media_previews && !cache.is_empty() {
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
    engines.active.insert(id, Arc::new(parking_lot::Mutex::new(AndroidEngine::new(cache))));
    id
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativePrewarm(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    cache_directory: JString<'_>,
    _manager: JObject<'_>,
) {
    let cache = cache_directory_string(&mut env, &cache_directory);
    let cache = pipeline_cache_path(&cache);
    if let Ok(mut prewarm) = PREWARMED_RENDERER.lock()
        && !prewarm.closed
        && prewarm.preparation.is_none()
    {
        prewarm.preparation = Some((cache.clone(), RendererPreparation::start(cache, None)));
    }
    #[cfg(any(feature = "javascript", not(feature = "compiled-screen")))]
    if let Some(assets) = env
        .with_env(|env| assets::BundleAssets::new(env, &_manager).map(Some))
        .resolve::<jni::errors::LogErrorAndDefault>()
    {
        application::prewarm_app(assets);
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
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeDiscardPrewarm(_env: EnvUnowned<'_>, _class: JClass<'_>) {
    if let Ok(mut prewarm) = PREWARMED_RENDERER.lock() {
        prewarm.closed = true;
        prewarm.preparation = None;
    }
    #[cfg(any(feature = "javascript", not(feature = "compiled-screen")))]
    take_prewarmed_app();
}

/// Ink's regular primary face: the system sans-serif when Ink draws it, otherwise Public Sans.
#[cfg(feature = "text-input")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativePrimaryFont<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jni::objects::JByteBuffer<'local> {
    let (data, _) = ink_core::primary_font_data();
    env.with_env(|env| unsafe {
        // The font data is static and read-only; Android only reads through this buffer.
        env.new_direct_byte_buffer(data.as_ptr().cast_mut(), data.len())
    })
    .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[cfg(feature = "text-input")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativePrimaryFontIndex(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
) -> jint {
    ink_core::primary_font_data().1 as jint
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCameraReviewReady(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jboolean {
    if !cfg!(feature = "camera") { return true as jboolean; }
    engine(handle)
        .map(|engine| engine.lock_arc())
        .is_none_or(|engine| engine.engine.camera_review_ready()) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCameraPortal<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> JString<'local> {
    if !cfg!(feature = "camera") {
        return static_reply(&mut env, jni::jni_str!(""));
    }
    let Some(mut engine) = engine(handle).map(|engine| engine.lock_arc()) else {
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
    env.with_env(|env| env.new_string(value))
        .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeMapPortal<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> JString<'local> {
    if !cfg!(feature = "maps") {
        return static_reply(&mut env, jni::jni_str!(""));
    }
    let Some(mut engine) = engine(handle).map(|engine| engine.lock_arc()) else {
        return JString::default();
    };
    let state = engine.engine.scene().map_portal;
    if engine.sent_map_portal == Some(state) {
        return JString::default();
    }
    engine.sent_map_portal = Some(state);
    let value = state.map_or_else(String::new, |portal| {
        serde_json::json!({
            "controller": portal.controller.index() as i64,
            "x": portal.rect.x.round() as i32,
            "y": portal.rect.y.round() as i32,
            "width": portal.rect.width.round().max(1.0) as i32,
            "height": portal.rect.height.round().max(1.0) as i32,
        }).to_string()
    });
    env.with_env(|env| env.new_string(value))
        .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeVideoPortal<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> JString<'local> {
    if !cfg!(feature = "video") {
        return static_reply(&mut env, jni::jni_str!(""));
    }
    let Some(mut engine) = engine(handle).map(|engine| engine.lock_arc()) else {
        return JString::default();
    };
    let state = engine.engine.scene().video_portal;
    if engine.sent_video_portal == Some(state) {
        return JString::default();
    }
    engine.sent_video_portal = Some(state);
    let value = state.map_or_else(String::new, |portal| {
        serde_json::json!({
            "controller": portal.controller.index() as i64,
            "x": portal.rect.x.round() as i32,
            "y": portal.rect.y.round() as i32,
            "width": portal.rect.width.round().max(1.0) as i32,
            "height": portal.rect.height.round().max(1.0) as i32,
            "clipX": portal.clip.x.round() as i32,
            "clipY": portal.clip.y.round() as i32,
            "clipWidth": portal.clip.width.round().max(0.0) as i32,
            "clipHeight": portal.clip.height.round().max(0.0) as i32,
        }).to_string()
    });
    env.with_env(|env| env.new_string(value))
        .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAttachSurface(
    env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    surface: JObject<'_>,
    width: jint,
    height: jint,
) -> jint {
    let Some(engine) = engine(handle) else {
        return 0;
    };
    let mut engine = engine.lock_arc();
    if engine.attach(&env, &surface, dimension(width), dimension(height)) { 1 }
    else if engine.preparing_renderer.is_some() { 2 }
    else { 0 }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeSetKeyboardInset(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    height: jint,
) -> jboolean {
    let Some(engine) = engine(handle) else {
        return false;
    };
    let mut engine = engine.lock_arc();
    let changed = engine.engine.set_keyboard_inset(height.max(0) as u32);
    if changed {
        engine.notify_layout_inputs();
    }
    changed
}

fn cutout_bounds(env: &mut EnvUnowned<'_>, bounds: &JIntArray<'_>) -> Vec<jint> {
    if !DIRECT_JNI {
        return env.with_env(|env| -> jni::errors::Result<_> {
            let mut data = vec![0; bounds.len(env)?];
            bounds.get_region(env, 0, &mut data)?;
            Ok(data)
        }).resolve::<jni::errors::LogErrorAndDefault>();
    }
    if bounds.is_null() {
        android_log(ANDROID_LOG_ERROR, "missing display cutouts");
        return Vec::new();
    }
    let env = env.as_raw();
    // JNI arrays have a fixed length. Read the entire int[] into an
    // equally sized buffer without keeping a reference past this call.
    unsafe {
        let jni = &(**env).v1_2;
        let len = (jni.GetArrayLength)(env, bounds.as_raw());
        if len == 0 { return Vec::new(); }
        let mut data = vec![0; len as usize];
        (jni.GetIntArrayRegion)(env, bounds.as_raw(), 0, len, data.as_mut_ptr());
        if (jni.ExceptionCheck)(env) {
            android_log(ANDROID_LOG_ERROR, "reading display cutouts failed");
            return Vec::new();
        }
        data
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeSetDisplayCutouts(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    bounds: JIntArray<'_>,
) -> jboolean {
    let cutouts = cutout_bounds(&mut env, &bounds).chunks_exact(4).map(|bounds| Rect {
        x: bounds[0] as f32,
        y: bounds[1] as f32,
        width: (bounds[2] - bounds[0]).max(0) as f32,
        height: (bounds[3] - bounds[1]).max(0) as f32,
    }).collect();
    let Some(engine) = engine(handle) else {
        return false;
    };
    let mut engine = engine.lock_arc();
    let changed = engine.engine.set_display_cutouts(cutouts);
    if changed {
        engine.notify_layout_inputs();
    }
    changed
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeResize(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    width: jint,
    height: jint,
) {
    let Some(engine) = engine(handle) else {
        return;
    };
    let mut engine = engine.lock_arc();
    engine.resize(dimension(width), dimension(height));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeSetViewportScale(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    scale: jfloat,
) {
    if let Some(engine) = engine(handle) {
        let mut engine = engine.lock_arc();
        if engine.engine.set_viewport_scale(scale) {
            engine.notify_layout_inputs();
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeImageWaitRemaining(
    _env: EnvUnowned<'_>, _class: JClass<'_>, handle: jlong,
) -> jlong {
    if ink_core::COMPILED_SCREEN { return 0; }
    engine(handle).map(|engine| engine.lock_arc())
        .map_or(0, |engine| engine.engine.image_wait_remaining_ms() as jlong)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeHasSceneAnimations(
    _env: EnvUnowned<'_>, _class: JClass<'_>, handle: jlong,
) -> jboolean {
    engine(handle).map(|engine| engine.lock_arc())
        .is_some_and(|engine| engine.engine.has_scene_animations()) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeNextSceneFrame(
    _env: EnvUnowned<'_>, _class: JClass<'_>, handle: jlong,
) -> jlong {
    engine(handle).map(|engine| engine.lock_arc())
        .and_then(|engine| engine.engine.next_scene_frame())
        .map_or(-1, |delay| delay.as_millis().min(jlong::MAX as u128) as jlong)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAnimateScene(
    _env: EnvUnowned<'_>, _class: JClass<'_>, handle: jlong,
) -> jboolean {
    engine(handle).map(|engine| engine.lock_arc())
        .is_some_and(|mut engine| engine.engine.animate_scene()) as jboolean
}

#[cfg(feature = "presentation-timing")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCollectPresentation(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
) {
    if let Some(engine) = engine(handle)
        && let Some(surface) = &mut engine.lock().surface
    {
        surface.collect_presentation();
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeFrameReady(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    target: jlong,
    period: jlong,
) -> jboolean {
    engine(handle)
        .map(|engine| engine.lock_arc())
        .is_some_and(|mut engine| {
            #[cfg(feature = "render-worker")]
            if engine.render_worker.as_ref().is_some_and(RenderWorker::busy) {
                return false;
            }
            engine.surface.as_mut().is_none_or(|surface| {
                let renderer = &mut surface.renderer;
                renderer.frame_ready()
                    && (target <= 0 || !renderer.display_queued(target as u64, period as u64))
            })
        }) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCanPresentPointerMove(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    id: jint,
    y: jfloat,
) -> jboolean {
    engine(handle)
        .map(|engine| engine.lock_arc())
        .is_some_and(|engine| engine.engine.can_present_pointer_move(id, y)) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativePointer(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    action: jint,
    id: jint,
    x: jfloat,
    y: jfloat,
) -> jint {
    engine(handle)
        .map(|engine| engine.lock_arc())
        .map_or(0, |mut engine| engine.pointer(action, id, x, y))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeImagePinchBegin(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    x: jfloat,
    y: jfloat,
) -> jint {
    if ink_core::COMPILED_SCREEN { return 0; }
    engine(handle)
        .map(|engine| engine.lock_arc())
        .map_or(0, |mut engine| engine.image_pinch_begin(x, y))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeImagePinchUpdate(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    scale: jfloat,
    x: jfloat,
    y: jfloat,
) -> jint {
    if ink_core::COMPILED_SCREEN { return 0; }
    engine(handle)
        .map(|engine| engine.lock_arc())
        .map_or(0, |mut engine| engine.image_pinch_update(scale, x, y))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeImagePinchEnd(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
) {
    if ink_core::COMPILED_SCREEN { return; }
    if let Some(engine) = engine(handle)
        && let mut engine = engine.lock_arc()
    {
        engine.engine.image_pinch_end();
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeImageZoomTarget(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    x: jfloat,
    y: jfloat,
) -> jlong {
    if ink_core::COMPILED_SCREEN { return 0; }
    engine(handle)
        .map(|engine| engine.lock_arc())
        .and_then(|engine| engine.image_zoom_target(x, y))
        .map_or(0, |target| target as jlong)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeImageDoubleTap(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    x: jfloat,
    y: jfloat,
) -> jint {
    if ink_core::COMPILED_SCREEN { return 0; }
    engine(handle)
        .map(|engine| engine.lock_arc())
        .map_or(0, |mut engine| engine.image_double_tap(x, y))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeScrollBy(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    delta: jfloat,
) -> jint {
    engine(handle)
        .map(|engine| engine.lock_arc())
        .map_or(0, |mut engine| engine.scroll_by(delta))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeRender<'local>(
    env: EnvUnowned<'local>, _class: JClass<'local>, handle: jlong,
) -> JString<'local> {
    render_frame(env, handle, None)
}

#[cfg(feature = "render-worker")]
jni::bind_java_type! {
    RenderReady => java.lang.Runnable,
    methods { fn run { sig = (), } },
}

#[cfg(feature = "render-worker")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeRenderInteractive<'local>(
    env: EnvUnowned<'local>, _class: JClass<'local>, handle: jlong, ready: JObject<'local>,
) -> JString<'local> {
    render_frame(env, handle, Some(ready))
}

fn render_frame<'local>(mut env: EnvUnowned<'local>, handle: jlong, ready: Option<JObject<'local>>) -> JString<'local> {
    let outcome = if let Some(engine) = engine(handle)
        && let mut engine = engine.lock_arc()
    {
        let interactive = ready.is_some();
        #[cfg(feature = "render-worker")]
        if engine.render_worker.is_none() && let Some(callback) = ready {
            let target = env.with_env(|env| -> jni::errors::Result<_> {
                let vm = env.get_java_vm()?;
                let callback = env.new_global_ref(env.cast_local::<RenderReady>(callback)?)?;
                Ok(Some((vm, callback)))
            }).resolve::<jni::errors::LogErrorAndDefault>();
            if let Some((vm, callback)) = target {
                match RenderWorker::start(AttachedSurface::draw, move || {
                    if let Err(error) = vm.attach_current_thread(|env| callback.run(env)) {
                        android_log(ANDROID_LOG_WARN, &error.to_string());
                    }
                }) {
                    Ok(worker) => engine.render_worker = Some(worker),
                    Err(error) => android_log(ANDROID_LOG_WARN, &format!("render worker unavailable: {error}")),
                }
            }
        }
        engine.render(interactive)
    } else {
        Some(RenderOutcome::Skipped)
    };
    let value = match outcome {
        None => jni::jni_str!("pending"),
        Some(RenderOutcome::Presented) => jni::jni_str!("presented"),
        Some(RenderOutcome::Deferred) => jni::jni_str!("retry"),
        Some(RenderOutcome::SurfaceLost) => jni::jni_str!("surface-lost"),
        Some(RenderOutcome::NeedsSystemGlyph(request)) if !DIRECT_JNI => {
            let value = format!("{}\n{}\n{}", request.id, request.pixel_size, request.grapheme);
            return env.with_env(|env| env.new_string(value))
                .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
        }
        _ => jni::jni_str!(""),
    };
    static_reply(&mut env, value)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeInstallSystemGlyph(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
    pixels: JIntArray<'_>,
) -> jboolean {
    if ink_core::ASCII_SCREEN { return false; }
    let pixels = env
        .with_env(|env| -> jni::errors::Result<Vec<u8>> {
            let mut argb = vec![0; env.get_array_length(&pixels)? as usize];
            env.get_int_array_region(&pixels, 0, &mut argb)?;
            // Bitmap.getPixels returns straight-alpha ARGB; Vulkan samples RGBA.
            Ok(argb
                .into_iter()
                .flat_map(|pixel| (pixel as u32).rotate_left(8).to_be_bytes())
                .collect())
        })
        .resolve::<jni::errors::LogErrorAndDefault>();
    if let Some(engine) = engine(handle)
        && let mut engine = engine.lock_arc()
    {
        return engine.install_system_glyph(request_id as u64, &pixels) as jboolean;
    }
    false
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeBack(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jboolean {
    engine(handle)
        .map(|engine| engine.lock_arc())
        .is_some_and(|mut engine| engine.back()) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeTextInputState(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jint {
    if !cfg!(feature = "text-input") { return 0; }
    engine(handle)
        .map(|engine| engine.lock_arc())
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
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    handle: jlong,
) -> JString<'local> {
    if !cfg!(feature = "text-input") {
        return static_reply(&mut env, jni::jni_str!(""));
    }
    let value = engine(handle)
        .map(|engine| engine.lock_arc())
        .map(|engine| engine.engine.text_input_context())
        .unwrap_or_default();
    env.with_env(|env| env.new_string(value))
        .resolve::<jni::errors::ThrowRuntimeExAndDefault>()
}

#[cfg(feature = "javascript")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeTextInput(
    mut env: EnvUnowned<'_>,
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
            env.with_env(|env| value.try_to_string(env))
                .resolve::<jni::errors::LogErrorAndDefault>(),
        )),
        _ => None,
    };
    let Some(edit) = edit else {
        return false as jboolean;
    };
    engine(handle)
        .map(|engine| engine.lock_arc())
        .is_some_and(|mut engine| engine.edit_text(edit)) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeIsLightAppearance(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
) -> jboolean {
    engine(handle)
        .map(|engine| engine.lock_arc().engine.scene().light)
        .unwrap_or(false) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeNextRequest<'local>(
    mut env: EnvUnowned<'local>, _class: JClass<'local>, handle: jlong,
) -> JString<'local> {
    let value = engine(handle).map(|engine| engine.lock_arc()).and_then(|mut engine| {
        let started = std::time::Instant::now();
        for _ in 0..32 {
            let request = engine.engine.take_native_request()?;
            if request.module() == "ink" && request.operation() == "event" {
                #[cfg(feature = "bridge-timing")]
                android_log(ANDROID_LOG_INFO, &format!("ReactDispatch ns={}", benchmark_time_ns()));
                #[cfg(feature = "javascript")]
                if let Some(script) = &engine.script && let Err(error) = script.send(request.payload().to_owned()) {
                    android_log(ANDROID_LOG_ERROR, &error.to_string());
                }
                engine.engine.complete_native_action(request.id());
                if started.elapsed() < std::time::Duration::from_millis(4) { continue; }
                break;
            }
            return Some(serde_json::json!({
                "id": request.id(), "kind": match request.kind() {
                    NativeRequestKind::Action => 1, NativeRequestKind::Cancel => 2, NativeRequestKind::Image => 3,
                },
                "controller": request.controller().map_or(-1, |id| id.index() as i64),
                "module": request.module(), "operation": request.operation(),
                "payload": request.payload(), "timeout": request.timeout_ms(),
            }).to_string());
        }
        Some("{\"yield\":true}".to_owned())
    });
    match value {
        Some(value) => env.with_env(|env| env.new_string(value)).resolve::<jni::errors::ThrowRuntimeExAndDefault>(),
        None => JString::default(),
    }
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCompletePixels(
    mut env: EnvUnowned<'_>,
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
    let pixels = env
        .with_env(|env| env.convert_byte_array(&rgba))
        .resolve::<jni::errors::LogErrorAndDefault>();
    engine(handle)
        .map(|engine| engine.lock_arc())
        .is_some_and(|mut engine| {
            engine.complete_native_image(request_id as u64, width as u32, height as u32, pixels)
        }) as jboolean
}

#[cfg(feature = "image")]
// Returns 0 when unchanged, 1 when the screen changed and 2 when only offscreen images changed.
fn complete_encoded_image(handle: jlong, request_id: jlong, source: image::Source<'_>, thumbnail_dir: &str) -> jint {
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
        let engine = engine.lock_arc();
        engine.engine.image_request_target(request_id as u64)
            .map(|target| (target, engine.engine.media_request_url(request_id as u64).and_then(ink_core::media_previews::media_key)))
    }) else {
        return 0;
    };
    let decoded = image::decode(source, width, height, fit, looping, thumbnail_dir);
    if let (Some(key), Ok((width, height, pixels, _))) = (media, &decoded)
        && let Some(previews) = ink_core::media_previews::previews()
        && !previews.contains(key)
        && let Some(preview) = ink_core::media_previews::square_preview(pixels, *width, *height)
    {
        previews.insert(key, preview);
    }
    let mut engine = engine.lock_arc();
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
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
    path: JString<'_>,
    thumbnail_dir: JString<'_>,
) -> jint {
    let thumbnail_dir = env
        .with_env(|env| thumbnail_dir.try_to_string(env))
        .resolve::<jni::errors::LogErrorAndDefault>();
    let path = env
        .with_env(|env| path.try_to_string(env))
        .resolve::<jni::errors::LogErrorAndDefault>();
    complete_encoded_image(handle, request_id, image::Source::File(&path), &thumbnail_dir)
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCompleteAsset(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
    assets: JObject<'_>,
    path: JString<'_>,
) -> jint {
    let manager = unsafe { image::AAssetManager_fromJava(env.as_raw().cast(), assets.as_raw().cast()) };
    let path = env
        .with_env(|env| path.try_to_string(env))
        .resolve::<jni::errors::LogErrorAndDefault>();
    complete_encoded_image(handle, request_id, image::Source::Asset(manager, &path), "")
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCompleteEncoded(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
    bytes: JByteArray<'_>,
    size: jint,
    thumbnail_dir: JString<'_>,
) -> jint {
    let thumbnail_dir = env
        .with_env(|env| thumbnail_dir.try_to_string(env))
        .resolve::<jni::errors::LogErrorAndDefault>();
    let bytes = env
        .with_env(|env| -> jni::errors::Result<Vec<u8>> {
            let mut buffer = env.convert_byte_array(&bytes)?;
            buffer.truncate(size.max(0) as usize);
            Ok(buffer)
        })
        .resolve::<jni::errors::LogErrorAndDefault>();
    complete_encoded_image(handle, request_id, image::Source::Bytes(bytes), &thumbnail_dir)
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeMediaPreviewNeeded(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    url: JString<'_>,
) -> jboolean {
    let url = env.with_env(|env| url.try_to_string(env)).resolve::<jni::errors::LogErrorAndDefault>();
    let (Some(key), Some(previews)) = (ink_core::media_previews::media_key(&url), ink_core::media_previews::previews()) else {
        return false as jboolean;
    };
    !previews.contains(key) as jboolean
}

#[cfg(feature = "image")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeMediaPreviewStore(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    url: JString<'_>,
    bytes: JByteArray<'_>,
) -> jboolean {
    let (url, bytes) = env
        .with_env(|env| -> jni::errors::Result<(String, Vec<u8>)> {
            Ok((url.try_to_string(env)?, env.convert_byte_array(&bytes)?))
        })
        .resolve::<jni::errors::LogErrorAndDefault>();
    let (Some(key), Some(previews)) = (ink_core::media_previews::media_key(&url), ink_core::media_previews::previews()) else {
        return false as jboolean;
    };
    let side = ink_core::media_previews::PREVIEW_SIZE;
    let Ok((width, height, pixels, _)) = image::decode(image::Source::Bytes(bytes), side, side, ink_core::ImageFit::Cover, false, "") else {
        return false as jboolean;
    };
    let Some(preview) = ink_core::media_previews::square_preview(&pixels, width, height) else { return false as jboolean; };
    previews.insert(key, preview);
    true as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeFailRequest(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
    kind: jint,
    message: JString<'_>,
    retryable: jboolean,
) -> jboolean {
    if ink_core::COMPILED_SCREEN { return false; }
    let message = env
        .with_env(|env| message.try_to_string(env))
        .resolve::<jni::errors::LogErrorAndDefault>();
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
        .map(|engine| engine.lock_arc())
        .is_some_and(|mut engine| {
            engine.fail_native(
                request_id as u64,
                ResourceError::new(kind, message, retryable),
            )
        }) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeCompleteAction(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    request_id: jlong,
) -> jboolean {
    if ink_core::COMPILED_SCREEN { return false; }
    engine(handle)
        .map(|engine| engine.lock_arc())
        .is_some_and(|mut engine| engine.engine.complete_native_action(request_id as u64))
        as jboolean
}

#[cfg(feature = "audio")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAudioActivate(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    controller: jlong,
    kind: JString<'_>,
    config: JString<'_>,
) -> jboolean {
    let kind = env
        .with_env(|env| kind.try_to_string(env))
        .resolve::<jni::errors::LogErrorAndDefault>();
    let config = env
        .with_env(|env| config.try_to_string(env))
        .resolve::<jni::errors::LogErrorAndDefault>();
    engine(handle)
        .map(|engine| engine.lock_arc())
        .is_some_and(|engine| {
            engine
                .audio
                .activate(ControllerId::new(controller as usize), &kind, &config)
        }) as jboolean
}

#[cfg(feature = "audio")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAudioDeactivate(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    controller: jlong,
) {
    if let Some(engine) = engine(handle).map(|engine| engine.lock_arc()) {
        engine
            .audio
            .deactivate(ControllerId::new(controller as usize));
    }
}

#[cfg(feature = "audio")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAudioSetEnabled(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    controller: jlong,
    enabled: jboolean,
) -> jboolean {
    engine(handle)
        .map(|engine| engine.lock_arc())
        .is_some_and(|engine| {
            engine
                .audio
                .set_enabled(ControllerId::new(controller as usize), enabled)
        }) as jboolean
}

#[cfg(feature = "audio")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAudioObserve(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    controller: jlong,
    observed: jboolean,
) -> jboolean {
    engine(handle)
        .map(|engine| engine.lock_arc())
        .is_some_and(|engine| {
            engine.audio.observe(ControllerId::new(controller as usize), observed)
        }) as jboolean
}

#[cfg(feature = "audio")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeAudioSamples(
    mut env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
    samples: JShortArray<'_>,
    sample_rate: jint,
) -> jboolean {
    let samples = env
        .with_env(|env| {
            let mut output = vec![0_i16; samples.len(env)?];
            samples.get_region(env, 0, &mut output)?;
            Ok::<_, jni::errors::Error>(output)
        })
        .resolve::<jni::errors::LogErrorAndDefault>();
    if let Some(engine) = engine(handle) {
        engine.lock_arc().audio.submit(samples, sample_rate as u32);
        true as jboolean
    } else { false as jboolean }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeDetachSurface(
    _env: EnvUnowned<'_>,
    _class: JClass<'_>,
    handle: jlong,
) {
    let Some(engine) = engine(handle) else {
        return;
    };
    let mut engine = engine.lock_arc();
    engine.detach();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_vandam_ink_InkNative_nativeDestroy(
    _env: EnvUnowned<'_>,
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
    active: HashMap<jlong, Arc<parking_lot::Mutex<AndroidEngine>>>,
}

fn engines() -> &'static Mutex<Engines> {
    static ENGINES: OnceLock<Mutex<Engines>> = OnceLock::new();
    ENGINES.get_or_init(Mutex::default)
}

fn engine(handle: jlong) -> Option<Arc<parking_lot::Mutex<AndroidEngine>>> {
    engines().lock().ok()?.active.get(&handle).cloned()
}

fn dimension(value: jint) -> u32 {
    value.max(0) as u32
}

fn android_log(priority: c_int, message: &str) {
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
