mod compact;
#[cfg(feature = "text-input")]
mod editor;
mod glyph_atlas;
#[cfg_attr(target_arch = "wasm32", path = "gpu/web.rs")]
mod gpu;
mod merlin;
mod system_glyph;

#[cfg(feature = "perf")]
pub use compact::{RenderMemoryMetrics, RenderPerfMetrics};
pub use compact::{RenderOutcome, Renderer};
#[cfg(feature = "text-input")]
pub use editor::EditorImage;
pub use system_glyph::SystemGlyphRequest;

/// Startup timing is opt-in with the existing presentation instrumentation.
pub struct StartupSpan {
    #[cfg(all(target_os = "android", feature = "presentation-timing"))]
    name: &'static str,
    #[cfg(all(target_os = "android", feature = "presentation-timing"))]
    started: std::time::Instant,
}
impl StartupSpan {
    pub fn new(_name: &'static str) -> Self {
        #[cfg(all(target_os = "android", feature = "presentation-timing"))]
        startup_marker(&format!("span={} phase=begin", _name));
        Self {
            #[cfg(all(target_os = "android", feature = "presentation-timing"))]
            name: _name,
            #[cfg(all(target_os = "android", feature = "presentation-timing"))]
            started: std::time::Instant::now(),
        }
    }
}
impl Drop for StartupSpan {
    fn drop(&mut self) {
        #[cfg(all(target_os = "android", feature = "presentation-timing"))]
        startup_marker(&format!("span={} phase=end duration_ns={}", self.name, self.started.elapsed().as_nanos()));
    }
}
pub fn startup_marker(_message: &str) {
    #[cfg(all(target_os = "android", feature = "presentation-timing"))]
    {
        use std::ffi::{CString, c_char, c_int};
        #[link(name = "log")]
        unsafe extern "C" {
            fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
        }
        if let Ok(message) = CString::new(format!("Startup {}", _message)) {
            unsafe { __android_log_write(4, c"Ink".as_ptr(), message.as_ptr()); }
        }
    }
}
