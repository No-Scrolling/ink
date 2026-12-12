#[cfg(all(feature = "image", any(target_os = "android", all(test, unix))))]
mod thumbnails;
#[cfg(all(feature = "image", any(target_os = "android", all(test, unix))))]
mod rgba;
#[cfg(target_os = "android")]
mod android;
#[cfg(all(target_os = "android", feature = "compiled-screen", not(feature = "javascript")))]
pub use android::application as compiled;
#[cfg(all(target_os = "android", feature = "audio"))]
mod audio;

#[cfg(all(target_os = "android", feature = "camera-photo"))]
mod camera_pixels;

#[cfg(all(feature = "render-worker", any(target_os = "android", test)))]
mod render_worker;

#[cfg(any(target_os = "android", all(test, feature = "render-worker")))]
struct AttachedSurface {
    renderer: ink_renderer_vulkan::Renderer,
    #[cfg(target_os = "android")]
    _window: ndk::native_window::NativeWindow,
}

// Vulkan buffers and their window move together. A worker or the engine mutex owns them exclusively.
#[cfg(any(target_os = "android", all(test, feature = "render-worker")))]
unsafe impl Send for AttachedSurface {}
