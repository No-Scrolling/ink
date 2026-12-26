//! Ink's engine, React tree and renderer for browsers.
//!
//! The page calls these exports from its event loop. Calls never re-enter JavaScript apps:
//! messages for the app, native requests and errors collect in an outbox that the page drains
//! after each call, one record per line.
// The engine only builds for browsers; native workspace builds compile nothing here.
#![cfg(target_arch = "wasm32")]
// Exports receive pointers into this module's memory from the page, which owns them for the call.
#![allow(clippy::not_unsafe_ptr_arg_deref)]
use std::cell::RefCell;

use ink_core::{
    Engine, ImageFit, InvalidCanvasPathStyle, NativeRequestKind, PointerOutcome, ReactCommit,
    ReactTree, ResourceError, ResourceErrorKind, TextEdit, TextInputAction,
};
use ink_error::{Context, Error, Result};
use ink_protocol::{Value, json};
use ink_renderer_vulkan::{RenderOutcome, Renderer};
use serde::Serialize;

mod audio;

struct Host {
    engine: Engine,
    tree: ReactTree,
    renderer: Renderer,
    requested_fallback_fonts: bool,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
    static OUTBOX: RefCell<String> = const { RefCell::new(String::new()) };
}

const POINTER_CHANGED: i32 = 1;
const POINTER_ACTIVATED: i32 = 1 << 1;
const POINTER_CAPTURED: i32 = 1 << 2;
const POINTER_HAPTIC: i32 = 1 << 3;
const SCROLL_CHANGED: i32 = 1;
const SCROLL_PENDING: i32 = 2;

fn push(kind: char, record: &str) {
    OUTBOX.with_borrow_mut(|outbox| {
        outbox.push(kind);
        outbox.push_str(record);
        outbox.push('\n');
    });
}

fn push_event(event: &Value) {
    push('J', &json::write(event));
}

fn push_error(error: &ink_error::Error) {
    let kind = if error.is::<InvalidCanvasPathStyle>() { 'C' } else { 'E' };
    push(kind, &serde_json::to_string(&format!("{error:#}")).expect("a string is valid JSON"));
}

#[derive(Serialize)]
struct RequestRecord<'a> {
    id: u64,
    kind: &'static str,
    controller: Option<usize>,
    module: &'a str,
    operation: &'a str,
    payload: &'a str,
    timeout: u64,
    target: Option<ImageTarget>,
}

#[derive(Serialize)]
struct ImageTarget {
    width: u32,
    height: u32,
    fit: &'static str,
    looping: bool,
}

#[derive(Serialize)]
struct GlyphRecord<'a> {
    id: u64,
    grapheme: &'a str,
    size: u16,
}

impl Host {
    /// Queue input and list viewport events, then native requests the scene started.
    fn settle(&mut self) -> Result<()> {
        for event in self.tree.input_events(&self.engine) {
            push_event(&event);
        }
        if ink_core::fallback_fonts_needed() {
            if !self.requested_fallback_fonts {
                push('F', "");
                self.requested_fallback_fonts = true;
            }
            // Viewport events and image requests depend on the final text metrics.
            return Ok(());
        }
        for event in self.tree.viewport_events(&mut self.engine)? {
            push_event(&event);
        }
        while let Some(request) = self.engine.take_native_request() {
            if request.module() == "ink" && request.operation() == "event" {
                let event = request.event().context("event request has no event")?;
                push_event(&self.tree.route_native_message(event)?);
                self.engine.complete_native_action(request.id());
                continue;
            }
            let record = RequestRecord {
                id: request.id(),
                kind: match request.kind() {
                    NativeRequestKind::Action => "action",
                    NativeRequestKind::Cancel => "cancel",
                    NativeRequestKind::Image => "image",
                },
                controller: request.controller().map(|id| id.index().wrapping_neg()),
                module: request.module(),
                operation: request.operation(),
                payload: request.payload(),
                timeout: request.timeout_ms(),
                target: self.engine.image_request_target(request.id())
                    .map(|(width, height, fit, looping)| ImageTarget {
                        width, height, looping,
                        fit: match fit {
                            ImageFit::Contain => "contain",
                            ImageFit::Cover => "cover",
                        },
                    }),
            };
            push('R', &serde_json::to_string(&record).map_err(Error::caused_by)?);
        }
        Ok(())
    }
}

fn with_host<T: Default>(action: impl FnOnce(&mut Host) -> Result<T>) -> T {
    HOST.with_borrow_mut(|host| {
        let Some(host) = host else { return T::default() };
        let result = action(host).and_then(|value| host.settle().map(|()| value));
        result.unwrap_or_else(|error| {
            push_error(&error);
            T::default()
        })
    })
}

fn bytes<'a>(pointer: *const u8, length: usize) -> &'a [u8] {
    if length == 0 { &[] } else { unsafe { std::slice::from_raw_parts(pointer, length) } }
}

fn text<'a>(pointer: *const u8, length: usize) -> Result<&'a str> {
    std::str::from_utf8(bytes(pointer, length)).context("invalid UTF-8 from the page")
}

fn pointer_flags(outcome: PointerOutcome) -> i32 {
    (if outcome.changed { POINTER_CHANGED } else { 0 })
        | (if outcome.activated { POINTER_ACTIVATED } else { 0 })
        | (if outcome.captured { POINTER_CAPTURED } else { 0 })
        | (if outcome.haptic { POINTER_HAPTIC } else { 0 })
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_alloc(length: usize) -> *mut u8 {
    let mut buffer = std::mem::ManuallyDrop::new(Vec::<u8>::with_capacity(length.max(1)));
    buffer.as_mut_ptr()
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_free(pointer: *mut u8, length: usize) {
    drop(unsafe { Vec::from_raw_parts(pointer, 0, length.max(1)) });
}

/// Install an exported Public Sans weight before starting the engine. `weight` is the CSS
/// weight (400 regular, 300 light). Takes ownership of the buffer.
#[cfg(all(target_arch = "wasm32", feature = "external-primary-font"))]
#[unsafe(no_mangle)]
pub extern "C" fn ink_install_primary_font(weight: u32, pointer: *mut u8, length: usize) -> bool {
    let font = unsafe { Vec::from_raw_parts(pointer, length, length.max(1)) };
    let Some(weight) = ink_core::FontWeight::ALL.into_iter().find(|known| u32::from(known.value()) == weight) else {
        push_error(&ink_error::error!("unsupported font weight {weight}"));
        return false;
    };
    match ink_core::install_primary_font(weight, font) {
        Ok(()) => true,
        Err(error) => {
            push_error(&error);
            false
        }
    }
}

/// Install the symbol fallback fonts, which download beside the engine rather than inside it.
/// Call when the engine emits an `F` record. Takes ownership of both `ink_alloc` buffers.
#[unsafe(no_mangle)]
pub extern "C" fn ink_install_fonts(first: *mut u8, first_len: usize, second: *mut u8, second_len: usize) -> bool {
    let fonts = [(first, first_len), (second, second_len)]
        .into_iter()
        .map(|(pointer, length)| unsafe { Vec::from_raw_parts(pointer, length, length.max(1)) })
        .collect();
    match ink_core::install_fallback_fonts(fonts) {
        Ok(()) => with_host(|host| {
            host.engine.fallback_fonts_changed();
            host.renderer.fallback_fonts_changed();
            Ok(true)
        }),
        Err(error) => {
            push_error(&error);
            false
        }
    }
}

/// Start a session with the app's icon pack. Returns false and reports why on failure.
#[unsafe(no_mangle)]
pub extern "C" fn ink_start(icons: *const u8, icons_length: usize, width: u32, height: u32) -> bool {
    let started = (|| -> Result<Host> {
        let mut engine = Engine::new();
        engine.set_viewport(width, height);
        Ok(Host {
            engine,
            tree: ReactTree::with_icons(bytes(icons, icons_length))?,
            renderer: Renderer::web(width, height)?,
            requested_fallback_fonts: false,
        })
    })();
    HOST.with_borrow_mut(|host| match started {
        Ok(started) => {
            *host = Some(started);
            true
        }
        Err(error) => {
            push_error(&error);
            false
        }
    })
}

/// Write the outbox's `[pointer, length]` to `slot`. Records stay until [`ink_outbox_clear`].
#[unsafe(no_mangle)]
pub extern "C" fn ink_outbox(slot: *mut u32) {
    OUTBOX.with_borrow(|outbox| unsafe {
        *slot = outbox.as_ptr() as u32;
        *slot.add(1) = outbox.len() as u32;
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_outbox_clear() {
    OUTBOX.with_borrow_mut(String::clear);
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_commit(batch: *const u8, length: usize) -> bool {
    with_host(|host| {
        let operations = json::parse(text(batch, length)?).context("invalid React commit")?;
        let commit = ReactCommit::from_value(operations).map_err(Error::new)?;
        host.tree.apply(commit, &mut host.engine)?;
        Ok(true)
    })
}

/// Lay the scene out for a canvas of `width` × `height` device pixels.
#[unsafe(no_mangle)]
pub extern "C" fn ink_set_viewport(width: u32, height: u32) -> bool {
    with_host(|host| {
        // Resizing the canvas emptied it, even if it is back at its size of before.
        host.renderer.invalidate();
        Ok(host.engine.set_viewport(width, height))
    })
}

/// Draw the next frame even if it looks like the one on the page.
#[unsafe(no_mangle)]
pub extern "C" fn ink_redraw() {
    with_host(|host| {
        host.renderer.invalidate();
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_set_colour_scheme(light: bool) -> bool {
    with_host(|host| Ok(host.engine.set_colour_scheme(light)))
}

/// Pointer actions match Android's: 0 down, 1 up, 2 move, 3 cancel, 4 long press.
#[unsafe(no_mangle)]
pub extern "C" fn ink_pointer(action: i32, id: i32, x: f32, y: f32) -> i32 {
    with_host(|host| {
        let engine = &mut host.engine;
        Ok(pointer_flags(match action {
            0 => engine.pointer_down(id, x, y),
            1 => engine.pointer_up(id, x, y),
            2 => engine.pointer_move(id, x, y),
            3 => engine.pointer_cancel(),
            4 => engine.pointer_long_press(id, x, y),
            _ => PointerOutcome::default(),
        }))
    })
}

/// What the mouse is over, for the page's cursor: 0 nothing, 1 a control, 2 a text field.
#[unsafe(no_mangle)]
pub extern "C" fn ink_cursor(x: f32, y: f32) -> i32 {
    HOST.with_borrow(|host| host.as_ref().map_or(0, |host| i32::from(host.engine.cursor_at(x, y))))
}

/// Pinch-to-zoom on images. Begin returns whether an image took the gesture.
#[unsafe(no_mangle)]
pub extern "C" fn ink_image_pinch_begin(x: f32, y: f32) -> bool {
    with_host(|host| Ok(host.engine.image_pinch_begin(x, y)))
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_image_pinch_update(scale: f32, x: f32, y: f32) -> bool {
    with_host(|host| Ok(host.engine.image_pinch_update(scale, x, y)))
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_image_pinch_end() {
    with_host(|host| {
        host.engine.image_pinch_end();
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_can_present_pointer_move(id: i32, y: f32) -> bool {
    with_host(|host| Ok(host.engine.can_present_pointer_move(id, y)))
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_scroll_by(delta: f32) -> i32 {
    with_host(|host| {
        Ok(if host.engine.scroll_by(delta) {
            SCROLL_CHANGED
        } else if delta > 0.0 && host.tree.scroll_pending(&host.engine) {
            SCROLL_PENDING
        } else {
            0
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_back() -> bool {
    with_host(|host| Ok(host.engine.back()))
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_animate() -> bool {
    with_host(|host| Ok(host.engine.animate_scene()))
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_has_animations() -> bool {
    with_host(|host| Ok(host.engine.has_scene_animations()))
}

/// Milliseconds until the scene changes on its own, or -1 when it is still.
#[unsafe(no_mangle)]
pub extern "C" fn ink_next_frame() -> f64 {
    HOST.with_borrow(|host| {
        host.as_ref()
            .and_then(|host| host.engine.next_scene_frame())
            .map_or(-1.0, |delay| delay.as_secs_f64() * 1000.0)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_image_wait() -> f64 {
    HOST.with_borrow(|host| host.as_ref().map_or(0.0, |host| host.engine.image_wait_remaining_ms() as f64))
}

/// Draw the scene: 0 skipped, 1 presented, 2 deferred, 3 needs a system glyph (see the outbox).
#[unsafe(no_mangle)]
pub extern "C" fn ink_render() -> i32 {
    with_host(|host| {
        if ink_core::fallback_fonts_needed() {
            return Ok(2);
        }
        let engine = &host.engine;
        if !engine.list_viewports_ready() || !engine.camera_review_ready() || !engine.screen_images_ready() {
            return Ok(0);
        }
        Ok(match host.renderer.render(engine.scene())? {
            RenderOutcome::Presented | RenderOutcome::Unchanged => 1,
            RenderOutcome::Deferred => 2,
            RenderOutcome::NeedsSystemGlyph(request) => {
                let record = GlyphRecord { id: request.id, grapheme: &request.grapheme, size: request.pixel_size };
                push('G', &serde_json::to_string(&record).map_err(Error::caused_by)?);
                3
            }
            RenderOutcome::Skipped | RenderOutcome::SurfaceLost => 0,
        })
    })
}

/// Store a media library item's preview from RGBA pixels of any size.
#[unsafe(no_mangle)]
pub extern "C" fn ink_store_media_preview(
    url: *const u8,
    url_length: usize,
    pixels: *const u8,
    length: usize,
    width: u32,
    height: u32,
) -> bool {
    // As on Android, grid cells show these previews while full thumbnails load.
    let Ok(url) = text(url, url_length) else { return false };
    let Some(key) = ink_core::media_previews::media_key(url) else { return false };
    let Some(preview) = ink_core::media_previews::square_preview(bytes(pixels, length), width, height) else { return false };
    ink_core::media_previews::in_memory().insert(key, preview);
    true
}

/// Install an RGBA system glyph, or none when the page cannot draw it.
#[unsafe(no_mangle)]
pub extern "C" fn ink_install_glyph(id: f64, pixels: *const u8, length: usize) -> bool {
    with_host(|host| {
        let pixels = bytes(pixels, length);
        host.renderer.install_system_glyph(id as u64, (!pixels.is_empty()).then_some(pixels))?;
        Ok(true)
    })
}

/// Complete an image request with straight-alpha RGBA pixels. Returns 0 unchanged, 1 visible, 2 offscreen.
#[unsafe(no_mangle)]
pub extern "C" fn ink_complete_image(id: f64, width: u32, height: u32, pixels: *const u8, length: usize) -> i32 {
    with_host(|host| {
        let update = host.engine.complete_native_image(id as u64, width, height, bytes(pixels, length).to_vec(), None);
        Ok(match update {
            ink_core::ImageUpdate::Unchanged => 0,
            ink_core::ImageUpdate::Visible => 1,
            ink_core::ImageUpdate::Offscreen => 2,
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_fail_request(id: f64, message: *const u8, length: usize) -> bool {
    with_host(|host| {
        let error = ResourceError::new(ResourceErrorKind::Unavailable, text(message, length)?, false);
        Ok(host.engine.fail_native(id as u64, error))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_complete_action(id: f64) -> bool {
    with_host(|host| Ok(host.engine.complete_native_action(id as u64)))
}

/// Publish controller state for native scene bindings; empty state removes it.
#[unsafe(no_mangle)]
pub extern "C" fn ink_capture_state(controller: f64, state: *const u8, length: usize) -> bool {
    with_host(|host| {
        let state = text(state, length)?;
        if state.is_empty() {
            host.engine.remove_capture_state(controller as u64);
            return Ok(false);
        }
        Ok(host.engine.update_capture_state(controller as u64, &json::parse(state)?))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_playback_clock(controller: f64, position: f32, duration: f32, playing: bool, speed: f32) -> bool {
    with_host(|host| Ok(host.engine.update_playback_clock(controller as u64, position, duration, playing, speed)))
}

#[unsafe(no_mangle)]
pub extern "C" fn ink_remove_playback_clock(controller: f64) {
    with_host(|host| {
        host.engine.remove_playback_clock(controller as u64);
        Ok(())
    })
}

/// Text input state: bit 0 active, bits 1 and 2 the input mode, bits 3 and 4 the keyboard action.
#[unsafe(no_mangle)]
pub extern "C" fn ink_text_input_state() -> i32 {
    HOST.with_borrow(|host| {
        host.as_ref().map_or(0, |host| {
            let engine = &host.engine;
            let action = match engine.text_input_action() {
                TextInputAction::Return => 0,
                TextInputAction::Search => 1,
                TextInputAction::Done => 2,
            };
            // Bit 5: the field has onSubmit, so a hardware Enter submits even where Return adds lines.
            let submits = host.tree.submit_event(engine).is_some();
            i32::from(engine.text_input_active())
                | (engine.text_input_mode() as i32) << 1
                | action << 3
                | i32::from(submits) << 5
        })
    })
}

/// Queue the focused field's text and placement as a `T` record.
#[unsafe(no_mangle)]
pub extern "C" fn ink_text_input_context() {
    HOST.with_borrow(|host| {
        if let Some(host) = host {
            push('T', &host.engine.text_input_context());
        }
    });
}

/// Write the focused field's caret as `[x, y, width, height]` to `slot`. Returns false without one.
#[cfg(feature = "text-input")]
#[unsafe(no_mangle)]
pub extern "C" fn ink_text_input_caret(slot: *mut f32) -> bool {
    HOST.with_borrow(|host| {
        let Some(caret) = host.as_ref().and_then(|host| host.engine.text_input_caret()) else { return false };
        unsafe { std::ptr::copy_nonoverlapping([caret.x, caret.y, caret.width, caret.height].as_ptr(), slot, 4) };
        true
    })
}

#[cfg(not(feature = "text-input"))]
#[unsafe(no_mangle)]
pub extern "C" fn ink_text_input_caret(_slot: *mut f32) -> bool {
    false
}

/// Write `[controller, x, y, width, height, clip x, clip y, clip width, clip height]` to `slot`.
#[cfg(any(feature = "video", feature = "camera"))]
fn write_portal(slot: *mut f64, controller: ink_core::ControllerId, rect: ink_core::Rect, clip: ink_core::Rect) {
    let values = [
        controller.index().wrapping_neg() as f64,
        f64::from(rect.x), f64::from(rect.y), f64::from(rect.width), f64::from(rect.height),
        f64::from(clip.x), f64::from(clip.y), f64::from(clip.width), f64::from(clip.height),
    ];
    unsafe { std::ptr::copy_nonoverlapping(values.as_ptr(), slot, values.len()) };
}

#[cfg(feature = "video")]
#[unsafe(no_mangle)]
pub extern "C" fn ink_video_portal(slot: *mut f64) -> bool {
    HOST.with_borrow(|host| {
        let Some(portal) = host.as_ref().and_then(|host| host.engine.scene().video_portal) else { return false };
        write_portal(slot, portal.controller, portal.rect, portal.clip);
        true
    })
}

#[cfg(not(feature = "video"))]
#[unsafe(no_mangle)]
pub extern "C" fn ink_video_portal(_slot: *mut f64) -> bool {
    false
}

#[cfg(feature = "camera")]
#[unsafe(no_mangle)]
pub extern "C" fn ink_camera_portal(slot: *mut f64) -> bool {
    HOST.with_borrow(|host| {
        let Some(portal) = host.as_ref().and_then(|host| host.engine.scene().camera_portal) else { return false };
        let round = |rect: ink_core::Rect| {
            let x = rect.x.round();
            let y = rect.y.round();
            ink_core::Rect { x, y, width: (rect.x + rect.width).round() - x, height: (rect.y + rect.height).round() - y }
        };
        let clip = round(portal.clip);
        if clip.width <= 0.0 || clip.height <= 0.0 { return false; }
        write_portal(slot, portal.controller, round(portal.rect), clip);
        true
    })
}

/// Edits match Android's: 2 submit, 3 dismiss, 4 replace the text.
#[unsafe(no_mangle)]
pub extern "C" fn ink_text_edit(action: i32, value: *const u8, length: usize) -> bool {
    with_host(|host| {
        let edit = match action {
            2 => TextEdit::Submit,
            3 => TextEdit::Dismiss,
            4 => TextEdit::Update(text(value, length)?.to_owned()),
            _ => return Ok(false),
        };
        let submit = if edit == TextEdit::Submit { host.tree.submit_event(&host.engine) } else { None };
        let changed = submit.is_none() && host.engine.edit_text(edit);
        for event in host.tree.input_events(&host.engine) {
            push_event(&event);
        }
        if let Some(event) = submit {
            push_event(&event);
        }
        Ok(changed)
    })
}
