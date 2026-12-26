// Without images the compiler proves the code that handles them unreachable.
#![cfg_attr(not(feature = "image"), allow(unreachable_code, unused_variables, unused_mut))]
use std::time::{Duration, Instant};
use std::{
    collections::VecDeque,
    fmt,
    hash::{Hash, Hasher},
    sync::Arc,
};


pub use ink_protocol::SmolStr;
use ink_protocol::Prop;

/// Whether the app can name an element or property of a group in `ink-compiler/src/elements.json`.
macro_rules! uses {
    ($group:literal) => {
        !cfg!(ink_without = $group) && !crate::leave_out::has($group)
    };
}

/// Whether the app can give an element a property of this name.
macro_rules! sets {
    ($name:literal) => {
        !cfg!(ink_without_prop = $name) && !crate::leave_out::has(concat!(".", $name))
    };
}

/// Whether the app has a capability that is a feature of this crate, for what that sets without a property.
macro_rules! has {
    ($feature:literal) => {
        cfg!(feature = $feature) && !crate::leave_out::has(concat!("+", $feature))
    };
}

/// The property of a name in `ink-protocol/src/props.json`, which no element has if the app cannot set it.
macro_rules! prop {
    ($name:literal) => {
        if sets!($name) { const { Prop::known($name) } } else { Prop::NEVER }
    };
}

/// The type of a value that what only a group leads to must hold. An app that cannot name anything of the group has no
/// such value, so the compiler drops the code which handles what holds one.
macro_rules! support {
    ($group:literal) => {
        <() as crate::Support<{ !cfg!(ink_without = $group) }>>::Value
    };
}

/// The value that `support!` is the type of, if the app has it.
macro_rules! supported {
    ($group:literal) => {
        if uses!($group) { <() as crate::Support<{ !cfg!(ink_without = $group) }>>::VALUE } else { None }
    };
}

pub trait Support<const USED: bool> {
    type Value;
    const VALUE: Option<Self::Value>;
}

fn included<S>(support: Option<S>) -> ink_error::Result<S> {
    ink_error::Context::context(support, "native component is not included in this build")
}

impl Support<true> for () {
    type Value = ();
    const VALUE: Option<()> = Some(());
}

impl Support<false> for () {
    type Value = std::convert::Infallible;
    const VALUE: Option<Self::Value> = None;
}

/// What a test leaves out while it runs, as a release does for good, to compare the two.
#[cfg(feature = "leave-out")]
pub mod leave_out {
    use std::cell::RefCell;

    thread_local! {
        static NAMES: RefCell<std::collections::HashSet<String>> = RefCell::default();
    }

    /// Takes the names that `ink-capabilities-v1.json` lists as `without`, and behind a plus the capabilities it lacks.
    pub fn set(names: impl IntoIterator<Item = String>) {
        NAMES.with(|left_out| *left_out.borrow_mut() = names.into_iter().collect());
    }

    pub(crate) fn has(name: &str) -> bool {
        NAMES.with(|left_out| left_out.borrow().contains(name))
    }
}

#[cfg(not(feature = "leave-out"))]
mod leave_out {
    #[inline(always)]
    pub(crate) const fn has(_name: &str) -> bool {
        false
    }
}

/// Whether the app can set anything that a long press does.
#[inline(always)]
fn long_presses() -> bool {
    sets!("onLongPress") || sets!("onNextLongPress") || sets!("onPreviousLongPress")
}

#[inline(always)]
fn horizontal_stacks() -> bool {
    sets!("axis") || uses!("row") || has!("ui-messages")
}

/// Whether the app can draw a path, which is all that a scene has lines for.
#[inline(always)]
pub fn draws_lines() -> bool {
    uses!("canvas-path")
}

mod arabic;
mod bidi;
mod fonts;
mod unicode;
#[cfg(feature = "ui-canvas")]
mod canvas;
mod capture;
pub use capture::CaptureKind;
#[cfg(target_arch = "wasm32")]
pub use fonts::fallback_fonts_needed;
#[cfg(all(target_arch = "wasm32", feature = "external-primary-font"))]
pub use fonts::install_primary_font;
#[cfg(all(not(target_os = "android"), not(feature = "design-fonts")))]
pub use fonts::install_fallback_fonts;
pub use ink_font::{Font, GlyphId};
pub use fonts::{FontWeight, TextStyle, font_for_character, primary_font, primary_font_data, primary_raster_scale, tabular_digit_width, text_graphemes, text_width, styled_text_width, visual_text, visual_styled_text_width};

mod icon_assets;
mod icon_shape;
#[cfg(feature = "ui-lists")]
mod list;
mod masks;
pub mod media_previews;
#[cfg(feature = "text-input")]
mod native_editor;
mod react;
mod reuse;

pub use icon_assets::ReactIcon;
pub use icon_shape::{IconSegment, IconShape, IconStep};
pub use react::{InvalidCanvasPathStyle, ReactCommit, ReactTree};

#[cfg(all(feature = "perf", target_os = "android"))]
#[link(name = "android")]
unsafe extern "C" {
    fn ATrace_beginSection(section_name: *const std::ffi::c_char);
    fn ATrace_endSection();
    fn ATrace_setCounter(counter_name: *const std::ffi::c_char, counter_value: i64);
}

#[cfg(feature = "perf")]
#[doc(hidden)]
pub struct PerfTraceSection;

#[cfg(feature = "perf")]
impl PerfTraceSection {
    pub fn new(name: &'static [u8]) -> Self {
        debug_assert_eq!(name.last(), Some(&0));
        #[cfg(target_os = "android")]
        unsafe {
            ATrace_beginSection(name.as_ptr().cast());
        }
        Self
    }
}

#[cfg(feature = "perf")]
impl Drop for PerfTraceSection {
    fn drop(&mut self) {
        #[cfg(target_os = "android")]
        unsafe {
            ATrace_endSection();
        }
    }
}

#[cfg(feature = "perf")]
#[doc(hidden)]
pub fn perf_trace_counter(name: &'static [u8], _value: u64) {
    debug_assert_eq!(name.last(), Some(&0));
    #[cfg(target_os = "android")]
    unsafe {
        ATrace_setCounter(name.as_ptr().cast(), _value.min(i64::MAX as u64) as i64);
    }
}

const DEFAULT_TEXT_SIZE: f32 = 30.0;
#[cfg(feature = "text-input")]
const TEXT_INPUT_TEXT_SIZE: f32 = 24.0;
#[cfg(feature = "text-input")]
const TEXT_INPUT_AFFIX_SIZE: f32 = 26.0;
#[cfg(feature = "text-input")]
const TEXT_INPUT_AFFIX_GAP: f32 = 8.0;
#[cfg(feature = "text-input")]
const TEXT_INPUT_HEIGHT: f32 = 38.0;
#[cfg(feature = "text-input")]
const TEXT_INPUT_BOTTOM_PADDING: f32 = 6.0;
#[cfg(feature = "text-input")]
const TEXT_INPUT_MAX_LINES: usize = 3;
#[cfg(feature = "text-input")]
const TEXT_INPUT_CLEAR_ICON_SIZE: f32 = 24.0;
#[cfg(feature = "text-input")]
const TEXT_INPUT_CLEAR_GAP: f32 = 20.0;
#[cfg(feature = "text-input")]
const TEXT_INPUT_CLEAR_PADDING: f32 = 5.0;
const CONTROL_LINE_HEIGHT: f32 = 1.0;
const DEFAULT_ICON_SIZE: f32 = 28.0;
const BUTTON_HEIGHT: f32 = 40.0;
const BUTTON_ICON_SIZE: f32 = 30.0;
const BUTTON_ICON_GAP: f32 = 12.0;
const FIELD_LABEL_SIZE: f32 = 20.0;
const FIELD_LABEL_HEIGHT: f32 = 25.0;
const CONTENT_INSET_START: f32 = 37.0;
const WIDE_CONTENT_INSET: f32 = 20.0;
const CONTENT_TOP: f32 = 14.0;
const CONTENT_BOTTOM: f32 = 20.0;
const CONTENT_GAP: f32 = 47.0;
const SCROLL_OVERSCAN: f32 = 2.0;
/// Scrolling content at most this many screens tall is laid out whole; longer content keeps the overscan window.
const SHORT_LIST_SCREENS: f32 = 10.0;
const ACTION_BAR_HEIGHT: f32 = 56.0;
const FOOTER_COLUMN_GAP: f32 = 28.0;
const HEADER_TITLE_ICON_SIZE: f32 = 24.0;
const SWIPE_DISTANCE: f32 = 40.0;
#[cfg(any(feature = "ui-playing", feature = "video"))]
const SCRUB_SEEK_INTERVAL: Duration = Duration::from_millis(120);
#[cfg(feature = "ui-lists")]
const MEDIA_DIMMED_ALPHA: f32 = 0.96;
// Automatic scrollbars stay for a moment after scrolling stops, then fade out.
const SCROLL_BAR_HOLD: f32 = 0.9;
const SCROLL_BAR_FADE: f32 = 0.35;
const DECODED_IMAGE_CACHE_BYTES: usize = 64 * 1024 * 1024;
const DECODED_IMAGE_CACHE_ENTRIES: usize = 512;
const HEADER_HEIGHT: f32 = 50.0;
const HEADER_TEXT_SIZE: f32 = 20.0;
const HEADER_HORIZONTAL_INSET: f32 = 22.0;
const HEADER_BUTTON_SIZE: f32 = 32.0;
const HEADER_BACK_ICON_SIZE: f32 = 28.0;
const HEADER_BACK_OFFSET_X: f32 = -7.0;
const HEADER_BACK_OFFSET_Y: f32 = 11.0;
const HEADER_CONTENT_TOP: f32 = 6.0;
const NAV_HEIGHT: f32 = 70.0;
const NAV_ICON_SIZE: f32 = 52.0;
const NAV_VERTICAL_INSET: f32 = 10.0;
const TOGGLE_HEIGHT: f32 = 46.0;
const TOGGLE_ICON_SIZE: f32 = 9.8;
const TOGGLE_MASK_PADDING: f32 = 1.0 / LP3_REFERENCE_SCALE;
const TOGGLE_LINE_WIDTH: f32 = 14.5;
const TOGGLE_LINE_HEIGHT: f32 = 2.22;
const TOGGLE_START: f32 = 8.5;
const TOGGLE_LABEL_GAP: f32 = 20.0;
const SCROLL_TRACK_END: f32 = 34.0;
const SCROLL_TRACK_WIDTH: f32 = 1.0;
const SCROLL_CONTENT_INSET_END: f32 = SCROLL_TRACK_END * 2.0 - SCROLL_TRACK_WIDTH;
const SCROLL_THUMB_WIDTH: f32 = 5.0;
const SCROLL_THUMB_TOUCH_MULTIPLIER: f32 = 6.0;
const MIN_SCROLL_THUMB_FRACTION: f32 = 0.1;
const MAX_SCROLL_THUMB_FRACTION: f32 = 0.85;
const TAP_SLOP: f32 = 8.0;
/// Android's default double-tap timeout and slop, in milliseconds and layout units.
const DOUBLE_TAP_TIMEOUT: Duration = Duration::from_millis(300);
const DOUBLE_TAP_SLOP: f32 = 40.0;
const BACK_SWIPE_EDGE_WIDTH: f32 = 30.0;
const BACK_SWIPE_ACTIVATION_DISTANCE: f32 = 12.0;
const BACK_SWIPE_TRIGGER_DISTANCE: f32 = 80.0;
const BACK_SWIPE_VERTICAL_RATIO: f32 = 1.5;
const IMAGE_MAX_SCALE: f32 = 4.0;
const LP3_REFERENCE_WIDTH: f32 = 1080.0;
const LP3_REFERENCE_SCALE: f32 = 2.55;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct StateId(usize);

impl StateId {
    pub const fn new(index: usize) -> Self {
        Self(index)
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct ControllerId(usize);

impl ControllerId {
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    pub const fn index(self) -> usize {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum StateValue {
    Null,
    Number(f64),
    Bool(bool),
    String(String),
    List(Vec<StateValue>),
    Object(Vec<(String, StateValue)>),
}

impl fmt::Display for StateValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => Ok(()),
            Self::Number(value) if value.fract() == 0.0 => write!(formatter, "{value:.0}"),
            Self::Number(value) => value.fmt(formatter),
            Self::Bool(value) => value.fmt(formatter),
            Self::String(value) => value.fmt(formatter),
            Self::List(values) => write!(formatter, "{} items", values.len()),
            Self::Object(_) => formatter.write_str("object"),
        }
    }
}

/// What a control tells the app when it is used.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    id: usize,
    name: Prop,
    args: Vec<ink_protocol::Value>,
    /// The control that sends it, which can be a part of the element. Arguments can change while it is held.
    source: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceErrorKind {
    Busy,
    Unavailable,
    PermissionDenied,
    PermissionBlocked,
    LocationDisabled,
    NfcDisabled,
    Timeout,
    Protocol,
    Unexpected,
}

impl ResourceErrorKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Busy => "busy",
            Self::Unavailable => "unavailable",
            Self::PermissionDenied => "permission-denied",
            Self::PermissionBlocked => "permission-blocked",
            Self::LocationDisabled => "location-disabled",
            Self::NfcDisabled => "nfc-disabled",
            Self::Timeout => "timeout",
            Self::Protocol => "protocol",
            Self::Unexpected => "unexpected",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceError {
    kind: ResourceErrorKind,
    message: String,
    retryable: bool,
}

impl ResourceError {
    pub fn new(kind: ResourceErrorKind, message: impl Into<String>, retryable: bool) -> Self {
        Self {
            kind,
            message: message.into(),
            retryable,
        }
    }
}

/// How a completed image changed the scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageUpdate {
    Unchanged,
    /// The image is on screen and should be presented promptly.
    Visible,
    /// The image only landed in the scroll overscan; any frame can upload it.
    Offscreen,
}

impl ImageUpdate {
    pub const fn changed(self) -> bool {
        !matches!(self, Self::Unchanged)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeRequestKind {
    Action,
    Cancel,
    Image,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NativeRequest {
    id: u64,
    kind: NativeRequestKind,
    /// The kind of image to load, which names the module that does it.
    module: String,
    event: Option<Arc<Event>>,
    payload: String,
    controller: Option<ControllerId>,
}

impl NativeRequest {
    pub const fn id(&self) -> u64 {
        self.id
    }

    pub const fn kind(&self) -> NativeRequestKind {
        self.kind
    }

    pub fn module(&self) -> &str {
        if self.event.is_some() { "ink" } else { &self.module }
    }

    pub fn operation(&self) -> &str {
        match self.kind {
            NativeRequestKind::Action => "event",
            NativeRequestKind::Cancel => "",
            NativeRequestKind::Image => "image",
        }
    }

    pub fn payload(&self) -> &str {
        &self.payload
    }

    /// The message of an `ink` `event` request.
    pub fn event(&self) -> Option<ink_protocol::Value> {
        self.event.as_ref().map(|event| react::event_value(event.id, event.name, event.args.clone()))
    }

    pub const fn controller(&self) -> Option<ControllerId> {
        self.controller
    }

    pub fn timeout_ms(&self) -> u64 {
        if self.kind == NativeRequestKind::Image { 20_000 } else { 0 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextEdit {
    Update(String),
    Submit,
    Dismiss,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextInputAction {
    Return,
    #[default]
    Search,
    Done,
}

#[cfg(feature = "text-input")]
const PASSWORD_DOT: &str = "•";

/// What a field draws in place of its value, one dot for each character of a password.
#[cfg(feature = "text-input")]
fn shown_input(value: &str, mode: TextInputMode) -> std::borrow::Cow<'_, str> {
    if sets!("inputMode") && mode == TextInputMode::Password { PASSWORD_DOT.repeat(value.chars().count()).into() } else { value.into() }
}

/// What a text field takes. Hosts read it as this number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextInputMode {
    #[default]
    Text,
    Numeric,
    Plain,
    Password,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    CanvasRange { id: usize },
    Seek { id: usize, left: f32, width: f32, duration: f32 },
    ClearInput {
        state: StateId,
    },
    Event(Arc<Event>),
    FocusTextInput {
        state: StateId,
        action: TextInputAction,
    },
    Back,
}

impl Action {
    fn changes_layout(&self) -> bool {
        match self {
            Self::ClearInput { .. } | Self::FocusTextInput { .. } => true,
            Self::Event(_) | Self::Back | Self::Seek { .. } | Self::CanvasRange { .. } => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Axis {
    #[default]
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Alignment {
    Start,
    Centre,
    End,
    #[default]
    Stretch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Justification {
    #[default]
    Start,
    Centre,
    End,
    SpaceBetween,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Start,
    Centre,
    End,
    Justify,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Primary,
    Muted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mask {
    pub id: u64,
    pub art: MaskArt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MaskArt {
    Pixels { width: u16, height: u16, pixels: AssetBytes },
    /// Drawn at the size it has on screen.
    Icon(IconShape),
}

impl Mask {
    pub const fn new(id: u64, width: u16, height: u16, pixels: &'static [u8]) -> Self {
        Self { id, art: MaskArt::Pixels { width, height, pixels: AssetBytes::Static(pixels) } }
    }

    fn owned(id: u64, width: u16, height: u16, pixels: Vec<u8>) -> Self {
        Self { id, art: MaskArt::Pixels { width, height, pixels: AssetBytes::Owned(pixels.into()) } }
    }
}

/// Uninhabited in apps that show no images, which tells the compiler that no image node or
/// picture can exist, so that it drops the code which handles them.
#[cfg(feature = "image")]
pub type ImageSupport = ();
#[cfg(not(feature = "image"))]
pub type ImageSupport = std::convert::Infallible;

/// The only picture that Ink itself has is the one for an avatar without a photo.
pub type AvatarSupport = support!("avatar");

fn image_support() -> ink_error::Result<ImageSupport> {
    included(<() as Support<{ cfg!(feature = "image") }>>::VALUE)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageAsset {
    pub support: AvatarSupport,
    pub id: u64,
    pub width: u32,
    pub height: u32,
    pub encoding: ImageAssetEncoding,
    pub bytes: AssetBytes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageAssetEncoding {
    RgbaZlib,
    #[cfg(not(target_os = "android"))]
    Jpeg,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetBytes {
    Static(&'static [u8]),
    Owned(Arc<[u8]>),
}

impl AsRef<[u8]> for AssetBytes {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Static(bytes) => bytes,
            Self::Owned(bytes) => bytes,
        }
    }
}

pub trait ImageAnimation: Send {
    /// Returns the next frame once it is due. Frames are shared with the renderer without copying.
    fn advance(&mut self) -> Option<Arc<[u8]>>;
    fn finished(&self) -> bool;
}

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteImage {
    pub support: ImageSupport,
    pub id: u64,
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<[u8]>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ImageData {
    Asset(ImageAsset),
    Remote(RemoteImage),
}

impl ImageData {
    pub const fn id(&self) -> u64 {
        match self {
            Self::Asset(asset) => asset.id,
            Self::Remote(image) => image.id,
        }
    }

    pub const fn generation(&self) -> u64 {
        match self {
            Self::Asset(_) => 0,
            Self::Remote(image) => image.generation,
        }
    }

    const fn width(&self) -> u32 {
        match self {
            Self::Asset(asset) => asset.width,
            Self::Remote(image) => image.width,
        }
    }

    const fn height(&self) -> u32 {
        match self {
            Self::Asset(asset) => asset.height,
            Self::Remote(image) => image.height,
        }
    }
}

// Layout overscans scrolling content, so a laid-out marquee can still be off screen.
fn marquee_on_screen(scene: &Scene, marquee: &Marquee) -> bool {
    let Some(run) = scene.text.get(marquee.run) else { return false; };
    let mut rect = run.clip;
    if run.scrolling { rect.y += scene.scroll_origin - scene.scroll_offset; }
    let screen = Rect { x: 0.0, y: 0.0, width: scene.width as f32, height: scene.height as f32 };
    let mut visible = rect.intersection(screen);
    if let (true, Some(clip)) = (run.scrolling, scene.scroll_clip) { visible = visible.intersection(clip); }
    visible.width > 0.0 && visible.height > 0.0
}

fn visible_image(scene: &Scene, id: u64) -> bool {
    scene.images.iter().any(|run| {
        if run.image.id() != id { return false; }
        let mut rect = run.rect;
        if run.scrolling { rect.y += scene.scroll_origin - scene.scroll_offset; }
        let visible = rect.intersection(run.clip);
        visible.width > 0.0 && visible.height > 0.0
    })
}

// Overscanned images are laid out ahead of scrolling but are not yet on screen.
fn pending_image_on_screen(scene: &Scene, image: &PendingImage) -> bool {
    let mut rect = image.rect;
    if image.scrolling { rect.y += scene.scroll_origin - scene.scroll_offset; }
    let mut visible = rect.intersection(image.clip);
    if let (true, Some(clip)) = (image.scrolling, scene.scroll_clip) { visible = visible.intersection(clip); }
    visible.width > 0.0 && visible.height > 0.0
}

fn image_content_rect(image: &ImageData, mut rect: Rect, fit: ImageFit, rotation: u16) -> Rect {
    if rect.width <= 0.0 || rect.height <= 0.0 || image.height() == 0 {
        return rect;
    }
    let image_aspect = if rotation == 90 || rotation == 270 {
        image.height() as f32 / image.width() as f32
    } else { image.width() as f32 / image.height() as f32 };
    let rect_aspect = rect.width / rect.height;
    match fit {
        ImageFit::Cover if image_aspect > rect_aspect => {
            let width = rect.height * image_aspect;
            rect.x += (rect.width - width) / 2.0;
            rect.width = width;
            rect
        }
        ImageFit::Cover => {
            let height = rect.width / image_aspect;
            rect.y += (rect.height - height) / 2.0;
            rect.height = height;
            rect
        }
        ImageFit::Contain if image_aspect > rect_aspect => {
            let height = rect.width / image_aspect;
            rect.y += (rect.height - height) / 2.0;
            rect.height = height;
            rect
        }
        ImageFit::Contain => {
            let width = rect.height * image_aspect;
            rect.x += (rect.width - width) / 2.0;
            rect.width = width;
            rect
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ImageSource {
    Asset(ImageAsset),
    Native(String, String),
}

impl ImageAsset {
    pub const fn new(support: AvatarSupport, id: u64, width: u32, height: u32, compressed_pixels: &'static [u8]) -> Self {
        Self {
            support,
            id,
            width,
            height,
            encoding: ImageAssetEncoding::RgbaZlib,
            bytes: AssetBytes::Static(compressed_pixels),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ImageFit {
    #[default]
    Cover,
    Contain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraPreviewKind {
    Photo,
    Scanner,
}

#[derive(Clone, Debug)]
pub struct Node {
    identity: NodeIdentity,
    /// Shared, so that keeping a subtree to compare with the next layout copies nothing.
    kind: std::sync::Arc<NodeKind>,
}

impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        // What an update left alone is the very same content.
        self.identity == other.identity && (std::sync::Arc::ptr_eq(&self.kind, &other.kind) || self.kind == other.kind)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct NodeIdentity(usize);

/// How a progress bar draws.
#[cfg(any(feature = "ui-playing", feature = "video"))]
#[derive(Clone, Debug, PartialEq)]
enum ProgressStyle {
    /// The bar alone.
    Bar,
    /// The bar with elapsed and total times.
    Times,
    /// The bar with fixed start and end labels.
    #[cfg_attr(not(feature = "ui-playing"), allow(dead_code))]
    Labels(Box<[String; 2]>),
    /// Nothing, keeping the space of a labelled bar so nearby controls stay in place.
    #[cfg_attr(not(feature = "ui-playing"), allow(dead_code))]
    Space,
}

#[derive(Debug, PartialEq)]
enum NodeKind {
    #[cfg(feature = "ui-canvas")]
    Canvas { width: f32, height: f32, drawings: Vec<canvas::Drawing> },
    #[cfg(feature = "ui-lists")]
    MediaGridRow { children: Vec<Node> },
    #[cfg(feature = "ui-lists")]
    MediaCell { support: ImageSupport, source: ImageSource, selected: bool, dimmed: bool, video: bool, check: Mask, play: Mask, action: Option<Action>, long_action: Option<Action> },
    #[cfg(feature = "ui-messages")]
    Message { children: Vec<Node>, outgoing: bool },
    #[cfg(feature = "ui-messages")]
    MessageQuote { children: Vec<Node> },
    LinkPreview { support: support!("link-preview"), children: Vec<Node> },
    #[cfg(feature = "ui-messages")]
    ConversationComposer { children: Vec<Node> },
    #[cfg(any(feature = "ui-playing", feature = "video"))]
    PlayingLayout { children: Vec<Node>, centred: bool, hide_controls: bool, bleed: bool },
    Pressable { children: Vec<Node>, action: Option<Action>, long_action: Option<Action>, selected: bool, haptic: bool, gestures: Gestures },
    #[cfg(feature = "ui-playing")]
    PlayingTransport { children: Vec<Node>, loading: bool },
    #[cfg(feature = "ui-playing")]
    PlayingLabel { text: String, size: f32 },
    RowTitle { support: support!("row"), children: Vec<Node>, text: String, size: f32, max_lines: Option<u32> },
    #[cfg(any(feature = "ui-playing", feature = "video"))]
    PlayingProgress { position: f32, duration: f32, playing: bool, seek: bool, style: ProgressStyle, clock: Option<u64>, speed: f32 },
    PitchIndicator { support: support!("pitch"), cents: Option<f32> },
    CaptureReadout { support: support!("capture"), controller: u64, kind: CaptureKind },
    Row {
        support: support!("row"),
        children: Vec<Node>,
        has_image: bool,
        selected: bool,
        action: Option<Action>,
        long_action: Option<Action>,
    },
    #[cfg(feature = "ui-lists")]
    ReactList {
        children: Vec<Node>,
        start: usize,
        rows: list::ListRows,
        revision: u64,
        gap: f32,
        follow_end: bool,
    },
    Screen(Box<ScreenNode>),
    Stack {
        children: Vec<Node>,
        axis: Axis,
        gap: Option<f32>,
        align: Alignment,
        justify: Justification,
    },
    Text {
        links: Vec<(std::ops::Range<usize>, Action)>,
        width: Option<f32>,
        text: SmolStr,
        font_size: Option<f32>,
        align: TextAlign,
        max_lines: Option<u32>,
        style: TextStyle,
        strikethrough: bool,
        /// Line height in multiples of the font size. `None` keeps Ink's default.
        line_height: Option<f32>,
        /// Show one line that scrolls when it does not fit, instead of wrapping.
        scroll: bool,
    },
    #[cfg(feature = "text-input")]
    TextInput {
        placeholder: String,
        state: StateId,
        action: TextInputAction,
        auto_focus: bool,
        mode: TextInputMode,
        prefix: String,
        suffix: String,
        clear: Mask,
    },
    Button {
        label: String,
        icon: Option<Mask>,
        underline: bool,
        action: Option<Action>,
        long_action: Option<Action>,
    },
    Field {
        support: support!("field"),
        label: String,
        value: String,
        action: Option<Action>,
        disabled: bool,
    },
    Icon {
        mask: Mask,
        size: f32,
        tone: Tone,
        bounds: Option<Rect>,
    },
    Image {
        support: ImageSupport,
        press: Option<Action>,
        /// A play triangle over a video poster, matching the native paused-video icon.
        play_icon: bool,
        /// A video drawn over the image once it has a frame, such as over its poster.
        video: Option<ControllerId>,
        /// Whether a next and a previous item exist, for swipeable images.
        swipe: Option<(bool, bool)>,
        avatar: Option<bool>,
        rotation: Option<u16>,
        background: Option<Colour>,
        crop: Option<ImageCrop>,
        crop_events: bool,
        horizontal_guides: Vec<f32>,
        overlay: Option<(ImageSource, Rect)>,
        looping: bool,
        source: ImageSource,
        preload: Vec<ImageSource>,
        retain_while_loading: bool,
        fallback: Option<ImageAsset>,
        bleed: bool,
        fill_width: bool,
        zoomable: bool,
        width: f32,
        height: f32,
        fit: ImageFit,
    },
    #[cfg(feature = "camera")]
    CameraPreview {
        controller: ControllerId,
        kind: CameraPreviewKind,
    },
    #[cfg(feature = "video")]
    VideoView { controller: Option<ControllerId>, loading: bool },
    #[cfg(feature = "maps")]
    MapView {
        controller: ControllerId,
    },
    Toggle {
        support: support!("toggle"),
        label: String,
        subtitle: Option<String>,
        value: bool,
        action: Option<Action>,
        off: Mask,
        on: Mask,
    },
    Tabs {
        support: support!("tabs"),
        value: usize,
        tabs: Vec<Tab>,
    },
}

#[derive(Debug, PartialEq)]
struct ScreenNode {
    children: Vec<Node>,
    overlay: Vec<Node>,
    title: Option<String>,
    background: Option<Colour>,
    centred: bool,
    /// Large actions along the bottom.
    footer: Vec<(String, Option<Action>)>,
    pinned_header: bool,
    /// The space below a pinned header, in units; Ink's content gap when unset.
    header_gap: Option<f32>,
    /// The space between the screen's children, in units; Ink's content gap when unset.
    gap: Option<f32>,
    pinned_footer: bool,
    /// Whether Back can leave the screen.
    back: bool,
    wide: bool,
    bottom_inset: bool,
    left_action: Option<(Mask, Action)>,
    right_action: Option<(Mask, Action)>,
    media_picker: bool,
    auto_scroll_bar: bool,
    action_bar: Vec<Option<ActionBarItem>>,
    immersive: bool,
    /// A pressable title, with an icon after it such as a chevron.
    title_action: Option<(Option<Mask>, Action)>,
    /// Content fills the screen, with the header and action bar drawn over it.
    overlay_bars: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ActionBarItem {
    icon: Option<Mask>,
    label: Option<String>,
    action: Option<Action>,
}

impl Node {
    /// The content of a node which is still being built.
    fn kind_mut(&mut self) -> &mut NodeKind {
        std::sync::Arc::get_mut(&mut self.kind).expect("a node is built before it is shared")
    }

    pub fn screen(children: Vec<Self>, title: Option<String>, centred: bool) -> Self {
        Self {
            identity: NodeIdentity(0),
            kind: NodeKind::Screen(Box::new(ScreenNode {
                children,
                overlay: Vec::new(),
                title,
                background: None,
                centred,
                footer: Vec::new(),
                pinned_header: false,
                header_gap: None,
                gap: None,
                pinned_footer: false,
                back: true,
                wide: false,
                bottom_inset: true,
                left_action: None,
                right_action: None,
                media_picker: false,
                auto_scroll_bar: false,
                action_bar: Vec::new(),
                immersive: false,
                title_action: None,
                overlay_bars: false,
            })).into(),
        }
    }

    pub fn stack(
        children: Vec<Self>,
        axis: Axis,
        gap: Option<f32>,
        align: Alignment,
        justify: Justification,
    ) -> Self {
        Self {
            identity: NodeIdentity(0),
            kind: NodeKind::Stack {
                children,
                axis,
                gap,
                align,
                justify,
            }.into(),
        }
    }

    pub fn text(
        text: SmolStr,
        font_size: Option<f32>,
        align: TextAlign,
        max_lines: Option<u32>,
        style: TextStyle,
    ) -> Self {
        Self {
            identity: NodeIdentity(0),
            kind: NodeKind::Text {
                links: Vec::new(),
                width: None,
                text,
                font_size,
                align,
                max_lines,
                style,
                strikethrough: false,
                line_height: None,
                scroll: false,
            }.into(),
        }
    }

    #[cfg(feature = "text-input")]
    pub fn text_input(
        placeholder: impl Into<String>,
        state: StateId,
        action: TextInputAction,
        auto_focus: bool,
        mode: TextInputMode,
        prefix: String,
        suffix: String,
        clear: Mask,
    ) -> Self {
        Self {
            identity: NodeIdentity(0),
            kind: NodeKind::TextInput {
                placeholder: placeholder.into(),
                state,
                action,
                auto_focus,
                mode,
                prefix,
                suffix,
                clear,
            }.into(),
        }
    }

    pub fn button(
        label: String,
        icon: Option<Mask>,
        underline: bool,
        action: Option<Action>,
    ) -> Self {
        Self {
            identity: NodeIdentity(0),
            kind: NodeKind::Button {
                label,
                icon,
                underline,
                action,
                long_action: None,
            }.into(),
        }
    }

    fn field(support: support!("field"), label: impl Into<String>, value: String, action: Option<Action>) -> Self {
        Self {
            identity: NodeIdentity(0),
            kind: NodeKind::Field {
                support,
                label: label.into(),
                value,
                action,
                disabled: false,
            }.into(),
        }
    }

    pub fn icon(mask: Mask, size: f32, tone: Tone) -> Self {
        Self {
            identity: NodeIdentity(0),
            kind: NodeKind::Icon { mask, size, tone, bounds: None }.into(),
        }
    }

    fn image(
        support: ImageSupport,
        source: ImageSource,
        fallback: Option<ImageAsset>,
        bleed: bool,
        zoomable: bool,
        width: f32,
        height: f32,
        fit: ImageFit,
    ) -> Self {
        Self {
            identity: NodeIdentity(0),
            kind: NodeKind::Image {
                support,
                press: None,
                play_icon: false,
                video: None,
                swipe: None,
                avatar: None,
                rotation: None,
                background: None,
                crop: None,
                crop_events: false,
                horizontal_guides: Vec::new(),
                overlay: None,
                looping: false,
                preload: Vec::new(),
                retain_while_loading: false,
                source,
                fallback,
                bleed,
                fill_width: false,
                zoomable,
                width,
                height,
                fit,
            }.into(),
        }
    }

    #[cfg(feature = "camera")]
    pub fn camera_preview(controller: ControllerId, kind: CameraPreviewKind) -> Self {
        Self {
            identity: NodeIdentity(0),
            kind: NodeKind::CameraPreview { controller, kind }.into(),
        }
    }

    #[cfg(feature = "maps")]
    pub fn map_view(controller: ControllerId) -> Self {
        Self {
            identity: NodeIdentity(0),
            kind: NodeKind::MapView { controller }.into(),
        }
    }

    fn tabs_with_value(support: support!("tabs"), value: usize, tabs: Vec<Tab>) -> Self {
        Self {
            identity: NodeIdentity(0),
            kind: NodeKind::Tabs { support, value, tabs }.into(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Tab {
    icon: Mask,
    action: Action,
    screen: Node,
}

impl Tab {
    pub const fn new(icon: Mask, action: Action, screen: Node) -> Self {
        Self {
            icon,
            action,
            screen,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.width && y >= self.y && y <= self.y + self.height
    }

    fn intersection(self, other: Self) -> Self {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        Self {
            x: left,
            y: top,
            width: (right - left).max(0.0),
            height: (bottom - top).max(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colour {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub alpha: f32,
}

impl Colour {
    pub const BLACK: Self = Self::rgb(0.0, 0.0, 0.0);
    pub const WHITE: Self = Self::rgb(1.0, 1.0, 1.0);
    pub const MUTED: Self = Self::rgb(64.0 / 255.0, 64.0 / 255.0, 64.0 / 255.0);

    fn to_linear(self) -> Self {
        let channel = |value: f32| if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        };
        Self { red: channel(self.red), green: channel(self.green), blue: channel(self.blue), ..self }
    }

    pub const fn rgb(red: f32, green: f32, blue: f32) -> Self {
        Self {
            red,
            green,
            blue,
            alpha: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quad {
    pub rect: Rect,
    pub clip: Rect,
    pub colour: Colour,
    pub scrolling: bool,
}

/// A straight stroke with round ends; consecutive lines form a path.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub width: f32,
    pub clip: Rect,
    pub colour: Colour,
    pub scrolling: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub text: SmolStr,
    pub rect: Rect,
    pub clip: Rect,
    pub font_size: f32,
    pub colour: Colour,
    pub align: TextAlign,
    pub style: TextStyle,
    pub scrolling: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaskRun {
    pub mask: Mask,
    pub rect: Rect,
    pub clip: Rect,
    pub colour: Colour,
    pub scrolling: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImageRun {
    pub avatar: Option<bool>,
    pub image: ImageData,
    pub zoom_id: Option<usize>,
    pub rect: Rect,
    pub clip: Rect,
    pub fit: ImageFit,
    pub scrolling: bool,
    pub transform: ImageTransform,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageTransform {
    pub rotation: u16,
    pub scale: f32,
    pub translation_x: f32,
    pub translation_y: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageCrop {
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
}

impl Default for ImageTransform {
    fn default() -> Self {
        Self {
            rotation: 0,
            scale: 1.0,
            translation_x: 0.0,
            translation_y: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollBar {
    pub track: Rect,
    pub thumb_width: f32,
}

impl ScrollBar {
    pub fn thumb_rect(self, scroll_offset: f32, scroll_max: f32) -> Rect {
        let content_height = self.track.height + scroll_max;
        let visible_fraction = self.track.height / content_height;
        let height = self.track.height
            * visible_fraction.clamp(MIN_SCROLL_THUMB_FRACTION, MAX_SCROLL_THUMB_FRACTION);
        let travel = self.track.height - height;
        let fraction = (scroll_offset / scroll_max).clamp(0.0, 1.0);

        Rect {
            x: self.track.x - (self.thumb_width - self.track.width) / 2.0,
            y: self.track.y + fraction * travel,
            width: self.thumb_width,
            height,
        }
    }

    fn contains_touch(self, x: f32, y: f32) -> bool {
        let touch_width = self.thumb_width * SCROLL_THUMB_TOUCH_MULTIPLIER;
        Rect {
            x: self.track.x - (touch_width - self.track.width) / 2.0,
            width: touch_width,
            ..self.track
        }
        .contains(x, y)
    }

    fn scroll_offset_for_thumb_top(self, thumb_top: f32, scroll_max: f32) -> f32 {
        let thumb = self.thumb_rect(0.0, scroll_max);
        let travel = self.track.height - thumb.height;
        ((thumb_top - self.track.y) / travel).clamp(0.0, 1.0) * scroll_max
    }

    fn scroll_offset_for_track_tap(self, y: f32, scroll_max: f32) -> f32 {
        let thumb = self.thumb_rect(0.0, scroll_max);
        self.scroll_offset_for_thumb_top(y - thumb.height / 2.0, scroll_max)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraPortal {
    pub controller: ControllerId,
    pub kind: CameraPreviewKind,
    pub rect: Rect,
    pub clip: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapPortal {
    pub controller: ControllerId,
    pub rect: Rect,
    /// The visible part of `rect`, such as between overlaid bars.
    pub clip: Rect,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub light: bool,
    pub revision: u64,
    pub image_revision: u64,
    pub width: u32,
    pub height: u32,
    pub quads: Vec<Quad>,
    pub lines: Vec<Line>,
    pub text: Vec<TextRun>,
    pub masks: Vec<MaskRun>,
    pub images: Vec<ImageRun>,
    pub preloaded_images: Vec<ImageData>,
    pub camera_portal: Option<CameraPortal>,
    pub map_portal: Option<MapPortal>,
    pub video_portal: Option<MapPortal>,
    pub scroll_origin: f32,
    pub scroll_offset: f32,
    pub scroll_max: f32,
    pub scroll_clip: Option<Rect>,
    pub scroll_bar: Option<ScrollBar>,
    /// Opacity of the scrollbar; automatic scrollbars fade out while idle.
    pub scroll_bar_alpha: f32,
}

impl Scene {
    pub fn colour(&self, colour: Colour) -> Colour {
        if self.light {
            invert_colour(colour)
        } else {
            colour
        }
    }
}

#[derive(Clone, Debug)]
struct HitRegion {
    rect: Rect,
    action: Action,
    long_action: Option<Action>,
    #[cfg(feature = "ui-canvas")]
    drag_group: Option<NodeIdentity>,
    #[cfg(feature = "ui-canvas")]
    drag_action: Option<Action>,
    #[cfg(feature = "ui-canvas")]
    drag_start: Option<Action>,
    #[cfg(feature = "ui-canvas")]
    drag_end: Option<Action>,
    /// A second tap within the double-tap timeout applies this instead of `action`.
    double_action: Option<Action>,
    scrolling: bool,
    preserve_input: bool,
    haptic: bool,
    /// Kept apart from `haptic`, which a long-press-only node clears for its synthetic tap.
    long_haptic: bool,
    /// False for a long-press-only node, whose tap does nothing; a mouse cursor ignores it.
    taps: bool,
    target: PressTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PressTarget {
    node: NodeIdentity,
    role: PressRole,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PressRole {
    CanvasRange,
    Event(Prop),
    Seek,
    Focus,
    Clear,
    Back,
}

#[cfg(feature = "text-input")]
#[derive(Clone, Copy, Debug)]
struct TextInputLayout {
    node: NodeIdentity,
    state: StateId,
    action: TextInputAction,
    mode: TextInputMode,
    text_run: usize,
    hit_rect: Rect,
    rect: Rect,
    text_rect: Rect,
    scroll_offset: f32,
    scroll_max: f32,
    scrolling: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerOutcome {
    /// The native scene changed; dispatching a callback alone does not redraw it.
    pub changed: bool,
    pub activated: bool,
    pub haptic: bool,
    pub captured: bool,
}

impl PointerOutcome {
    const fn changed(changed: bool) -> Self {
        Self {
            changed,
            activated: false,
            haptic: false,
            captured: false,
        }
    }

    const fn activated(changed: bool) -> Self {
        Self {
            changed,
            activated: changed,
            haptic: changed,
            captured: false,
        }
    }

    const fn captured(mut self) -> Self {
        self.captured = true;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EdgeBackState {
    Pending,
    Claimed,
}

#[derive(Clone, Copy, Debug)]
struct SwipePointer {
    region: SwipeRegion,
    start_x: f32,
    start_y: f32,
    vertical: bool,
}

#[cfg(any(feature = "ui-playing", feature = "video"))]
#[derive(Clone, Copy, Debug)]
struct ScrubPointer {
    progress: NodeIdentity,
    left: f32,
    width: f32,
    duration: f32,
    emitted: Option<Instant>,
}

/// A progress bar being dragged. It shows the dragged position until playback reports the seek.
#[cfg(any(feature = "ui-playing", feature = "video"))]
#[derive(Clone, Copy, Debug)]
struct Scrub {
    progress: NodeIdentity,
    position: f32,
    released: bool,
}

/// Double-tap and swipe handlers shared by pressable components.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Gestures {
    pub(crate) double_action: Option<Action>,
    /// The host node that receives `onSwipe`.
    pub(crate) swipe: Option<NodeIdentity>,
}

#[derive(Clone, Copy, Debug)]
struct SwipeRegion {
    _support: support!("gestures"),
    node: NodeIdentity,
    rect: Rect,
    directions: SwipeDirections,
    /// Images name horizontal swipes `next` and `previous`; other targets use the direction.
    image: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SwipeDirections {
    left: bool,
    right: bool,
    up: bool,
    down: bool,
}

impl SwipeDirections {
    const ALL: Self = Self { left: true, right: true, up: true, down: true };
}

#[derive(Clone, Copy, Debug)]
struct EdgeBackPointer {
    target: Option<PressTarget>,
    start_x: f32,
    start_y: f32,
    start_offset: f32,
    state: EdgeBackState,
}

#[derive(Clone, Copy, Debug)]
struct ContentPointer {
    target: Option<PressTarget>,
    start_x: f32,
    start_y: f32,
    start_offset: f32,
    dragging: bool,
    cancelled: bool,
}

#[cfg(feature = "text-input")]
#[derive(Clone, Copy, Debug)]
struct TextInputPointer {
    input: TextInputLayout,
    start_x: f32,
    start_y: f32,
    content_offset: f32,
    dragging: bool,
}

#[derive(Clone, Copy, Debug)]
struct ImagePanPointer {
    image: NodeIdentity,
    start_x: f32,
    start_y: f32,
    translation_x: f32,
    translation_y: f32,
}

#[derive(Clone, Copy, Debug)]
enum Pointer {
    #[cfg(feature = "ui-canvas")]
    CanvasRange(canvas::RangePointer),
    #[cfg(feature = "ui-canvas")]
    CanvasDrag { group: NodeIdentity, previous: (f32, f32), target: Option<PressTarget> },
    Content(ContentPointer),
    #[cfg(feature = "text-input")]
    TextInput(TextInputPointer),
    ImagePan(ImagePanPointer),
    Swipe(SwipePointer),
    #[cfg(any(feature = "ui-playing", feature = "video"))]
    Scrub(ScrubPointer),
    ScrollThumb {
        grab_offset: f32,
    },
    ScrollTrack {
        start_x: f32,
        start_y: f32,
        cancelled: bool,
    },
    EdgeBack(EdgeBackPointer),
}

#[derive(Clone, Copy, Debug)]
struct ImageZoomState {
    _support: support!("image-zoom"),
    viewport: Rect,
    content: Rect,
    scrolling: bool,
    transform: ImageTransform,
    crop: Option<ImageCrop>,
    crop_events: bool,
}

#[derive(Clone, Copy, Debug)]
struct ImagePinch {
    image: NodeIdentity,
    focus_x: f32,
    focus_y: f32,
}

#[derive(Clone)]
struct PendingRequest {
    request: NativeRequest,
    owner: RequestOwner,
}

#[derive(Clone)]
enum RequestOwner {
    Action,
    Image(RemoteImageKey),
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
struct RemoteImageKey {
    support: ImageSupport,
    looping: bool,
    module: String,
    url: String,
    width: u32,
    height: u32,
    fit: ImageFit,
}

#[derive(Clone)]
enum RemoteImageState {
    Loading { request_id: u64 },
    Ready { image: RemoteImage, last_used: u64 },
    Failed,
}

#[derive(Clone)]
struct PendingImage {
    avatar: Option<bool>,
    key: RemoteImageKey,
    index: usize,
    rect: Rect,
    clip: Rect,
    fit: ImageFit,
    scrolling: bool,
    needs_layout: bool,
    /// The image keeps its previous source on screen while this one loads.
    retained: bool,
}

#[derive(Clone)]
enum QueuedRequest {
    Start(PendingRequest),
    Cancel(NativeRequest),
}

#[cfg(feature = "perf")]
#[derive(Clone, Copy, Debug, Default)]
pub struct CorePerfMetrics {
    pub measure_ns: u64,
    pub relayout_ns: u64,
    pub nodes_measured: u32,
    pub full_rebuilds: u32,
    pub incremental_rebuilds: u32,
}

#[derive(Clone)]
struct Marquee {
    text: String,
    started: Instant,
    run: usize,
    x: f32,
    distance: f32,
    speed: f32,
    visible: bool,
}

impl Marquee {
    /// Seconds that the text rests at its start before every round.
    const REST: f32 = 1.25;

    /// Seconds since this round began.
    fn elapsed(&self) -> f32 {
        self.started.elapsed().as_secs_f32() % (Self::REST + self.distance / self.speed)
    }
}

fn playback_time(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(any(feature = "ui-playing", feature = "video"))]
#[derive(Clone)]
struct PlaybackClock {
    position: f32,
    duration: f32,
    playing: bool,
    speed: f32,
    started: Instant,
}

#[cfg(any(feature = "ui-playing", feature = "video", feature = "ui-canvas"))]
#[derive(Clone)]
struct PlaybackProgress {
    clock: Option<u64>,
    speed: f32,
    position: f32,
    duration: f32,
    playing: bool,
    looping: bool,
    started: Instant,
    quad: usize,
    width: f32,
    visible: bool,
    elapsed_label: Option<(usize, u64)>,
}

#[cfg(any(feature = "ui-playing", feature = "video", feature = "ui-canvas"))]
impl PlaybackProgress {
    fn current(&self) -> f32 {
        let elapsed = if self.playing { self.started.elapsed().as_secs_f32() * self.speed } else { 0.0 };
        let position = self.position + elapsed;
        if self.looping && self.playing && self.duration > 0.0 {
            position.rem_euclid(self.duration)
        } else {
            position.min(self.duration)
        }
    }

    fn animating(&self) -> bool {
        self.visible && self.playing && self.duration > 0.0
            && (self.looping || self.current() < self.duration)
    }

    /// Time until the bar's last whole pixel, the elapsed label or the loop point next changes.
    fn next_change(&self, left: f32) -> Duration {
        let current = self.current();
        let mut media = self.duration - current;
        if self.elapsed_label.is_some() {
            media = media.min(current.max(0.0).floor() + 1.0 - current);
        }
        if self.width > 0.0 {
            let right = left + self.width * (current / self.duration).clamp(0.0, 1.0);
            media = media.min((right.floor() + 1.0 - right) * self.duration / self.width);
        }
        // Land just past the boundary so the frame sees the change.
        Duration::from_secs_f32(media.max(0.0) / self.speed) + Duration::from_millis(1)
    }
}

/// Clock corrections larger than this, in seconds, are seeks that should draw at once.
#[cfg(any(feature = "ui-playing", feature = "video"))]
const PLAYBACK_CLOCK_JUMP: f32 = 0.25;

pub struct Engine {
    root: Node,
    reuse: reuse::Reuse,
    marquees: ink_protocol::SmallMap<NodeIdentity, Marquee>,
    #[cfg(any(feature = "ui-playing", feature = "video", feature = "ui-canvas"))]
    playback_progress: ink_protocol::SmallMap<NodeIdentity, PlaybackProgress>,
    #[cfg(any(feature = "ui-playing", feature = "video"))]
    playback_clocks: ink_protocol::SmallMap<u64, PlaybackClock>,
    capture_readings: capture::CaptureReadings,
    state: Vec<StateValue>,
    viewport: Viewport,
    keyboard_inset: u32,
    display_cutouts: Vec<Rect>,
    native_editor_state: Option<StateId>,
    #[cfg(feature = "text-input")]
    native_editor_lines: Option<(StateId, String, usize)>,
    scene: Scene,
    fixed_text_runs: ink_protocol::hash_map::FxHashMap<NodeIdentity, FixedTextRun>,
    #[cfg(feature = "ui-lists")]
    react_list_positions: ink_protocol::SmallMap<usize, f32>,
    #[cfg(feature = "ui-lists")]
    list_metrics: ink_protocol::SmallMap<usize, list::ListMetrics>,
    hit_regions: Vec<HitRegion>,
    #[cfg(feature = "text-input")]
    text_inputs: Vec<TextInputLayout>,
    #[cfg(feature = "text-input")]
    text_input_scroll_offsets: ink_protocol::SmallMap<StateId, f32>,
    clip: Rect,
    scrolling: bool,
    scroll_origin: f32,
    scroll_offset: f32,
    scroll_max: f32,
    pointers: ink_protocol::SmallMap<i32, Pointer>,
    gesture_owner: Option<i32>,
    layout_owner: NodeIdentity,
    focused_input: Option<StateId>,
    focused_input_action: TextInputAction,
    focused_input_cursor: usize,
    auto_focus_node: Option<NodeIdentity>,
    queued_requests: VecDeque<QueuedRequest>,
    in_flight_requests: ink_protocol::SmallMap<u64, PendingRequest>,
    remote_images: ink_protocol::SmallMap<RemoteImageKey, RemoteImageState>,
    #[cfg(feature = "ui-lists")]
    media_previews: ink_protocol::SmallMap<String, RemoteImage>,
    swipe_regions: Vec<SwipeRegion>,
    /// The last tap on a region that accepts double taps: its target, time and position.
    last_tap: Option<(PressTarget, Instant, f32, f32)>,
    play_masks: ink_protocol::SmallMap<u16, Mask>,
    #[cfg(any(feature = "ui-playing", feature = "video"))]
    scrub: Option<Scrub>,
    auto_scroll_bar: bool,
    scroll_activity: Option<Instant>,
    image_animations: ink_protocol::SmallMap<RemoteImageKey, Box<dyn ImageAnimation>>,
    pending_images: Vec<PendingImage>,
    preloaded_images: ink_protocol::SmallSet<RemoteImageKey>,
    retained_images: ink_protocol::SmallMap<NodeIdentity, ImageData>,
    visible_retained_images: ink_protocol::SmallSet<NodeIdentity>,
    visible_images: ink_protocol::SmallSet<RemoteImageKey>,
    blocking_images: ink_protocol::SmallSet<RemoteImageKey>,
    image_screens: ink_protocol::SmallMap<NodeIdentity, Option<Instant>>,
    /// The last retained image each screen waited for, so a slow one is waited for only once.
    screen_retained_waits: ink_protocol::SmallMap<NodeIdentity, RemoteImageKey>,
    visible_image_screens: ink_protocol::SmallSet<NodeIdentity>,
    image_zooms: ink_protocol::SmallMap<NodeIdentity, ImageZoomState>,
    #[cfg(feature = "ui-canvas")]
    canvas_ranges: ink_protocol::SmallMap<NodeIdentity, canvas::RangeState>,
    visible_zoom_images: ink_protocol::SmallSet<NodeIdentity>,
    image_pinch: Option<ImagePinch>,
    last_native_request: Option<NativeRequest>,
    next_request_id: u64,
    next_image_generation: u64,
    back_icon: Option<Mask>,
    navigation_handler: Option<(Mask, Arc<Event>)>,
    /// The visible screen has no Back.
    back_blocked: bool,
    font: &'static ink_font::Font<'static>,
    wrapped_text: ink_protocol::hash_map::HashMap<TextWrapKey, (WrappedLines, bool), ahash::RandomState>,
    #[cfg(feature = "perf")]
    perf: CorePerfMetrics,
    #[cfg(feature = "perf")]
    measure_depth: u32,
}

#[derive(Clone)]
struct FixedTextRun {
    run: usize,
    width: f32,
    font_size: Option<f32>,
    align: TextAlign,
    style: TextStyle,
    line_height: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Viewport {
    width: u32,
    height: u32,
    scale: f32,
}

impl Engine {
    pub fn reset_session(&mut self) {
        let viewport = self.viewport;
        let display_cutouts = self.display_cutouts.clone();
        let light = self.scene.light;
        let revision = self.scene.revision.wrapping_add(1);
        let requests = self.next_request_id;
        let images = self.next_image_generation;
        *self = Self::new();
        self.viewport = viewport;
        self.display_cutouts = display_cutouts;
        self.scene.light = light;
        self.scene.revision = revision;
        self.next_request_id = requests;
        self.next_image_generation = images;
        self.rebuild_viewport();
    }

    pub fn new() -> Self {
        Self {
            root: Node::screen(vec![], None, false),
            reuse: reuse::Reuse::default(),
            state: Vec::new(),
            viewport: Viewport::default(),
            keyboard_inset: 0,
            display_cutouts: Vec::new(),
            native_editor_state: None,
            #[cfg(feature = "text-input")]
            native_editor_lines: None,
            scene: Scene::default(),
            fixed_text_runs: ink_protocol::hash_map::FxHashMap::default(),
            #[cfg(feature = "ui-lists")]
            react_list_positions: Default::default(),
            #[cfg(feature = "ui-lists")]
            list_metrics: Default::default(),
            hit_regions: Vec::new(),
            #[cfg(feature = "text-input")]
            text_inputs: Vec::new(),
            #[cfg(feature = "text-input")]
            text_input_scroll_offsets: Default::default(),
            clip: Rect::default(),
            scrolling: false,
            scroll_origin: 0.0,
            scroll_offset: 0.0,
            scroll_max: 0.0,
            pointers: Default::default(),
            gesture_owner: None,
            layout_owner: NodeIdentity(0),
            focused_input: None,
            focused_input_action: TextInputAction::default(),
            focused_input_cursor: 0,
            auto_focus_node: None,
            queued_requests: VecDeque::new(),
            in_flight_requests: Default::default(),
            remote_images: Default::default(),
            #[cfg(feature = "ui-lists")]
            media_previews: Default::default(),
            swipe_regions: Vec::new(),
            last_tap: None,
            play_masks: Default::default(),
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            scrub: None,
            auto_scroll_bar: false,
            scroll_activity: None,
            image_animations: Default::default(),
            pending_images: Vec::new(),
            preloaded_images: Default::default(),
            retained_images: Default::default(),
            visible_retained_images: Default::default(),
            visible_images: Default::default(),
            blocking_images: Default::default(),
            image_screens: Default::default(),
            screen_retained_waits: Default::default(),
            visible_image_screens: Default::default(),
            marquees: Default::default(),
            #[cfg(any(feature = "ui-playing", feature = "video", feature = "ui-canvas"))]
            playback_progress: Default::default(),
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            playback_clocks: Default::default(),
            capture_readings: capture::CaptureReadings::default(),
            image_zooms: Default::default(),
    #[cfg(feature = "ui-canvas")]
    canvas_ranges: Default::default(),
            visible_zoom_images: Default::default(),
            image_pinch: None,
            last_native_request: None,
            next_request_id: 1,
            next_image_generation: 1,
            back_icon: None,
            navigation_handler: None,
            back_blocked: false,
            font: primary_font(FontWeight::Regular).1,
            wrapped_text: Default::default(),
            #[cfg(feature = "perf")]
            perf: CorePerfMetrics::default(),
            #[cfg(feature = "perf")]
            measure_depth: 0,
        }
    }

    pub fn take_native_request(&mut self) -> Option<NativeRequest> {
        let request = match self.queued_requests.pop_front()? {
            QueuedRequest::Start(pending) => {
                let request = pending.request.clone();
                self.in_flight_requests.insert(request.id, pending);
                request
            }
            QueuedRequest::Cancel(request) => request,
        };
        self.last_native_request = Some(request.clone());
        Some(request)
    }

    #[cfg(feature = "perf")]
    pub fn take_perf_metrics(&mut self) -> CorePerfMetrics {
        std::mem::take(&mut self.perf)
    }

    pub fn native_request(&self, id: u64) -> Option<&NativeRequest> {
        self.last_native_request
            .as_ref()
            .filter(|request| request.id == id)
    }

    pub fn screen_images_ready(&self) -> bool {
        self.image_wait_remaining_ms() == 0
    }

    pub fn image_wait_remaining_ms(&self) -> u64 {
        if !self.blocking_images.iter().any(|key| {
            matches!(self.remote_images.get(key), Some(RemoteImageState::Loading { .. }))
        }) { return 0; }
        self.image_screens.values().flatten()
            .map(|started| 1000_u64.saturating_sub(started.elapsed().as_millis() as u64))
            .max().unwrap_or(0)
    }

    pub fn camera_review_ready(&self) -> bool {
        !self.visible_images.iter().any(|key| {
            key.module == "camera"
                && key.url.starts_with("ink-camera-review://")
                && matches!(
                    self.remote_images.get(key),
                    Some(RemoteImageState::Loading { .. })
                )
        })
    }

    /// The media library URL of an image request, for requests that produce media thumbnails.
    pub fn media_request_url(&self, request_id: u64) -> Option<&str> {
        let RequestOwner::Image(key) = &self.in_flight_requests.get(&request_id)?.owner else { return None; };
        (key.module == "files" && key.url.starts_with("ink-media://")).then_some(key.url.as_str())
    }

    pub fn image_request_target(&self, request_id: u64) -> Option<(u32, u32, ImageFit, bool)> {
        let pending = self.in_flight_requests.get(&request_id)?;
        let RequestOwner::Image(key) = &pending.owner else {
            return None;
        };
        Some((key.width, key.height, key.fit, key.looping))
    }

    pub fn complete_native_image(
        &mut self,
        request_id: u64,
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        animation: Option<Box<dyn ImageAnimation>>,
    ) -> ImageUpdate {
        let Some(pending) = self.in_flight_requests.remove(&request_id) else {
            return ImageUpdate::Unchanged;
        };
        let RequestOwner::Image(key) = pending.owner else {
            return ImageUpdate::Unchanged;
        };
        if !matches!(
            self.remote_images.get(&key),
            Some(RemoteImageState::Loading { request_id: active }) if *active == request_id
        ) || width == 0
            || height == 0
            || pixels.len() != width as usize * height as usize * 4
        {
            return ImageUpdate::Unchanged;
        }
        if let Some(animation) = animation { self.image_animations.insert(key.clone(), animation); }
        let id = image_id(&key);
        let generation = self.next_image_generation;
        self.next_image_generation = self.next_image_generation.wrapping_add(1).max(1);
        let image = RemoteImage { support: key.support, id, generation, width, height, pixels: pixels.into() };
        self.remote_images.insert(
            key.clone(),
            RemoteImageState::Ready {
                image: image.clone(),
                last_used: self.scene.revision,
            },
        );
        if self.preloaded_images.contains(&key) {
            self.scene.preloaded_images.push(ImageData::Remote(image.clone()));
        }
        if key.module == "barcode" || self.pending_images.iter().any(|slot| slot.key == key && slot.needs_layout) {
            self.rebuild_scene();
        } else {
            let mut slots = 0;
            let mut on_screen = false;
            let mut index = 0;
            while index < self.pending_images.len() {
                if self.pending_images[index].key != key {
                    index += 1;
                    continue;
                }
                let slot = self.pending_images.remove(index);
                slots += 1;
                on_screen |= pending_image_on_screen(&self.scene, &slot);
                self.scene.images.insert(slot.index, ImageRun {
                    avatar: slot.avatar,
                    image: ImageData::Remote(image.clone()),
                    zoom_id: None,
                    rect: slot.rect,
                    clip: slot.clip,
                    fit: slot.fit,
                    scrolling: slot.scrolling,
                    transform: ImageTransform::default(),
                });
                // Later slots keep their paint order even when downloads finish out of order.
                for later in &mut self.pending_images[index..] { later.index += 1; }
            }
            self.scene.image_revision = self.scene.image_revision.wrapping_add(1);
            if slots > 0 && !on_screen && !self.preloaded_images.contains(&key) { return ImageUpdate::Offscreen; }
        }
        ImageUpdate::Visible
    }

    pub fn fail_native(&mut self, request_id: u64, _error: ResourceError) -> bool {
        let Some(owner) = self
            .in_flight_requests
            .get(&request_id)
            .map(|pending| pending.owner.clone())
        else {
            return false;
        };
        match owner {
            RequestOwner::Image(key) => {
                self.in_flight_requests.remove(&request_id);
                self.remote_images.insert(key, RemoteImageState::Failed);
                self.rebuild_scene();
                true
            }
            RequestOwner::Action => self.complete_native_action(request_id),
        }
    }

    pub fn complete_native_action(&mut self, request_id: u64) -> bool {
        let Some(pending) = self.in_flight_requests.remove(&request_id) else {
            return false;
        };
        matches!(pending.owner, RequestOwner::Action)
    }

    fn queue_event(&mut self, event: Arc<Event>) -> bool {
        let request = NativeRequest {
            id: self.next_request_id(),
            kind: NativeRequestKind::Action,
            module: String::new(),
            event: Some(event),
            payload: String::new(),
            controller: None,
        };
        self.queued_requests
            .push_back(QueuedRequest::Start(PendingRequest {
                request,
                owner: RequestOwner::Action,
            }));
        true
    }

    fn next_request_id(&mut self) -> u64 {
        let id = self.next_request_id;
        self.next_request_id = self.next_request_id.wrapping_add(1).max(1);
        id
    }

    fn cancel_request(&mut self, request_id: u64) {
        let queued = self.queued_requests.iter().position(|request| {
            matches!(request, QueuedRequest::Start(pending) if pending.request.id == request_id)
        });
        if let Some(index) = queued {
            self.queued_requests.remove(index);
            return;
        }
        if self.in_flight_requests.remove(&request_id).is_some() {
            self.queued_requests
                .push_back(QueuedRequest::Cancel(NativeRequest {
                    id: request_id,
                    kind: NativeRequestKind::Cancel,
                    module: String::new(),
                    event: None,
                    payload: String::new(),
                    controller: None,
                }));
        }
    }

    fn queue_remote_image(&mut self, key: RemoteImageKey) {
        if self.remote_images.contains_key(&key) {
            return;
        }
        let request_id = self.next_request_id();
        use ink_protocol::{Value, json};
        let payload = if key.module == "network" {
            json::write(&Value::object([("url", key.url.as_str().into()), ("headers", Value::object([]))]))
        } else if key.module == "barcode" {
            let size = json::parse(&key.url).unwrap_or_default()["size"].as_f64().unwrap_or_default();
            json::write(&Value::object([
                ("source", key.url.as_str().into()),
                ("pixelSize", ((size * f64::from(self.viewport.scale)).round() as u32).into()),
            ]))
        } else {
            json::write(&Value::object([("source", key.url.as_str().into())]))
        };
        let request = NativeRequest {
            id: request_id,
            kind: NativeRequestKind::Image,
            module: key.module.clone(),
            event: None,
            payload,
            controller: None,
        };
        self.remote_images
            .insert(key.clone(), RemoteImageState::Loading { request_id });
        self.queued_requests
            .push_back(QueuedRequest::Start(PendingRequest {
                request,
                owner: RequestOwner::Image(key),
            }));
    }

    fn sync_visible_images(&mut self) {
        let mut cancelled = Vec::new();
        let mut bytes = 0;
        let mut ready_count = 0;
        let mut unused = Vec::new();
        self.remote_images.retain(|key, state| {
            let visible = self.visible_images.contains(key);
            match state {
                RemoteImageState::Ready { image, last_used } => {
                    let size = image.pixels.len() * if self.image_animations.contains_key(key) { 3 } else { 1 };
                    bytes += size;
                    ready_count += 1;
                    if visible {
                        *last_used = self.scene.revision;
                    } else {
                        unused.push((key.clone(), *last_used, size));
                    }
                    true
                }
                RemoteImageState::Loading { request_id } => {
                    if !visible { cancelled.push(*request_id); }
                    visible
                }
                RemoteImageState::Failed => visible,
            }
        });
        for request_id in cancelled {
            self.cancel_request(request_id);
        }
        if bytes <= DECODED_IMAGE_CACHE_BYTES && ready_count <= DECODED_IMAGE_CACHE_ENTRIES {
            return;
        }
        unused.sort_unstable_by_key(|(_, last_used, _)| *last_used);
        for (key, _, size) in unused {
            if bytes <= DECODED_IMAGE_CACHE_BYTES && ready_count <= DECODED_IMAGE_CACHE_ENTRIES {
                break;
            }
            self.remote_images.remove(&key);
            self.image_animations.remove(&key);
            bytes -= size;
            ready_count -= 1;
        }
    }

    pub fn set_viewport(&mut self, width: u32, height: u32) -> bool {
        let viewport = Viewport {
            width,
            height,
            scale: if width > 0 {
                width as f32 / LP3_REFERENCE_WIDTH * LP3_REFERENCE_SCALE
            } else {
                1.0
            },
        };
        if self.viewport == viewport {
            return false;
        }

        self.viewport = viewport;
        self.rebuild_viewport();
        true
    }

    pub fn set_viewport_scale(&mut self, scale: f32) -> bool {
        if !scale.is_finite() || scale <= 0.0 || self.viewport.scale == scale {
            return false;
        }
        self.viewport.scale = scale;
        self.rebuild_viewport();
        true
    }

    pub fn set_keyboard_inset(&mut self, inset: u32) -> bool {
        if self.keyboard_inset == inset {
            return false;
        }
        self.keyboard_inset = inset;
        self.rebuild_viewport();
        true
    }

    /// Non-functional display areas, in surface pixels.
    pub fn set_display_cutouts(&mut self, cutouts: Vec<Rect>) -> bool {
        if self.display_cutouts == cutouts {
            return false;
        }
        self.display_cutouts = cutouts;
        self.rebuild_viewport();
        true
    }

    #[cfg(feature = "text-input")]
    fn rebuild_viewport(&mut self) {
        let focused_rect = self
            .text_inputs
            .iter()
            .find(|input| input.scrolling && Some(input.state) == self.focused_input)
            .map(|input| Rect {
                y: input.rect.y + self.scroll_origin,
                ..input.rect
            });
        self.rebuild_scene();
        let focused_rect = self.text_inputs.iter().find(|input| {
            input.scrolling && Some(input.state) == self.focused_input
        }).map(|input| Rect {
            y: input.rect.y + self.scroll_origin,
            ..input.rect
        }).or(focused_rect);
        if let (Some(input), Some(clip)) = (focused_rect, self.scene.scroll_clip) {
            let bottom = input.y + input.height - self.scroll_offset;
            let top = input.y - self.scroll_offset;
            let offset = if bottom > clip.y + clip.height {
                self.scroll_offset + bottom - clip.y - clip.height
            } else if top < clip.y {
                self.scroll_offset + top - clip.y
            } else {
                self.scroll_offset
            };
            self.set_scroll_offset(offset.clamp(0.0, self.scroll_max));
        }
    }

    pub fn tap(&mut self, x: f32, y: f32) -> bool {
        #[cfg(feature = "ui-canvas")]
        self.snapshot_canvas_ranges();
        #[cfg(feature = "ui-canvas")]
        if let Some(Action::CanvasRange { id }) = self.hit_region_at(x, y).map(|region| &region.action) {
            let range = NodeIdentity(*id);
            self.begin_canvas_range(-1, range, x, y);
            let outcome = self.pointer_up(-1, x, y);
            return outcome.changed || outcome.activated;
        }
        // Snapshot gestures into the same FIFO as the following press event. The
        // confirmation handler therefore always sees the latest native crop.
        let crops: Vec<_> = self.image_zooms.keys().copied().collect();
        for image in crops { self.emit_image_crop(image); }
        let action = self.hit_region_at(x, y)
            .map(|region| (match region.action.clone() {
                Action::Seek { id, left, width, duration } => react::event(id, prop!("onSeek"), vec![f64::from(((x - left) / width).clamp(0.0, 1.0) * duration).into()]),
                action => action,
            }, region.preserve_input));
        let preserve_input = action.as_ref().is_some_and(|(_, preserve)| *preserve);
        let action = action.map(|(action, _)| action);
        let blurred = self.focused_input.is_some()
            && !preserve_input
            && !matches!(
                action.as_ref(),
                Some(Action::FocusTextInput { .. } | Action::ClearInput { .. } | Action::Back)
            );
        if blurred {
            self.focused_input = None;
        }

        let changes_layout = action.as_ref().is_some_and(Action::changes_layout);
        let changed = action.is_some_and(|action| self.apply(action));
        if !changed && !blurred {
            return false;
        }

        // Native callbacks update the scene when their result arrives.
        if changes_layout || blurred {
            self.relayout_scene();
        }
        true
    }

    pub fn pointer_down(&mut self, id: i32, x: f32, y: f32) -> PointerOutcome {
        if !self.screen_images_ready()
            && !matches!(self.hit_region_at(x, y).map(|region| &region.action), Some(Action::Back))
        {
            return PointerOutcome::default();
        }
        if self.gesture_owner.is_some() || self.image_pinch.is_some() {
            return PointerOutcome::default();
        }
        let target = self.hit_region_at(x, y).map(|region| region.target);
        if let Some(scroll_bar) = self
            .scene
            .scroll_bar
            .filter(|scroll_bar| self.scene.scroll_bar_alpha > 0.0 && scroll_bar.contains_touch(x, y))
        {
            let thumb = scroll_bar.thumb_rect(self.scroll_offset, self.scroll_max);
            self.pointers.insert(id, if y >= thumb.y && y <= thumb.y + thumb.height {
                Pointer::ScrollThumb {
                    grab_offset: y - thumb.y,
                }
            } else {
                Pointer::ScrollTrack {
                    start_x: x,
                    start_y: y,
                    cancelled: false,
                }
            });
            self.claim_pointer(id);
            return PointerOutcome::default().captured();
        }

        if self.navigation_handler.is_some() && !self.back_blocked && x <= self.scaled(BACK_SWIPE_EDGE_WIDTH) {
            self.pointers.insert(id, Pointer::EdgeBack(EdgeBackPointer {
                target,
                start_x: x,
                start_y: y,
                start_offset: self.scroll_offset,
                state: EdgeBackState::Pending,
            }));
            return PointerOutcome::default();
        }

        #[cfg(any(feature = "ui-playing", feature = "video"))]
        if let Some(&Action::Seek { id: progress, left, width, duration }) = self.hit_region_at(x, y).map(|region| &region.action) {
            let pointer = ScrubPointer { progress: NodeIdentity(progress), left, width, duration, emitted: None };
            self.pointers.insert(id, Pointer::Scrub(pointer));
            self.claim_pointer(id);
            return PointerOutcome { haptic: true, ..self.move_scrub(id, pointer, x, false) }.captured();
        }

        #[cfg(feature = "ui-canvas")]
        if let Some(Action::CanvasRange { id: range }) = self.hit_region_at(x, y).map(|region| &region.action) {
            return self.begin_canvas_range(id, NodeIdentity(*range), x, y);
        }

        #[cfg(feature = "ui-canvas")]
        if let Some(region) = self.hit_region_at(x, y).cloned()
            && let Some(group) = region.drag_group
            && let Some(action) = region.drag_start
        {
            self.pointers.insert(id, Pointer::CanvasDrag { group, previous: (x, y), target: Some(region.target) });
            self.claim_pointer(id);
            let activated = self.apply(action);
            return PointerOutcome { activated, haptic: activated && region.haptic, ..PointerOutcome::default().captured() };
        }

        if let Some(image) = self.zoomable_image_at(x, y)
            && let Some(zoom) = self.image_zooms.get(&image).copied()
            && (zoom.transform.scale > 1.0 || zoom.crop.is_some())
        {
            self.pointers.insert(id, Pointer::ImagePan(ImagePanPointer {
                image,
                start_x: x,
                start_y: y,
                translation_x: zoom.transform.translation_x,
                translation_y: zoom.transform.translation_y,
            }));
            return PointerOutcome::default().captured();
        }

        #[cfg(feature = "text-input")]
        if let Some(input) = self.text_input_at(x, y) {
            self.pointers.insert(id, Pointer::TextInput(TextInputPointer {
                input,
                start_x: x,
                start_y: y,
                content_offset: self.scroll_offset,
                dragging: false,
            }));
            return PointerOutcome::default();
        }

        self.pointers.insert(id, Pointer::Content(ContentPointer {
            target,
            start_x: x,
            start_y: y,
            start_offset: self.scroll_offset,
            dragging: false,
            cancelled: false,
        }));
        PointerOutcome::default()
    }

    pub fn pointer_move(&mut self, id: i32, x: f32, y: f32) -> PointerOutcome {
        let tap_slop = self.scaled(TAP_SLOP);
        let Some(pointer) = self.pointers.get(&id).copied() else {
            return PointerOutcome::default();
        };

        match pointer {
            #[cfg(feature = "ui-canvas")]
            Pointer::CanvasRange(pointer) => self.move_canvas_range(id, pointer, x, y),
            #[cfg(feature = "ui-canvas")]
            Pointer::CanvasDrag { group, previous, target } =>
                self.move_canvas_pointer(id, group, previous, target, x, y),
            Pointer::Content(pointer) => self.move_content_pointer(id, pointer, x, y, tap_slop),
            Pointer::Swipe(_) => PointerOutcome::default().captured(),
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            Pointer::Scrub(pointer) => self.move_scrub(id, pointer, x, false).captured(),
            #[cfg(feature = "text-input")]
            Pointer::TextInput(pointer) => self.move_text_input_pointer(id, pointer, x, y, tap_slop),
            Pointer::ImagePan(pointer) => {
                self.claim_pointer(id);
                let Some(zoom) = self.image_zooms.get(&pointer.image).copied() else {
                    return PointerOutcome::default();
                };
                let transform = ImageTransform {
                    translation_x: pointer.translation_x + x - pointer.start_x,
                    translation_y: pointer.translation_y + y - pointer.start_y,
                    ..zoom.transform
                };
                PointerOutcome::changed(self.set_image_transform(pointer.image, transform))
                    .captured()
            }
            Pointer::ScrollThumb { grab_offset } => {
                let Some(scroll_bar) = self.scene.scroll_bar else {
                    return PointerOutcome::default();
                };
                let next = scroll_bar.scroll_offset_for_thumb_top(y - grab_offset, self.scroll_max);
                PointerOutcome::changed(self.set_scroll_offset(next)).captured()
            }
            Pointer::ScrollTrack {
                start_x,
                start_y,
                cancelled,
            } => {
                self.pointers.insert(id, Pointer::ScrollTrack {
                    start_x,
                    start_y,
                    cancelled: cancelled
                        || (x - start_x).abs() > tap_slop
                        || (y - start_y).abs() > tap_slop,
                });
                PointerOutcome::default().captured()
            }
            Pointer::EdgeBack(pointer) => self.move_edge_back_pointer(id, pointer, x, y, tap_slop),
        }
    }

    pub fn pointer_up(&mut self, id: i32, x: f32, y: f32) -> PointerOutcome {
        if self.gesture_owner == Some(id) { self.gesture_owner = None; }
        let Some(pointer) = self.pointers.remove(&id) else {
            return PointerOutcome::default().captured();
        };
        if let Pointer::ImagePan(pointer) = pointer {
            self.emit_image_crop(pointer.image);
            // A zoomed image still receives taps that did not pan it.
            let slop = self.scaled(TAP_SLOP);
            if (x - pointer.start_x).abs() <= slop && (y - pointer.start_y).abs() <= slop {
                let revision = self.scene.revision;
                let activated = self.tap(x, y);
                return PointerOutcome { changed: self.scene.revision != revision, activated, haptic: false, captured: true };
            }
        }

        match pointer {
            #[cfg(feature = "ui-canvas")]
            Pointer::CanvasRange(pointer) => self.end_canvas_range(id, pointer, x, y),
            Pointer::Content(ContentPointer {
                dragging: false,
                cancelled: false,
                target,
                ..
            })
            | Pointer::EdgeBack(EdgeBackPointer {
                state: EdgeBackState::Pending,
                target,
                ..
            }) => {
                if self.hit_region_at(x, y).map(|region| region.target) != target {
                    return PointerOutcome::default();
                }
                if let Some(outcome) = self.double_tap(x, y) {
                    return outcome;
                }
                let region = self.hit_region_at(x, y);
                let revision = self.scene.revision;
                let haptic = region.is_some_and(|region| region.haptic);
                let activated = self.tap(x, y);
                PointerOutcome {
                    changed: self.scene.revision != revision,
                    activated,
                    haptic: activated && haptic,
                    captured: false,
                }
            }
            Pointer::ScrollTrack { cancelled, .. } if !cancelled => {
                let Some(scroll_bar) = self
                    .scene
                    .scroll_bar
                    .filter(|scroll_bar| scroll_bar.contains_touch(x, y))
                else {
                    return PointerOutcome::default();
                };
                let next = scroll_bar.scroll_offset_for_track_tap(y, self.scroll_max);
                PointerOutcome::activated(self.set_scroll_offset(next)).captured()
            }
            #[cfg(feature = "text-input")]
            Pointer::TextInput(pointer) if !pointer.dragging => {
                let input = self.text_inputs.iter().find(|input| input.node == pointer.input.node).copied();
                PointerOutcome::activated(input.is_some_and(|input| {
                    self.hit_region_at(x, y).is_some_and(|region| {
                        region.target == PressTarget { node: input.node, role: PressRole::Focus }
                    }) && self.focus_text_input(input, x, y)
                }))
            },
            #[cfg(feature = "ui-canvas")]
            Pointer::CanvasDrag { target, .. } => {
                let action = self.hit_regions.iter().find(|region| Some(region.target) == target)
                    .and_then(|region| region.drag_end.clone().map(|action| (action, region.haptic)));
                let haptic = action.as_ref().is_some_and(|(_, haptic)| *haptic);
                let activated = action.is_some_and(|(action, _)| self.apply(action));
                PointerOutcome { activated, haptic: activated && haptic, ..PointerOutcome::default().captured() }
            }
            Pointer::ScrollThumb { .. }
            | Pointer::ScrollTrack { .. }
            | Pointer::ImagePan(_)
            | Pointer::EdgeBack(EdgeBackPointer {
                state: EdgeBackState::Claimed,
                ..
            }) => PointerOutcome::default().captured(),
            #[cfg(feature = "text-input")]
            Pointer::TextInput(_) => PointerOutcome::default().captured(),
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            Pointer::Scrub(pointer) => self.move_scrub(id, pointer, x, true).captured(),
            Pointer::Swipe(SwipePointer { region, start_x, start_y, vertical }) => {
                let offset = if vertical { y - start_y } else { x - start_x };
                let directions = region.directions;
                let (allowed, direction) = match (vertical, offset < 0.0) {
                    (false, true) => (directions.left, if region.image { "next" } else { "left" }),
                    (false, false) => (directions.right, if region.image { "previous" } else { "right" }),
                    (true, true) => (directions.up, "up"),
                    (true, false) => (directions.down, "down"),
                };
                if offset.abs() > self.scaled(SWIPE_DISTANCE) && allowed {
                    // Swipes page or dismiss; like LightOS, they never vibrate.
                    let activated = self.apply(react::event(region.node.0, prop!("onSwipe"), vec![direction.into()]));
                    PointerOutcome { activated, ..PointerOutcome::default().captured() }
                } else {
                    PointerOutcome::default().captured()
                }
            }
            Pointer::Content(_) => PointerOutcome::default(),
        }
    }

    pub fn pointer_long_press(&mut self, id: i32, x: f32, y: f32) -> PointerOutcome {
        #[cfg(feature = "text-input")]
        if let Some(Pointer::TextInput(pointer)) = self.pointers.get(&id) {
            if !pointer.dragging {
                let input = pointer.input;
                self.focus_text_input(input, x, y);
                self.pointers.clear();
                self.gesture_owner = Some(id);
                return PointerOutcome { changed: true, activated: true, haptic: true, captured: true };
            }
            return PointerOutcome::default();
        }
        // A hold in the back-swipe edge is still a press until it moves, as for taps.
        let (Some(Pointer::Content(ContentPointer { dragging: false, cancelled: false, target: Some(target), .. }))
            | Some(Pointer::EdgeBack(EdgeBackPointer { state: EdgeBackState::Pending, target: Some(target), .. }))) = self.pointers.get(&id) else {
            return PointerOutcome::default();
        };
        let region = self.hit_region_at(x, y).filter(|region| region.target == *target).cloned();
        let Some(region) = region else { return PointerOutcome::default(); };
        let Some(action) = region.long_action.filter(|_| long_presses()) else { return PointerOutcome::default(); };
        self.pointers.clear();
        self.gesture_owner = Some(id);
        #[cfg(feature = "ui-canvas")]
        if let Some(group) = region.drag_group {
            self.pointers.insert(id, Pointer::CanvasDrag { group, previous: (x, y), target: Some(region.target) });
        }
        let changes_layout = action.changes_layout();
        let activated = self.apply(action);
        if changes_layout { self.relayout_scene(); }
        PointerOutcome { changed: changes_layout && activated, activated, haptic: activated && region.long_haptic, captured: true }
    }

    pub fn pointer_cancel(&mut self) -> PointerOutcome {
        #[cfg(feature = "ui-canvas")]
        let ranges: Vec<_> = self.pointers.values().filter_map(|pointer| match pointer {
            #[cfg(feature = "ui-canvas")]
            Pointer::CanvasRange(pointer) => Some(*pointer),
            _ => None,
        }).collect();
        #[cfg(feature = "ui-canvas")]
        let mut activated = false;
        #[cfg(not(feature = "ui-canvas"))]
        let activated = false;
        #[cfg(feature = "ui-canvas")]
        for pointer in ranges { activated |= self.cancel_canvas_range(pointer); }
        #[cfg(feature = "ui-canvas")]
        let endings: Vec<_> = self.pointers.values().filter_map(|pointer| match pointer {
            #[cfg(feature = "ui-canvas")]
            Pointer::CanvasDrag { target, .. } => self.hit_regions.iter()
                .find(|region| Some(region.target) == *target)
                .and_then(|region| region.drag_end.clone()),
            _ => None,
        }).collect();
        self.pointers.clear();
        self.gesture_owner = None;
        #[cfg(feature = "ui-canvas")]
        for action in endings { activated |= self.apply(action); }
        PointerOutcome { activated, ..PointerOutcome::default().captured() }
    }

    /// Handles a tap on a region with a double-tap action. Returns `None` for ordinary taps.
    fn double_tap(&mut self, x: f32, y: f32) -> Option<PointerOutcome> {
        if !uses!("gestures") { return None; }
        let region = self.hit_region_at(x, y)?;
        let Some(double_action) = region.double_action.clone() else {
            self.last_tap = None;
            return None;
        };
        let (target, haptic) = (region.target, region.haptic);
        // A region with only a double-tap action carries it as its press action too.
        let tap_only = region.action == double_action;
        let now = Instant::now();
        let slop = self.scaled(DOUBLE_TAP_SLOP);
        let second = self.last_tap.take().is_some_and(|(last, at, last_x, last_y)| {
            last == target && now.duration_since(at) <= DOUBLE_TAP_TIMEOUT
                && (x - last_x).abs() <= slop && (y - last_y).abs() <= slop
        });
        if second {
            let activated = self.apply(double_action);
            return Some(PointerOutcome { activated, haptic: activated && haptic, ..PointerOutcome::default() });
        }
        self.last_tap = Some((target, now, x, y));
        tap_only.then(PointerOutcome::default)
    }

    fn claim_pointer(&mut self, id: i32) {
        self.pointers.retain(|pointer_id, _| *pointer_id == id);
        self.gesture_owner = Some(id);
    }

    fn pointer_screen_changed(&mut self) {
        self.pointers.retain(|_, pointer| match *pointer {
            Pointer::Content(ContentPointer { dragging: false, cancelled: false, target: Some(_), .. }) => true,
            #[cfg(feature = "text-input")]
            Pointer::TextInput(TextInputPointer { dragging: false, .. }) => true,
            Pointer::EdgeBack(EdgeBackPointer { state: EdgeBackState::Pending, target: Some(target), start_x, start_y, start_offset }) => {
                *pointer = Pointer::Content(ContentPointer {
                    target: Some(target), start_x, start_y, start_offset, dragging: false, cancelled: false,
                });
                true
            }
            _ => false,
        });
        self.gesture_owner = None;
    }

    pub fn image_pinch_begin(&mut self, x: f32, y: f32) -> bool {
        let Some(image) = self.zoomable_image_at(x, y) else {
            return false;
        };
        self.pointer_cancel();
        self.image_pinch = Some(ImagePinch {
            image,
            focus_x: x,
            focus_y: y,
        });
        true
    }

    pub fn image_zoom_target(&self, x: f32, y: f32) -> Option<u64> {
        self.zoomable_image_at(x, y)
            .map(|identity| identity.0 as u64 + 1)
    }

    pub fn image_pinch_update(&mut self, scale_factor: f32, x: f32, y: f32) -> bool {
        if !cfg!(feature = "image") || !uses!("image-zoom") { return false; }
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return false;
        }
        let Some(mut pinch) = self.image_pinch else {
            return false;
        };
        let Some(zoom) = self.image_zooms.get(&pinch.image).copied() else {
            self.image_pinch = None;
            return false;
        };
        let scroll = if zoom.scrolling {
            self.scroll_offset - self.scroll_origin
        } else {
            0.0
        };
        let focus_x = x;
        let focus_y = y + scroll;
        let previous_x = pinch.focus_x;
        let previous_y = pinch.focus_y + scroll;
        let mut transform = zoom.transform;
        transform.translation_x += focus_x - previous_x;
        transform.translation_y += focus_y - previous_y;
        let scale = (transform.scale * scale_factor).clamp(1.0, IMAGE_MAX_SCALE);
        let factor = scale / transform.scale;
        transform.translation_x = focus_x - (focus_x - transform.translation_x) * factor;
        transform.translation_y = focus_y - (focus_y - transform.translation_y) * factor;
        transform.scale = scale;
        pinch.focus_x = x;
        pinch.focus_y = y;
        self.image_pinch = Some(pinch);
        self.set_image_transform(pinch.image, transform)
    }

    pub fn image_pinch_end(&mut self) {
        if !cfg!(feature = "image") || !uses!("image-zoom") { return; }
        if let Some(pinch) = self.image_pinch { self.emit_image_crop(pinch.image); }
        self.image_pinch = None;
    }

    pub fn image_double_tap(&mut self, x: f32, y: f32) -> PointerOutcome {
        let Some(image) = self.zoomable_image_at(x, y) else {
            return PointerOutcome::default();
        };
        let Some(zoom) = self.image_zooms.get(&image).copied() else {
            return PointerOutcome::default();
        };
        self.pointer_cancel();
        self.image_pinch = None;
        let next_scale = if zoom.transform.scale >= IMAGE_MAX_SCALE {
            1.0
        } else {
            (zoom.transform.scale.floor() + 1.0).clamp(2.0, IMAGE_MAX_SCALE)
        };
        let target = if next_scale == 1.0 {
            ImageTransform { rotation: zoom.transform.rotation, ..ImageTransform::default() }
        } else {
            let scroll = if zoom.scrolling {
                self.scroll_offset - self.scroll_origin
            } else {
                0.0
            };
            constrain_image_transform(
                zoom,
                ImageTransform {
                    rotation: zoom.transform.rotation,
                    scale: next_scale,
                    translation_x: x
                        - (x - zoom.transform.translation_x) * next_scale / zoom.transform.scale,
                    translation_y: y + scroll
                        - (y + scroll - zoom.transform.translation_y) * next_scale
                            / zoom.transform.scale,
                },
            )
        };
        let changed = self.set_image_transform(image, target);
        self.emit_image_crop(image);
        PointerOutcome::changed(changed).captured()
    }

    fn zoomable_image_at(&self, x: f32, y: f32) -> Option<NodeIdentity> {
        if !cfg!(feature = "image") || !uses!("image-zoom") { return None; }
        self.scene.images.iter().rev().find_map(|run| {
            let identity = NodeIdentity(run.zoom_id?);
            if !run.clip.contains(x, y)
                || self.hit_region_at(x, y).is_some_and(|region| region.target.node != identity)
            {
                return None;
            }
            if run.scrolling
                && !self
                    .scene
                    .scroll_clip
                    .is_some_and(|clip| clip.contains(x, y))
            {
                return None;
            }
            let scroll = if run.scrolling {
                self.scroll_offset - self.scroll_origin
            } else {
                0.0
            };
            Rect {
                y: run.rect.y - scroll,
                ..run.rect
            }
            .contains(x, y)
            .then_some(identity)
        })
    }

    fn set_image_transform(&mut self, image: NodeIdentity, transform: ImageTransform) -> bool {
        let Some(zoom) = self.image_zooms.get(&image).copied() else {
            return false;
        };
        let transform = constrain_image_transform(zoom, transform);
        if transform == zoom.transform {
            return false;
        }
        self.image_zooms
            .get_mut(&image)
            .expect("visible zoom image exists")
            .transform = transform;
        for run in &mut self.scene.images {
            if run.zoom_id == Some(image.0) {
                run.transform = transform;
            }
        }
        self.scene.image_revision = self.scene.image_revision.wrapping_add(1);
        true
    }

    fn emit_image_crop(&mut self, image: NodeIdentity) {
        if !cfg!(feature = "image") || !uses!("image-zoom") { return; }
        let Some(zoom) = self.image_zooms.get(&image).copied().filter(|zoom| zoom.crop_events) else { return; };
        let transform = zoom.transform;
        let x = (((zoom.viewport.x + zoom.viewport.width / 2.0 - transform.translation_x) / transform.scale - zoom.content.x) / zoom.content.width).clamp(0.0, 1.0);
        let y = (((zoom.viewport.y + zoom.viewport.height / 2.0 - transform.translation_y) / transform.scale - zoom.content.y) / zoom.content.height).clamp(0.0, 1.0);
        self.apply(react::event(image.0, prop!("onCropChange"), vec![ink_protocol::Value::object([("zoom", f64::from(transform.scale).into()), ("x", f64::from(x).into()), ("y", f64::from(y).into())])]));
    }

    #[cfg(feature = "text-input")]
    fn text_input_at(&self, x: f32, y: f32) -> Option<TextInputLayout> {
        if !cfg!(feature = "text-input") { return None; }
        self.text_inputs.iter().rev().copied().find(|input| {
            if input.scrolling
                && !self
                    .scene
                    .scroll_clip
                    .is_some_and(|clip| clip.contains(x, y))
            {
                return false;
            }
            let y = if input.scrolling {
                y + self.scroll_offset - self.scroll_origin
            } else {
                y
            };
            input.hit_rect.contains(x, y)
        })
    }

    #[cfg(feature = "text-input")]
    fn focus_text_input(&mut self, input: TextInputLayout, x: f32, y: f32) -> bool {
        let Some(StateValue::String(value)) = self.state.get(input.state.0) else {
            return false;
        };
        let font_size = self.scaled_font(TEXT_INPUT_TEXT_SIZE);
        let cursor = if input.action == TextInputAction::Return {
            let lines = self.input_lines(value, input.text_rect.width);
            let y = if input.scrolling { y + self.scroll_offset - self.scroll_origin } else { y };
            let line = ((y - input.text_rect.y + input.scroll_offset) / self.scaled(TEXT_INPUT_HEIGHT - TEXT_INPUT_BOTTOM_PADDING)).max(0.0) as usize;
            let (start, end) = lines[line.min(lines.len() - 1)];
            start + self.text_cursor_for_offset(&value[start..end], font_size, (x - input.text_rect.x).max(0.0))
        } else {
            let shown = shown_input(value, input.mode);
            let target = (x - input.text_rect.x + input.scroll_offset)
                .clamp(0.0, self.text_width(&shown, font_size));
            let cursor = self.text_cursor_for_offset(&shown, font_size, target);
            if input.mode == TextInputMode::Password {
                let characters = cursor / PASSWORD_DOT.len();
                value.char_indices().nth(characters).map_or(value.len(), |(index, _)| index)
            } else { cursor }
        };
        let changed = self.focused_input != Some(input.state)
            || self.focused_input_action != input.action
            || self.focused_input_cursor != cursor;
        if !changed {
            return false;
        }
        self.focused_input = Some(input.state);
        self.focused_input_action = input.action;
        self.focused_input_cursor = cursor;
        self.text_input_scroll_offsets
            .insert(input.state, input.scroll_offset);
        self.relayout_scene();
        true
    }

    #[cfg(feature = "text-input")]
    fn focus_text_input_at_end(&mut self, state: StateId, action: TextInputAction) {
        self.focused_input = Some(state);
        self.focused_input_action = action;
        self.focused_input_cursor = match self.state.get(state.0) {
            Some(StateValue::String(value)) => value.len(),
            _ => 0,
        };
        self.text_input_scroll_offsets.remove(&state);
    }

    #[cfg(feature = "text-input")]
    fn move_text_input_pointer(
        &mut self,
        id: i32,
        mut pointer: TextInputPointer,
        x: f32,
        y: f32,
        tap_slop: f32,
    ) -> PointerOutcome {
        let horizontal = pointer.start_x - x;
        let vertical = pointer.start_y - y;
        if pointer.input.action == TextInputAction::Return {
            if pointer.input.scroll_max == 0.0 { return PointerOutcome::default(); }
            if !pointer.dragging {
                if vertical.abs() <= tap_slop { return PointerOutcome::default(); }
                pointer.start_y -= vertical.signum() * tap_slop;
                pointer.dragging = true;
            }
            self.pointers.insert(id, Pointer::TextInput(pointer));
            self.claim_pointer(id);
            let next = (pointer.input.scroll_offset + pointer.start_y - y)
                .clamp(0.0, pointer.input.scroll_max);
            return PointerOutcome::changed(self.set_text_input_scroll(pointer.input.state, next)).captured();
        }
        if !pointer.dragging {
            if horizontal.abs() <= tap_slop && vertical.abs() <= tap_slop {
                self.pointers.insert(id, Pointer::TextInput(pointer));
                return PointerOutcome::default();
            }
            if vertical.abs() > horizontal.abs() {
                return self.move_content_pointer(
                    id,
                    ContentPointer {
                        target: Some(PressTarget { node: pointer.input.node, role: PressRole::Focus }),
                        start_x: pointer.start_x,
                        start_y: pointer.start_y,
                        start_offset: pointer.content_offset,
                        dragging: false,
                        cancelled: false,
                    },
                    x,
                    y,
                    tap_slop,
                );
            }
            pointer.start_x -= horizontal.signum() * tap_slop;
            pointer.dragging = true;
        }
        self.pointers.insert(id, Pointer::TextInput(pointer));
        self.claim_pointer(id);
        let next = (pointer.input.scroll_offset + pointer.start_x - x)
            .clamp(0.0, pointer.input.scroll_max);
        PointerOutcome::changed(self.set_text_input_scroll(pointer.input.state, next)).captured()
    }

    #[cfg(feature = "text-input")]
    fn set_text_input_scroll(&mut self, state: StateId, offset: f32) -> bool {
        let current = self
            .text_input_scroll_offsets
            .get(&state)
            .copied()
            .or_else(|| {
                self.text_inputs
                    .iter()
                    .find(|input| input.state == state)
                    .map(|input| input.scroll_offset)
            })
            .expect("visible text input has a scroll offset");
        if (current - offset).abs() < f32::EPSILON {
            return false;
        }
        self.text_input_scroll_offsets.insert(state, offset);
        if self.text_inputs.iter().any(|input| input.state == state && input.action == TextInputAction::Return) {
            self.relayout_scene();
            return true;
        }
        let delta = offset - current;
        for input in self
            .text_inputs
            .iter_mut()
            .filter(|input| input.state == state)
        {
            input.scroll_offset = offset;
            self.scene.text[input.text_run].rect.x -= delta;
        }
        self.scene.revision = self.scene.revision.wrapping_add(1);
        true
    }

    fn move_content_pointer(
        &mut self,
        id: i32,
        mut pointer: ContentPointer,
        x: f32,
        y: f32,
        tap_slop: f32,
    ) -> PointerOutcome {
        let delta = pointer.start_y - y;
        let horizontal = x - pointer.start_x;
        let vertical = delta.abs() >= horizontal.abs();
        if !pointer.dragging && horizontal.abs().max(delta.abs()) > tap_slop
            && let Some(region) = self.swipe_regions.iter().rev().find(|region| {
                let SwipeDirections { left, right, up, down } = region.directions;
                region.rect.contains(pointer.start_x, pointer.start_y) && if vertical { up || down } else { left || right }
            }).copied()
        {
            // Image swipes measure from where the movement passed the slop; canvas swipes from the touch.
            let slop = if region.image { tap_slop } else { 0.0 };
            self.pointers.insert(id, Pointer::Swipe(SwipePointer {
                region, vertical,
                start_x: if vertical { pointer.start_x } else { pointer.start_x + horizontal.signum() * slop },
                start_y: if vertical { pointer.start_y - delta.signum() * slop } else { pointer.start_y },
            }));
            self.claim_pointer(id);
            return PointerOutcome::default().captured();
        }
        if !pointer.dragging {
            if delta.abs() <= tap_slop {
                pointer.cancelled |= (x - pointer.start_x).abs() > tap_slop;
                self.pointers.insert(id, Pointer::Content(pointer));
                return PointerOutcome::default();
            }
            pointer.start_y -= delta.signum() * tap_slop;
            pointer.dragging = true;
            pointer.cancelled = true;
        }
        self.pointers.insert(id, Pointer::Content(pointer));
        self.claim_pointer(id);
        let next = (pointer.start_offset + pointer.start_y - y).clamp(0.0, self.scroll_max);
        PointerOutcome::changed(self.set_scroll_offset(next))
    }

    fn move_edge_back_pointer(
        &mut self,
        id: i32,
        pointer: EdgeBackPointer,
        x: f32,
        y: f32,
        tap_slop: f32,
    ) -> PointerOutcome {
        let horizontal = x - pointer.start_x;
        let horizontal_distance = horizontal.abs();
        let vertical_distance = (y - pointer.start_y).abs();

        if pointer.state == EdgeBackState::Pending
            && vertical_distance > tap_slop
            && vertical_distance > horizontal_distance * BACK_SWIPE_VERTICAL_RATIO
        {
            let content_pointer = ContentPointer {
                target: pointer.target,
                start_x: pointer.start_x,
                start_y: pointer.start_y,
                start_offset: pointer.start_offset,
                dragging: false,
                cancelled: false,
            };
            return self.move_content_pointer(id, content_pointer, x, y, tap_slop);
        }

        let claimed = pointer.state == EdgeBackState::Claimed
            || (horizontal_distance > self.scaled(BACK_SWIPE_ACTIVATION_DISTANCE)
                && vertical_distance <= horizontal_distance * BACK_SWIPE_VERTICAL_RATIO);
        if !claimed {
            return PointerOutcome::default();
        }

        self.claim_pointer(id);
        if horizontal > self.scaled(BACK_SWIPE_TRIGGER_DISTANCE)
            && vertical_distance <= horizontal * BACK_SWIPE_VERTICAL_RATIO
        {
            self.pointers.remove(&id);
            return PointerOutcome::activated(self.pop_route()).captured();
        }

        self.pointers.insert(id, Pointer::EdgeBack(EdgeBackPointer {
            target: pointer.target,
            start_x: pointer.start_x,
            start_y: pointer.start_y,
            start_offset: pointer.start_offset,
            state: EdgeBackState::Claimed,
        }));
        PointerOutcome::default().captured()
    }

    pub fn scroll_by(&mut self, delta: f32) -> bool {
        self.set_scroll_offset((self.scroll_offset + delta).clamp(0.0, self.scroll_max))
    }

    pub fn back(&mut self) -> bool {
        if self.focused_input.is_some() {
            return self.edit_text(TextEdit::Dismiss);
        }
        // Unhandled, it would close the app.
        self.back_blocked || self.pop_route()
    }

    #[cfg(not(feature = "text-input"))]
    pub fn text_input_context(&self) -> String { String::new() }

    #[cfg(not(feature = "text-input"))]
    pub fn text_input_mode(&self) -> TextInputMode { TextInputMode::Text }

    #[cfg(not(feature = "text-input"))]
    fn apply_editor_update(&mut self, _payload: &str) -> bool { false }

    #[cfg(not(feature = "text-input"))]
    fn rebuild_viewport(&mut self) { self.rebuild_scene(); }

    pub const fn text_input_active(&self) -> bool {
        self.focused_input.is_some()
    }

    pub const fn text_input_action(&self) -> TextInputAction {
        self.focused_input_action
    }

    #[cfg(feature = "text-input")]
    pub fn text_input_mode(&self) -> TextInputMode {
        self.focused_input
            .and_then(|state| self.text_input_mode_for(state))
            .unwrap_or_default()
    }

    #[cfg(feature = "text-input")]
    fn text_input_mode_for(&self, state: StateId) -> Option<TextInputMode> {
        match &*self.text_input_node(state)?.kind {
            #[cfg(feature = "text-input")]
            NodeKind::TextInput { mode, .. } => Some(*mode),
            _ => None,
        }
    }

    #[cfg(feature = "text-input")]
    fn text_input_node(&self, state: StateId) -> Option<&Node> {
        fn find(node: &Node, target: StateId) -> Option<&Node> {
            match &*node.kind {
                #[cfg(feature = "text-input")]
                NodeKind::TextInput { state, .. } if *state == target => Some(node),
                #[cfg(feature = "ui-messages")]
                NodeKind::ConversationComposer { children, .. }
                | NodeKind::Message { children, .. }
                | NodeKind::MessageQuote { children, .. } => children.iter().find_map(|child| find(child, target)),
                NodeKind::LinkPreview { children, .. }
                | NodeKind::RowTitle { children, .. }
                | NodeKind::Pressable { children, .. }
                | NodeKind::Row { children, .. }
                | NodeKind::Stack { children, .. } => children.iter().find_map(|child| find(child, target)),
                #[cfg(feature = "ui-lists")]
                NodeKind::MediaGridRow { children }
                | NodeKind::ReactList { children, .. } => children.iter().find_map(|child| find(child, target)),
                #[cfg(feature = "ui-playing")]
                NodeKind::PlayingTransport { children, .. } => children.iter().find_map(|child| find(child, target)),
                #[cfg(any(feature = "ui-playing", feature = "video"))]
                NodeKind::PlayingLayout { children, .. } => children.iter().find_map(|child| find(child, target)),
                NodeKind::Screen(screen) => screen.children.iter().chain(&screen.overlay).find_map(|child| find(child, target)),
                NodeKind::Tabs { tabs, .. } => tabs.iter().find_map(|tab| find(&tab.screen, target)),
                _ => None,
            }
        }
        find(&self.root, state)
    }

    pub fn edit_text(&mut self, edit: TextEdit) -> bool {
        if self.focused_input.is_none() {
            return false;
        }
        match edit {
            TextEdit::Update(payload) => self.apply_editor_update(&payload),
            TextEdit::Submit | TextEdit::Dismiss => {
                self.focused_input = None;
                self.relayout_scene();
                true
            }
        }
    }

    pub fn set_colour_scheme(&mut self, light: bool) -> bool {
        if self.scene.light == light {
            return false;
        }
        self.scene.light = light;
        self.relayout_scene();
        true
    }

    fn marquee_on_screen(&self, marquee: &Marquee) -> bool {
        marquee.visible && marquee_on_screen(&self.scene, marquee)
    }

    pub fn has_scene_animations(&self) -> bool {
        if self.scene.scroll_bar_alpha > 0.0 && self.auto_scroll_bar { return true; }
        if uses!("marquee") && self.marquees.values().any(|marquee| self.marquee_on_screen(marquee)) { return true; }
        #[cfg(any(feature = "ui-playing", feature = "video", feature = "ui-canvas"))]
        if self.playback_progress.values().any(PlaybackProgress::animating) { return true; }
        self.image_animations.keys().any(|key| visible_image(&self.scene, image_id(key)))
    }

    /// How long until the scene changes on its own: zero for continuous animations, or the end
    /// of a marquee's rest or the next visible step of slow playback progress.
    pub fn next_scene_frame(&self) -> Option<Duration> {
        let scroll_bar = (self.auto_scroll_bar && self.scene.scroll_bar_alpha > 0.0).then(|| {
            let elapsed = self.scroll_activity.map_or(Duration::MAX, |activity| activity.elapsed());
            Duration::from_secs_f32(SCROLL_BAR_HOLD).saturating_sub(elapsed)
        });
        if scroll_bar == Some(Duration::ZERO) { return scroll_bar; }
        let marquee = self.marquees.values().filter(|marquee| uses!("marquee") && self.marquee_on_screen(marquee))
            .map(|marquee| Duration::from_secs_f32((Marquee::REST - marquee.elapsed()).max(0.0)))
            .min();
        if marquee == Some(Duration::ZERO) { return marquee; }
        let waiting = scroll_bar.into_iter().chain(marquee);
        if self.image_animations.keys().any(|key| visible_image(&self.scene, image_id(key)))
        {
            return Some(Duration::ZERO);
        }
        #[cfg(any(feature = "ui-playing", feature = "video", feature = "ui-canvas"))]
        return self.playback_progress.values().filter(|progress| progress.animating())
            .map(|progress| progress.next_change(self.scene.quads[progress.quad].rect.x))
            .chain(waiting)
            .min();
        #[cfg(not(any(feature = "ui-playing", feature = "video", feature = "ui-canvas")))]
        waiting.min()
    }

    #[cfg(any(feature = "ui-playing", feature = "video"))]
    pub fn update_playback_clock(&mut self, controller: u64, position: f32, duration: f32, playing: bool, speed: f32) -> bool {
        let scrubbed = self.scrub.filter(|scrub| scrub.released)
            .is_some_and(|scrub| self.playback_progress.get(&scrub.progress).is_some_and(|progress| progress.clock == Some(controller)));
        if scrubbed { self.scrub = None; self.rebuild_scene(); }
        if controller == 0 || !position.is_finite() || !duration.is_finite() || !speed.is_finite()
            || position < 0.0 || duration < 0.0 || speed <= 0.0 { return false; }
        let started = Instant::now();
        self.playback_clocks.insert(controller, PlaybackClock { position, duration, playing, speed, started });
        let mut visible = false;
        let mut duration_changed = false;
        let mut changed = false;
        #[cfg(any(feature = "ui-playing", feature = "video", feature = "ui-canvas"))]
        for progress in self.playback_progress.values_mut().filter(|progress| progress.clock == Some(controller)) {
            visible |= progress.visible;
            duration_changed |= progress.duration != duration;
            // Routine updates while playing only correct drift, which the next scheduled frame shows.
            changed |= progress.visible && (!playing || progress.playing != playing
                || progress.speed != speed || progress.duration != duration
                || (progress.current() - position).abs() > PLAYBACK_CLOCK_JUMP);
            progress.position = position; progress.duration = duration; progress.playing = playing;
            progress.speed = speed; progress.started = started;
        }
        if visible && duration_changed { self.rebuild_scene(); }
        changed
    }

    #[cfg(any(feature = "ui-playing", feature = "video"))]
    pub fn remove_playback_clock(&mut self, controller: u64) {
        self.playback_clocks.remove(&controller);
        #[cfg(any(feature = "ui-playing", feature = "video", feature = "ui-canvas"))]
        for progress in self.playback_progress.values_mut().filter(|progress| progress.clock == Some(controller)) {
            progress.position = progress.current();
            progress.playing = false;
        }
    }

    #[cfg(not(any(feature = "ui-playing", feature = "video")))]
    pub fn update_playback_clock(&mut self, _controller: u64, _position: f32, _duration: f32, _playing: bool, _speed: f32) -> bool { false }

    #[cfg(not(any(feature = "ui-playing", feature = "video")))]
    pub fn remove_playback_clock(&mut self, _controller: u64) {}

    pub fn animate_scene(&mut self) -> bool {
        let mut changed = false;
        if self.auto_scroll_bar {
            let alpha = self.scroll_bar_alpha();
            changed |= alpha != self.scene.scroll_bar_alpha;
            self.scene.scroll_bar_alpha = alpha;
        }
        // New image frames only bump `image_revision`, so the renderer refreshes images alone.
        let mut images_changed = false;
        self.image_animations.retain(|key, animation| {
            let id = image_id(key);
            if !visible_image(&self.scene, id) { return true; }
            if let Some(pixels) = animation.advance()
                && let Some(RemoteImageState::Ready { image, .. }) = self.remote_images.get_mut(key)
            {
                image.pixels = pixels;
                image.generation = self.next_image_generation;
                self.next_image_generation = self.next_image_generation.wrapping_add(1).max(1);
                for run in &mut self.scene.images {
                    if run.image.id() == id { run.image = ImageData::Remote(image.clone()); }
                }
                for preloaded in &mut self.scene.preloaded_images {
                    if preloaded.id() == id { *preloaded = ImageData::Remote(image.clone()); }
                }
                for retained in self.retained_images.values_mut() {
                    if retained.id() == id { *retained = ImageData::Remote(image.clone()); }
                }
                self.scene.image_revision = self.scene.image_revision.wrapping_add(1);
                images_changed = true;
            }
            !animation.finished()
        });
        for marquee in self.marquees.values().filter(|_| uses!("marquee")) {
            if !marquee.visible || !marquee_on_screen(&self.scene, marquee) { continue; }
            let offset = (marquee.elapsed() - Marquee::REST).max(0.0) * marquee.speed;
            for copy in 0..2 {
                let run = &mut self.scene.text[marquee.run + copy];
                let x = marquee.x - offset + copy as f32 * marquee.distance;
                changed |= run.rect.x != x;
                run.rect.x = x;
            }
        }
        #[cfg(any(feature = "ui-playing", feature = "video", feature = "ui-canvas"))]
        for progress in self.playback_progress.values_mut().filter(|progress| progress.visible) {
            let current = progress.current();
            if let Some((run, seconds)) = &mut progress.elapsed_label {
                let next = current.max(0.0).floor() as u64;
                if next != *seconds {
                    self.scene.text[*run].text = playback_time(next).into();
                    *seconds = next;
                    changed = true;
                }
            }
            let width = if progress.duration > 0.0 {
                progress.width * (current / progress.duration).clamp(0.0, 1.0)
            } else { 0.0 };
            let quad = &mut self.scene.quads[progress.quad];
            // Whole pixels, as each shade of a partly covered one would take a frame of its own.
            let whole = ((quad.rect.x + width).floor() - quad.rect.x).max(0.0);
            changed |= quad.rect.width != whole;
            quad.rect.width = whole;
        }
        if changed { self.scene.revision = self.scene.revision.wrapping_add(1); }
        changed || images_changed
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn can_present_pointer_move(&self, id: i32, y: f32) -> bool {
        #[cfg(feature = "ui-canvas")]
        if matches!(self.pointers.get(&id), Some(Pointer::CanvasRange(_))) { return true; }
        let Some(Pointer::Content(pointer)) = self.pointers.get(&id) else { return false; };
        // Before dragging starts this includes touch slop, so checking both
        // endpoints conservatively covers the viewport the move can produce.
        let offset = (pointer.start_offset + pointer.start_y - y).clamp(0.0, self.scroll_max);
        self.list_viewports_ready() && self.list_viewports_ready_at(offset)
    }

    pub fn list_viewports_ready(&self) -> bool {
        self.list_viewports_ready_at(self.scroll_offset)
    }

    #[cfg(not(feature = "ui-lists"))]
    fn list_viewports_ready_at(&self, _offset: f32) -> bool { true }

    #[cfg(feature = "ui-lists")]
    fn list_viewports_ready_at(&self, offset: f32) -> bool {
        let Some(clip) = self.scene.scroll_clip else { return true; };
        self.react_list_positions.iter().all(|(id, top)| {
            let Some(metrics) = self.list_metrics.get(id) else { return true; };
            let start = (offset + clip.y - top).max(0.0);
            let end = (offset + clip.y + clip.height - top).min(metrics.total());
            end <= start || (metrics.mounted.contains(&metrics.index_at(start))
                && metrics.mounted.contains(&metrics.index_at((end - 0.5).max(start))))
        })
    }

    pub const fn scroll_offset(&self) -> f32 {
        self.scroll_offset
    }

    pub const fn scroll_max(&self) -> f32 {
        self.scroll_max
    }

    fn apply(&mut self, action: Action) -> bool {
        match action {
            Action::CanvasRange { .. } => false,
            Action::Seek { .. } => false,
            Action::ClearInput { state } => {
                self.state[state.0] = StateValue::String(String::new());
                if self.focused_input == Some(state) {
                    self.focused_input_cursor = 0;
                }
                #[cfg(feature = "text-input")]
                self.text_input_scroll_offsets.remove(&state);
                true
            }
            #[cfg(not(feature = "text-input"))]
            Action::FocusTextInput { .. } => true,
            #[cfg(feature = "text-input")]
            Action::FocusTextInput { state, action } => {
                self.focus_text_input_at_end(state, action);
                true
            }
            Action::Event(event) => self.queue_event(event),
            Action::Back => self.pop_route(),
        }
    }

    fn pop_route(&mut self) -> bool {
        #[cfg(feature = "ui-canvas")]
        self.snapshot_canvas_ranges();
        if let Some((_, event)) = &self.navigation_handler {
            return self.queue_event(event.clone());
        }
        false
    }

    fn set_scroll_offset(&mut self, offset: f32) -> bool {
        if (offset - self.scroll_offset).abs() < f32::EPSILON {
            return false;
        }
        self.scroll_offset = offset;
        self.scene.scroll_offset = offset;
        if self.auto_scroll_bar {
            self.scroll_activity = Some(Instant::now());
            self.scene.scroll_bar_alpha = 1.0;
        }
        let window = self
            .scene
            .scroll_clip
            .map_or(0.0, |clip| clip.height * 0.75);
        if (self.scroll_offset - self.scroll_origin).abs() > window {
            self.relayout_scene();
        }
        true
    }

    fn rebuild_scene(&mut self) {
        #[cfg(feature = "perf")]
        {
            self.perf.full_rebuilds += 1;
        }
        self.back_icon = self
            .navigation_handler
            .as_ref()
            .map(|(icon, _)| icon.clone());
        self.relayout_scene();
    }

    #[cfg(target_arch = "wasm32")]
    pub fn fallback_fonts_changed(&mut self) {
        self.wrapped_text.clear();
        self.reuse = reuse::Reuse::default();
        #[cfg(feature = "ui-lists")]
        for metrics in self.list_metrics.values_mut() {
            metrics.reset_versions();
        }
        self.relayout_scene();
    }

    fn relayout_scene(&mut self) {
        #[cfg(feature = "perf")]
        let (started, trace) = (Instant::now(), PerfTraceSection::new(b"Ink relayout\0"));
        let previous_offset = self.scroll_offset;
        #[cfg(feature = "ui-lists")]
        struct Anchor {
            id: usize,
            key: String,
            index: usize,
            hint: Option<usize>,
            pending_revision: Option<u64>,
            position: f32,
            follow: bool,
        }
        #[cfg(feature = "ui-lists")]
        let mut anchors: Vec<_> = self.react_list_positions.iter().filter_map(|(id, top)| {
            let metrics = self.list_metrics.get(id)?;
            let clip = self.scene.scroll_clip?;
            if *top + metrics.total() < self.scroll_offset + clip.y || *top > self.scroll_offset + clip.y + clip.height {
                return None;
            }
            let index = metrics.index_at(self.scroll_offset + clip.y - top);
            let key = metrics.rows.key(index)?;
            Some(Anchor {
                id: *id,
                key: key.to_owned(),
                index,
                hint: metrics.anchor_hint(index, key),
                pending_revision: metrics.pending_revision(),
                position: top + metrics.offset(index) - self.scroll_offset,
                follow: metrics.follow_end && self.pointers.is_empty()
                    && self.scroll_max - self.scroll_offset <= self.scaled(64.0),
            })
        }).collect();
        #[cfg(feature = "ui-lists")]
        let clip_top = self.scene.scroll_clip.map_or(0.0, |clip| clip.y);
        #[cfg(feature = "ui-lists")]
        anchors.sort_by(|left, right| (left.position - clip_top).abs().total_cmp(&(right.position - clip_top).abs())
            .then_with(|| left.id.cmp(&right.id)));
        self.relayout_scene_inner();
        #[cfg(feature = "ui-lists")]
        for Anchor { id, key, index: old_index, hint, pending_revision, position, follow } in anchors {
            let Some(top) = self.react_list_positions.get(&id) else { continue; };
            let Some(metrics) = self.list_metrics.get(&id) else { continue; };
            if metrics.rows.len() == 0 { continue; }
            let index = match hint {
                Some(index) if metrics.rows.key(index) == Some(&key) => Some(index),
                None if pending_revision == Some(metrics.revision) => None,
                _ => metrics.rows.position(&key),
            }.unwrap_or(old_index.min(metrics.rows.len() - 1));
            let next = if follow { self.scroll_max } else { top + metrics.offset(index) - position }
                .clamp(0.0, self.scroll_max);
            if (next - self.scroll_offset).abs() > 0.5 {
                self.scroll_offset = next;
                self.relayout_scene_inner();
            }
            break;
        }
        // Layout corrections must move the drag origin too, or the next motion undoes them.
        let adjustment = self.scroll_offset - previous_offset;
        for pointer in self.pointers.values_mut() {
            match pointer {
                Pointer::Content(pointer) => pointer.start_offset += adjustment,
                Pointer::EdgeBack(pointer) => pointer.start_offset += adjustment,
                #[cfg(feature = "text-input")]
                Pointer::TextInput(pointer) => pointer.content_offset += adjustment,
                _ => {}
            }
        }

        // Validate against the final layout, after virtualised-list anchor corrections.
        self.pointers.retain(|_, pointer| match pointer {
            Pointer::Content(ContentPointer { dragging: true, .. }) => true,
            Pointer::Content(ContentPointer { target: Some(target), .. })
            | Pointer::EdgeBack(EdgeBackPointer { target: Some(target), .. }) =>
                self.hit_regions.iter().any(|region| region.target == *target),
            #[cfg(feature = "text-input")]
            Pointer::TextInput(pointer) => {
                let input = self.text_inputs.iter().find(|input| input.node == pointer.input.node);
                if let Some(input) = input && !pointer.dragging { pointer.input = *input; }
                input.is_some()
            },
            #[cfg(feature = "ui-canvas")]
            Pointer::CanvasDrag { group, .. } => self.hit_regions.iter().any(|region| region.drag_group == Some(*group)),
            #[cfg(feature = "ui-canvas")]
            Pointer::CanvasRange(pointer) => self.canvas_ranges.contains_key(&pointer.range),
            Pointer::ImagePan(pointer) => self.visible_zoom_images.contains(&pointer.image),
            Pointer::ScrollThumb { .. } | Pointer::ScrollTrack { .. } => self.scene.scroll_bar.is_some(),
            _ => true,
        });

        // Keep only text used by this layout, ready for the next update.
        self.wrapped_text.retain(|_, (_, used)| std::mem::take(used));

        #[cfg(feature = "perf")]
        {
            drop(trace);
            self.perf.relayout_ns += elapsed_ns(started);
        }
    }

    fn relayout_scene_inner(&mut self) {
        self.begin_reuse();
        self.scene.revision = self.scene.revision.wrapping_add(1);
        self.scene.width = self.viewport.width;
        self.scene.height = self.viewport.height;
        #[cfg(feature = "ui-lists")]
        self.react_list_positions.clear();
        self.scene.quads.clear();
        self.scene.lines.clear();
        self.scene.text.clear();
        self.fixed_text_runs.clear();
        self.back_blocked = false;
        self.clear_capture_runs();
        for marquee in self.marquees.values_mut() { marquee.visible = false; }
        #[cfg(any(feature = "ui-playing", feature = "video", feature = "ui-canvas"))]
        for progress in self.playback_progress.values_mut() { progress.visible = false; }
        self.scene.masks.clear();
        self.scene.images.clear();
        self.scene.preloaded_images.clear();
        self.preloaded_images.clear();
        if self.screen_images_ready() {
            for started in self.image_screens.values_mut() { *started = None; }
        }
        self.blocking_images.clear();
        self.visible_image_screens.clear();
        self.visible_retained_images.clear();
        self.pending_images.clear();
        self.scene.camera_portal = None;
        self.scene.map_portal = None;
        self.scene.video_portal = None;
        self.scroll_origin = self.scroll_offset;
        self.scene.scroll_origin = self.scroll_origin;
        self.scene.scroll_offset = self.scroll_offset;
        self.scene.scroll_clip = None;
        self.scene.scroll_bar = None;
        self.hit_regions.clear();
        self.swipe_regions.clear();
        #[cfg(feature = "text-input")]
        self.text_inputs.clear();
        self.visible_images.clear();
        self.visible_zoom_images.clear();
        #[cfg(feature = "ui-canvas")]
        self.reset_canvas_range_layout();
        self.scroll_max = 0.0;
        self.scene.scroll_max = 0.0;
        self.scrolling = false;

        if self.viewport.width == 0 || self.viewport.height == 0 {
            self.pointer_cancel();
            self.finish_reuse();
            return;
        }

        let root = std::mem::replace(&mut self.root, Node::screen(vec![], None, false));
        let auto_focus = self.auto_focus(&root);
        let auto_focus_node = auto_focus.map(|(node, _, _)| node);
        if auto_focus_node != self.auto_focus_node {
            self.auto_focus_node = auto_focus_node;
            self.focused_input = auto_focus.map(|(_, state, _)| state);
            #[cfg(feature = "text-input")]
            if let Some((_, state, action)) = auto_focus {
                self.focus_text_input_at_end(state, action);
            }
        }
        // Keep the native text on blur; switching inputs or screens releases it.
        if self.focused_input.is_some() && self.native_editor_state != self.focused_input {
            self.native_editor_state = None;
        }
        self.clip = Rect {
            x: 0.0,
            y: 0.0,
            width: self.viewport.width as f32,
            height: self.viewport.height as f32,
        };
        self.layout(
            &root,
            Rect {
                x: 0.0,
                y: 0.0,
                width: self.viewport.width as f32,
                height: self.viewport.height.saturating_sub(self.keyboard_inset) as f32,
            },
        );
        self.root = root;
        self.finish_reuse();
        self.image_screens.retain(|id, _| self.visible_image_screens.contains(id));
        self.screen_retained_waits.retain(|id, _| self.visible_image_screens.contains(id));
        self.marquees.retain(|_, marquee| marquee.visible);
        #[cfg(any(feature = "ui-playing", feature = "video", feature = "ui-canvas"))]
        self.playback_progress.retain(|_, progress| progress.visible);
        self.animate_scene();
        self.retained_images.retain(|identity, _| self.visible_retained_images.contains(identity));
        self.sync_visible_images();
        self.image_zooms
            .retain(|identity, _| self.visible_zoom_images.contains(identity));
        #[cfg(feature = "ui-canvas")]
        self.retain_canvas_ranges();
        if self
            .image_pinch
            .is_some_and(|pinch| !self.visible_zoom_images.contains(&pinch.image))
        {
            self.image_pinch = None;
        }
    }

    fn auto_focus(&self, node: &Node) -> Option<(NodeIdentity, StateId, TextInputAction)> {
        if !cfg!(feature = "text-input") || !sets!("autoFocus") { return None; }
        match &*node.kind {
            #[cfg(feature = "text-input")]
            NodeKind::TextInput {
                state,
                action,
                auto_focus: true,
                ..
            } => Some((node.identity, *state, *action)),
            #[cfg(feature = "ui-messages")]
            NodeKind::ConversationComposer { children, .. }
            | NodeKind::Message { children, .. }
            | NodeKind::MessageQuote { children, .. } => {
                children.iter().find_map(|child| self.auto_focus(child))
            },
            NodeKind::LinkPreview { children, .. }
            | NodeKind::RowTitle { children, .. }
            | NodeKind::Pressable { children, .. }
            | NodeKind::Row { children, .. }
            | NodeKind::Stack { children, .. } => {
                children.iter().find_map(|child| self.auto_focus(child))
            },
            #[cfg(feature = "ui-lists")]
            NodeKind::MediaGridRow { children }
            | NodeKind::ReactList { children, .. } => {
                children.iter().find_map(|child| self.auto_focus(child))
            },
            #[cfg(feature = "ui-playing")]
            NodeKind::PlayingTransport { children, .. } => {
                children.iter().find_map(|child| self.auto_focus(child))
            },
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            NodeKind::PlayingLayout { children, .. } => {
                children.iter().find_map(|child| self.auto_focus(child))
            },
            NodeKind::Screen(screen) => screen.children.iter().chain(&screen.overlay).find_map(|child| self.auto_focus(child)),
            NodeKind::Tabs { value, tabs, .. } => self
                .active_tab_index(value, tabs.len())
                .and_then(|active| self.auto_focus(&tabs[active].screen)),
            #[cfg(feature = "ui-canvas")]
            NodeKind::Canvas { .. } => None,
            NodeKind::Text { .. }
            | NodeKind::Button { .. }
            | NodeKind::Field { .. }
            | NodeKind::Icon { .. }
            | NodeKind::Image { .. }
            | NodeKind::PitchIndicator { .. }
            | NodeKind::CaptureReadout { .. }
            | NodeKind::Toggle { .. } => None,
            #[cfg(feature = "ui-lists")]
            NodeKind::MediaCell { .. } => None,
            #[cfg(feature = "text-input")]
            NodeKind::TextInput { .. } => None,
            #[cfg(feature = "camera")]
            NodeKind::CameraPreview { .. } => None,
            #[cfg(feature = "video")]
            NodeKind::VideoView { .. } => None,
            #[cfg(feature = "maps")]
            NodeKind::MapView { .. } => None,
            #[cfg(feature = "ui-playing")]
            NodeKind::PlayingLabel { .. } => None,
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            NodeKind::PlayingProgress { .. } => None,
        }
    }

    fn measure(&mut self, node: &Node, available: Rect) -> MeasuredSize {
        #[cfg(feature = "perf")]
        let started = (self.measure_depth == 0).then(Instant::now);
        #[cfg(feature = "perf")]
        let trace = (self.measure_depth == 0).then(|| PerfTraceSection::new(b"Ink measure\0"));
        #[cfg(feature = "perf")]
        {
            self.measure_depth += 1;
        }
        let measured = self.measure_reused(node, available);
        #[cfg(feature = "perf")]
        {
            self.measure_depth -= 1;
            drop(trace);
            if let Some(started) = started {
                self.perf.measure_ns += elapsed_ns(started);
            }
        }
        measured
    }

    fn measure_inner(&mut self, node: &Node, available: Rect) -> MeasuredSize {
        #[cfg(feature = "perf")]
        { self.perf.nodes_measured += 1; }
        match &*node.kind {
            NodeKind::Stack { axis: Axis::Horizontal, .. } if !horizontal_stacks() => MeasuredSize { width: 0.0, height: 0.0 },
            #[cfg(feature = "ui-canvas")]
            NodeKind::Canvas { width, height, .. } => {
                let scale = self.viewport.scale.min(available.width / width).min(available.height / height);
                MeasuredSize { width: width * scale, height: height * scale }
            }
            #[cfg(feature = "ui-lists")]
            NodeKind::MediaGridRow { .. } => MeasuredSize { width: available.width, height: available.width / 3.0 },
            #[cfg(feature = "ui-lists")]
            NodeKind::MediaCell { .. } => MeasuredSize { width: available.width, height: available.width },
            #[cfg(feature = "ui-lists")]
            NodeKind::ReactList { children, start, rows, revision, gap, follow_end } => {
                let mut metrics = self.list_metrics.remove(&node.identity.0).unwrap_or_default();
                metrics.prepare(rows, *revision, available.width, self.scaled(*gap), self.scaled(40.0));
                metrics.mounted = *start..*start + children.len();
                metrics.follow_end = *follow_end;
                for (index, child) in children.iter().enumerate() {
                    if start + index < rows.len() {
                        let size = self.measure(child, Rect { height: f32::INFINITY, ..available });
                        metrics.measure(start + index, size.height.max(1.0));
                    }
                }
                let height = metrics.total();
                self.list_metrics.insert(node.identity.0, metrics);
                MeasuredSize { width: available.width, height }
            },
            #[cfg(feature = "ui-messages")]
            NodeKind::Message { children, .. } => {
                let width = available.width * 0.85;
                let size = children.first().map(|child| self.measure(child, Rect { width, ..available })).unwrap_or_default();
                MeasuredSize { width: available.width, height: size.height }
            },
            NodeKind::LinkPreview { children, .. } => {
                let width = available.width.min(self.scaled(220.0));
                let mut height = self.scaled(16.0);
                for (index, child) in children.iter().enumerate() {
                    let inset = if index + 1 == children.len() { self.scaled(20.0) } else { 0.0 };
                    height += self.measure(child, Rect { width: (width - inset).max(0.0), ..available }).height;
                }
                MeasuredSize { width, height: height.min(available.height) }
            }
            #[cfg(feature = "ui-messages")]
            NodeKind::MessageQuote { children } => {
                let inset = self.scaled(10.0);
                let size = children.first().map(|child| self.measure(child, Rect { width: (available.width - inset).max(0.0), ..available })).unwrap_or_default();
                MeasuredSize { width: (size.width + inset).min(available.width), height: size.height }

            },
            #[cfg(feature = "ui-messages")]
            NodeKind::ConversationComposer { children } => {
                let width = (available.width - self.scaled(40.0 * (children.len() - 1) as f32)).max(0.0);
                let height = children.iter().map(|child| self.measure(child, Rect { width, ..available }).height).fold(0.0, f32::max);
                MeasuredSize { width: available.width, height }
            },
            NodeKind::Pressable { children, .. } => children.first().map(|child| self.measure(child, available)).unwrap_or_default(),
            #[cfg(feature = "ui-playing")]
            NodeKind::PlayingTransport { children, .. } => MeasuredSize {
                width: available.width,
                height: children.iter().map(|child| self.measure(child, available).height).fold(0.0, f32::max),
            },
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            NodeKind::PlayingProgress { style, .. } => MeasuredSize {
                width: available.width,
                height: self.scaled(6.0) + if *style == ProgressStyle::Bar { 0.0 } else { self.scaled(1.0) + self.text_line_height(12.0) },
            },
            NodeKind::PitchIndicator { .. } => MeasuredSize { width: available.width, height: self.scaled(40.0) },
            NodeKind::CaptureReadout { kind, .. } => MeasuredSize { width: available.width, height: self.text_line_height(kind.size()) },
            NodeKind::Row { children, has_image, .. } => {
                let image_width = if *has_image { self.scaled(65.0).min(available.width) } else { 0.0 };
                let text = children.last().map(|child| self.measure(child, Rect { width: (available.width - image_width).max(0.0), ..available })).unwrap_or_default();
                MeasuredSize { width: available.width, height: text.height.max(self.scaled(50.0)).min(available.height) }
            }
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            NodeKind::PlayingLayout { .. } => MeasuredSize {
                width: available.width,
                height: available.height,
            },
            NodeKind::Screen(_)
            | NodeKind::Tabs { .. } => MeasuredSize {
                width: available.width,
                height: available.height,
            },
            NodeKind::Stack {
                children,
                axis,
                gap,
                ..
            } => {
                let gap = self.scaled(gap.unwrap_or_default());
                match axis {
                    Axis::Vertical => {
                        let measured = self.measure_vertical_children(children, available);
                        let entries = measured.len();
                        MeasuredSize {
                            width: measured
                                .iter()
                                .map(|measure| measure.width)
                                .fold(0.0, f32::max)
                                .min(available.width),
                            height: (measured.iter().map(|measure| measure.height).sum::<f32>()
                                + gap * entries.saturating_sub(1) as f32)
                                .min(available.height),
                        }
                    }
                    Axis::Horizontal => {
                        let measured = self.measure_horizontal_children(children, gap, available);
                        MeasuredSize {
                            width: (measured.iter().map(|size| size.width).sum::<f32>()
                                + gap * children.len().saturating_sub(1) as f32)
                                .min(available.width),
                            height: measured
                                .iter()
                                .map(|size| size.height)
                                .fold(0.0, f32::max)
                                .min(available.height),
                        }
                    }
                }
            }
            NodeKind::RowTitle { text, size, max_lines, .. } => {
                let lines = self.wrap_inset_text(text, self.scaled_font(*size), available.width, *max_lines, TextStyle::default(), &[], self.scaled(*size + 6.0));
                MeasuredSize { width: available.width, height: (self.text_line_height(*size) * lines.len() as f32).min(available.height) }
            }
            #[cfg(feature = "ui-playing")]
            NodeKind::PlayingLabel { text, size } => MeasuredSize {
                width: self.text_width(text, self.scaled_font(*size)).min(available.width),
                height: self.text_line_height(*size).min(available.height),
            },
            NodeKind::Text {
                width,
                text,
                font_size,
                align,
                max_lines,
                style,
                links,
                line_height,
                scroll,
                ..
            } => {
                let size = font_size.unwrap_or(DEFAULT_TEXT_SIZE);
                let font_size = self.scaled_font(size);
                let fixed_width = width.map(|width| self.scaled(width.max(0.0)).min(available.width));
                if *scroll {
                    return MeasuredSize {
                        width: fixed_width.unwrap_or_else(|| styled_text_width(text, font_size, *style)).min(available.width),
                        height: self.line_height(size, *line_height).min(available.height),
                    };
                }
                if let Some(width) = fixed_width
                    && *max_lines == Some(1)
                {
                    return MeasuredSize {
                        width,
                        height: self.line_height(size, *line_height).min(available.height),
                    };
                }
                let lines = self.wrap_linked_text(text, font_size, fixed_width.unwrap_or(available.width), *max_lines, *style, links);
                let line_height = self.line_height(size, *line_height);
                MeasuredSize {
                    width: fixed_width.unwrap_or_else(|| {
                        if uses!("justify") && *align == TextAlign::Justify && lines.iter().any(|line| line.wrapped) {
                            available.width
                        } else {
                            lines.iter().map(|line| line.width).fold(0.0, f32::max)
                        }
                    }).min(available.width),
                    height: (line_height * lines.len() as f32).min(available.height),
                }
            }
            #[cfg(feature = "text-input")]
            NodeKind::TextInput { state, action, prefix, suffix, .. } => MeasuredSize {
                width: available.width,
                height: if *action == TextInputAction::Return {
                    let value = match self.state.get(state.0) { Some(StateValue::String(value)) => value.as_str(), _ => "" };
                    let (prefix_width, suffix_width) = self.input_affix_widths(prefix, suffix, available.width);
                    let lines = self.native_editor_lines.as_ref()
                        .filter(|(id, text, _)| id == state && text == value)
                        .map(|(_, _, lines)| *lines)
                        .unwrap_or_else(|| self.input_lines(value, (available.width - prefix_width - suffix_width - self.scaled(1.0)).max(0.0)).len())
                        .clamp(1, TEXT_INPUT_MAX_LINES);
                    let line_height = self.scaled(TEXT_INPUT_HEIGHT - TEXT_INPUT_BOTTOM_PADDING);
                    let line_height = if self.native_editor_state == Some(*state) { line_height.round() } else { line_height };
                    (line_height * lines as f32 + self.scaled(TEXT_INPUT_BOTTOM_PADDING)).min(available.height)
                } else { self.scaled(TEXT_INPUT_HEIGHT).min(available.height) },
            },
            NodeKind::Button { label, icon, .. } => {
                let font_size = self.scaled_font(DEFAULT_TEXT_SIZE);
                let icon_width = icon
                    .as_ref()
                    .map(|_| self.scaled(if label.is_empty() { BUTTON_HEIGHT } else { BUTTON_ICON_SIZE + BUTTON_ICON_GAP }))
                    .unwrap_or_default();
                MeasuredSize {
                    width: (self.text_width(label, font_size).ceil() + 1.0 + icon_width)
                        .min(available.width),
                    height: self.scaled(BUTTON_HEIGHT).min(available.height),
                }
            }
            NodeKind::Field { label, value, .. } => {
                let label_width = self.text_width(label, self.scaled_font(FIELD_LABEL_SIZE));
                let lines = self.wrap_text(value, self.scaled_font(DEFAULT_TEXT_SIZE), available.width, None, TextStyle::default());
                let value_width = lines.iter().map(|line| line.width).fold(0.0, f32::max);
                let value_height = self.text_line_height(DEFAULT_TEXT_SIZE) * lines.len() as f32;
                MeasuredSize {
                    width: label_width.max(value_width).ceil().min(available.width),
                    height: (self.scaled(FIELD_LABEL_HEIGHT) + value_height).min(available.height),
                }
            }
            NodeKind::Icon { size, bounds, .. } => {
                let size = self.scaled(if *size > 0.0 {
                    *size
                } else {
                    DEFAULT_ICON_SIZE
                });
                MeasuredSize {
                    width: (size * bounds.map_or(1.0, |bounds| bounds.width)).min(available.width),
                    height: (size * bounds.map_or(1.0, |bounds| bounds.height)).min(available.height),
                }
            }
            NodeKind::Image {
                support,
                looping,
                source,
                bleed,
                fill_width,
                width,
                height,
                fit,
                ..
            } => {
                let measured_width = if *bleed {
                    self.viewport.width as f32
                } else if *fill_width {
                    available.width
                } else {
                    self.scaled(*width).min(available.width)
                };
                let code_height = match source {
                    ImageSource::Native(module, url) if module == "barcode" => {
                        let pixels = measured_width.ceil().max(1.0) as u32;
                        let key = RemoteImageKey { support: *support, module: module.clone(), url: url.clone(), width: pixels, height: pixels, fit: *fit, looping: *looping };
                        match self.remote_images.get(&key) {
                            Some(RemoteImageState::Ready { image, .. }) => Some(measured_width * image.height as f32 / image.width as f32),
                            _ => None,
                        }
                    }
                    _ => None,
                };
                MeasuredSize {
                    width: measured_width,
                    height: if let Some(height) = code_height {
                        height.min(available.height)
                    } else if *bleed || *fill_width {
                        (measured_width * height / width).min(available.height)
                    } else {
                        self.scaled(*height).min(available.height)
                    },
                }
            }
            #[cfg(feature = "camera")]
            NodeKind::CameraPreview { .. } => MeasuredSize {
                width: available.width,
                height: if available.height.is_finite() {
                    available.height
                } else {
                    (self.viewport.height as f32 - available.y).max(0.0)
                },
            },
            #[cfg(feature = "video")]
            NodeKind::VideoView { .. } => MeasuredSize {
                width: available.width,
                height: if available.height.is_finite() {
                    available.height
                } else {
                    (self.viewport.height as f32 - available.y).max(0.0)
                },
            },
            #[cfg(feature = "maps")]
            NodeKind::MapView { .. } => MeasuredSize {
                width: available.width,
                height: if available.height.is_finite() {
                    available.height
                } else {
                    (self.viewport.height as f32 - available.y).max(0.0)
                },
            },
            NodeKind::Toggle { label, subtitle, .. } => {
                let width = (available.width
                    - self.scaled(TOGGLE_START + TOGGLE_ICON_SIZE + TOGGLE_LINE_WIDTH + TOGGLE_LABEL_GAP))
                    .max(0.0);
                let lines = self.wrap_text(label, self.scaled_font(DEFAULT_TEXT_SIZE), width, None, TextStyle::default());
                MeasuredSize {
                    width: available.width,
                    height: (self.text_line_height(DEFAULT_TEXT_SIZE) * lines.len() as f32
                        + if subtitle.is_some() { self.text_line_height(16.0) } else { 0.0 })
                        .max(self.scaled(TOGGLE_HEIGHT))
                        .min(available.height),
                }
            },
        }
    }

    fn measure_vertical_children(
        &mut self,
        children: &[Node],
        available: Rect,
    ) -> Vec<MeasuredSize> {
        children
            .iter()
            .map(|child| self.measure(child, available))
            .collect()
    }

    fn layout(&mut self, node: &Node, rect: Rect) {
        self.layout_node(node, rect, true);
    }

    #[inline]
    fn layout_node(&mut self, node: &Node, rect: Rect, screen_bottom_inset: bool) {
        let previous = std::mem::replace(&mut self.layout_owner, node.identity);
        self.layout_reused(node, rect, screen_bottom_inset);
        self.layout_owner = previous;
    }

    fn layout_node_inner(&mut self, node: &Node, rect: Rect, screen_bottom_inset: bool) {
        let visible = rect.intersection(self.clip);
        if self.scrolling
            && !match &*node.kind {
                NodeKind::Screen(_) | NodeKind::Stack { .. } | NodeKind::Tabs { .. } => true,
                #[cfg(feature = "ui-lists")]
                NodeKind::MediaGridRow { .. } | NodeKind::MediaCell { .. } | NodeKind::ReactList { .. } => true,
                _ => false,
            }
            && (visible.width == 0.0 || visible.height == 0.0)
        {
            return;
        }
        match &*node.kind {
            NodeKind::Stack { axis: Axis::Horizontal, .. } if !horizontal_stacks() => {}
            #[cfg(feature = "ui-canvas")]
            NodeKind::Canvas { width, height, drawings } => self.layout_canvas(node.identity, *width, *height, drawings, rect),
            #[cfg(feature = "ui-lists")]
            NodeKind::MediaGridRow { children } => {
                let size = rect.width / 3.0;
                for (column, child) in children.iter().enumerate() {
                    self.layout(child, Rect { x: rect.x + column as f32 * size, y: rect.y, width: size, height: size });
                }
            },
            #[cfg(feature = "ui-lists")]
            NodeKind::MediaCell { support, source, selected, dimmed, video, check, play, action, long_action } => {
                self.layout_media_preview(*support, source, rect);
                self.layout_image(*support, node.identity, source, None, ImageFit::Cover, false, false, false, None, None, None, false, rect);
                if let Some(action) = action { self.push_press_region(rect, action.clone(), long_action.clone()); }
                if *selected {
                    self.scene.masks.push(MaskRun {
                        mask: Mask::solid(), rect, clip: self.clip,
                        colour: Colour { alpha: 0.5, ..Colour::BLACK }, scrolling: self.scrolling,
                    });
                    let size = self.scaled(36.0).min(rect.width / 2.0);
                    self.scene.masks.push(MaskRun {
                        mask: check.clone(), rect: Rect {
                            x: rect.x + (rect.width - size) / 2.0, y: rect.y + (rect.height - size) / 2.0,
                            width: size, height: size,
                        }, clip: self.clip, colour: Colour::WHITE, scrolling: self.scrolling,
                    });
                }
                if *video {
                    let size = self.scaled(24.0).min(rect.width / 3.0);
                    let inset = self.scaled(6.0);
                    let x = rect.x + inset;
                    let y = rect.y + rect.height - size - inset;
                    self.scene.masks.push(MaskRun { mask: play.clone(), rect: Rect {
                        x, y, width: size, height: size },
                        clip: self.clip, colour: Colour::WHITE, scrolling: self.scrolling });
                }
                if *dimmed {
                    // Blending is linear, so this leaves about a fifth of the perceived brightness.
                    self.scene.masks.push(MaskRun {
                        mask: Mask::solid(), rect, clip: self.clip,
                        colour: Colour { alpha: MEDIA_DIMMED_ALPHA, ..Colour::BLACK }, scrolling: self.scrolling,
                    });
                }
            },
            #[cfg(feature = "ui-lists")]
            NodeKind::ReactList { children, start, gap, .. } => {
                self.react_list_positions.insert(node.identity.0, rect.y + self.scroll_origin);
                let Some(metrics) = self.list_metrics.get(&node.identity.0) else { return; };
                let offsets: Vec<_> = (*start..=(*start + children.len()).min(metrics.rows.len()))
                    .map(|row| metrics.offset(row)).collect();
                let count = metrics.rows.len();
                for (index, child) in children.iter().enumerate() {
                    let row = start + index;
                    if index + 1 >= offsets.len() { break; }
                    let gap = if row + 1 < count { self.scaled(*gap) } else { 0.0 };
                    self.layout(child, Rect {
                        y: rect.y + offsets[index],
                        height: (offsets[index + 1] - offsets[index] - gap).max(0.0),
                        ..rect
                    });
                }

            },

            #[cfg(feature = "ui-messages")]
            NodeKind::ConversationComposer { children } => {
                let side = self.scaled(28.0);
                let gap = self.scaled(12.0);
                for (index, child) in children.iter().enumerate() {
                    let (x, width) = match (children.len(), index) {
                        (2, 0) => (rect.x, (rect.width - side - gap).max(0.0)),
                        (3, 0) => (rect.x, side),
                        (3, 1) => (rect.x + side + gap, (rect.width - (side + gap) * 2.0).max(0.0)),
                        _ => (rect.x + rect.width - side, side),
                    };
                    let size = self.measure(child, Rect { width, ..rect });
                    let child_rect = Rect { x, y: rect.y + (rect.height - size.height) / 2.0, width, height: size.height };
                    #[cfg(feature = "text-input")]
                    if let NodeKind::TextInput { placeholder, state, action, mode, prefix, suffix, clear, .. } = &*child.kind {
                        self.layout_text_input(placeholder, *state, *action, *mode, prefix, suffix, clear,
                            Rect { width: width + side + gap, ..child_rect }, side + gap);
                        continue;
                    }
                    {
                        let first_hit = self.hit_regions.len();
                        self.layout(child, child_rect);
                        if children.len() == 3 && index == 2 {
                            for hit in &mut self.hit_regions[first_hit..] { hit.preserve_input = true; }
                            self.reuse.invalidate_hits(first_hit..self.hit_regions.len());
                        }
                    }
                }
            },
            #[cfg(feature = "ui-messages")]
            NodeKind::Message { children, outgoing } => {
                if let Some(child) = children.first() {
                    let max_width = rect.width * 0.85;
                    let size = self.measure(child, Rect { width: max_width, ..rect });
                    let width = size.width.ceil().min(max_width);
                    self.layout(child, Rect { x: if *outgoing { rect.x + rect.width - width } else { rect.x }, width, ..rect });
                }
            },
            NodeKind::LinkPreview { children, .. } => {
                let mut y = rect.y;
                for (index, child) in children.iter().enumerate() {
                    let info = index + 1 == children.len();
                    let inset = if info { self.scaled(10.0) } else { 0.0 };
                    if info { y += self.scaled(8.0); }
                    let area = Rect { x: rect.x + inset, y, width: (rect.width - inset * 2.0).max(0.0), height: (rect.y + rect.height - y).max(0.0) };
                    let size = self.measure(child, area);
                    self.layout(child, Rect { height: size.height, ..area });
                    y += size.height;
                }
            }
            #[cfg(feature = "ui-messages")]
            NodeKind::MessageQuote { children } => {
                let inset = self.scaled(10.0);
                self.scene.quads.push(Quad { rect: Rect { width: self.scaled(2.0), ..rect }, clip: self.clip, colour: self.scene.colour(Colour::WHITE), scrolling: self.scrolling });
                if let Some(child) = children.first() { self.layout(child, Rect { x: rect.x + inset, width: (rect.width - inset).max(0.0), ..rect }); }
            },
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            NodeKind::PlayingLayout { children, centred, hide_controls, bleed } => {
                let inset = self.scaled(CONTENT_INSET_START);
                let body = Rect { x: rect.x + inset, width: (rect.width - inset * 2.0).max(0.0), ..rect };
                let footer = self.measure(&children[1], body);
                let bottom = rect.y + rect.height - self.scaled(CONTENT_BOTTOM);
                if !hide_controls {
                    self.layout(&children[1], Rect { y: bottom - footer.height, height: footer.height, ..body });
                }
                let content = if *bleed { rect } else { body };
                let available = Rect { height: (bottom - footer.height - self.scaled(12.0) - content.y).max(0.0), ..content };
                let size = self.measure(&children[0], available);
                let y = available.y + if *centred { (available.height - size.height).max(0.0) / 2.0 } else { 0.0 };
                self.layout(&children[0], Rect { y, height: size.height, ..available });
            },
            #[cfg(feature = "ui-playing")]
            NodeKind::PlayingTransport { children, loading } => {
                for (index, child) in children.iter().enumerate() {
                    if *loading && index != 1 {
                        continue;
                    }
                    let slot = rect.width / children.len() as f32;
                    let size = self.measure(child, Rect { width: slot, ..rect });
                    let x = if children.len() == 1 {
                        rect.x + (rect.width - size.width) / 2.0
                    } else {
                        let fraction = index as f32 / (children.len() - 1) as f32;
                        rect.x + fraction * (rect.width - size.width)
                    };
                    if index == 1 && *loading {
                        let font_size = self.scaled_font(14.0);
                        self.scene.text.push(TextRun {
                            text: "Loading...".into(),
                            rect: Rect { y: rect.y + (rect.height - font_size) / 2.0, height: font_size, ..rect },
                            clip: rect.intersection(self.clip), font_size,
                            colour: self.scene.colour(Colour::WHITE),
                            align: TextAlign::Centre, style: TextStyle::default(), scrolling: self.scrolling,
                        });
                    } else {
                        self.layout(child, Rect { x, y: rect.y + (rect.height - size.height) / 2.0, width: size.width, height: size.height });
                    }
                }
            },
            NodeKind::RowTitle { children, text, size, max_lines, .. } => {
                let inset = self.scaled(*size + 6.0);
                let line_height = self.text_line_height(*size);
                let lines = self.wrap_inset_text(text, self.scaled_font(*size), rect.width, *max_lines, TextStyle::default(), &[], inset);
                if let Some(icon) = children.first() {
                    let size = self.scaled(*size);
                    self.layout(icon, Rect { y: rect.y + (line_height - size) / 2.0, width: size, height: size, ..rect });
                }
                for (index, line) in lines.iter().enumerate() {
                    let inset = if index == 0 { inset } else { 0.0 };
                    self.layout_text_lines(std::slice::from_ref(line), *size, None, TextAlign::Start, TextStyle::default(), false, Rect {
                        x: rect.x + inset, y: rect.y + index as f32 * line_height,
                        width: (rect.width - inset).max(0.0), height: line_height.min((rect.height - index as f32 * line_height).max(0.0)),
                    });
                }
            }
            #[cfg(feature = "ui-playing")]
            NodeKind::PlayingLabel { text, size } => {
                let font_size = self.scaled_font(*size);
                self.layout_marquee(node.identity, text, font_size, TextStyle::default(), TextAlign::Centre, rect);
            },
            NodeKind::Pressable { children, action, long_action, selected, haptic, gestures } => {
                if *selected {
                    let height = self.control_line_height();
                    self.scene.quads.push(Quad {
                        rect: Rect { x: rect.x - self.scaled(3.0), y: rect.y + rect.height + self.scaled(5.0), width: rect.width + self.scaled(6.0), height },
                        clip: self.clip, colour: self.scene.colour(Colour::WHITE), scrolling: self.scrolling,
                    });
                }
                if let Some(node) = gestures.swipe && let Some(support) = supported!("gestures") {
                    self.swipe_regions.push(SwipeRegion {
                        _support: support, node, rect: rect.intersection(self.clip), directions: SwipeDirections::ALL, image: false,
                    });
                }
                // The long press rides on a press region. Without a tap handler, a tap sends an
                // onPress that JavaScript ignores and gives no haptic.
                let taps = action.is_some() || gestures.double_action.is_some();
                let tap = action.as_ref().or(gestures.double_action.as_ref()).cloned().or_else(|| match long_action {
                    Some(Action::Event(event)) => Some(react::event(event.source, prop!("onPress"), Vec::new())),
                    _ => None,
                });
                if let Some(action) = tap.as_ref() {
                    let hit = if children.first().is_some_and(|child| matches!(*child.kind, NodeKind::Icon { .. })) {
                        let width = rect.width.max(self.scaled(52.0));
                        let height = rect.height.max(self.scaled(52.0));
                        Rect { x: rect.x - (width - rect.width) / 2.0, y: rect.y - (height - rect.height) / 2.0, width, height }
                    } else { rect };
                    let start = self.hit_regions.len();
                    self.push_press_region(hit, action.clone(), long_action.clone());
                    for region in &mut self.hit_regions[start..] {
                        region.haptic = *haptic && taps;
                        region.long_haptic = *haptic;
                        region.taps = taps;
                        region.double_action = gestures.double_action.clone();
                    }
                }
                if let Some(child) = children.first() { self.layout(child, rect); }
            }
            NodeKind::CaptureReadout { controller, kind, .. } => self.layout_capture(*controller, *kind, rect),
            NodeKind::PitchIndicator { cents, .. } => {
                let active = cents.map(|value| {
                    if value.abs() <= 5.0 { 12.0 } else { (value + 50.0) / 100.0 * 24.0 }
                });
                let width = self.scaled(2.0).min(rect.width);
                for tick in 0..25 {
                    let height = self.scaled(if tick == 12 { 40.0 } else { 16.0 });
                    self.scene.quads.push(Quad {
                        rect: Rect {
                            x: rect.x + (rect.width - width) * tick as f32 / 24.0,
                            y: rect.y + (rect.height - height) / 2.0,
                            width, height,
                        },
                        clip: self.clip,
                        colour: self.scene.colour(if active.is_some_and(|value| tick as f32 <= value) { Colour::WHITE } else { Colour::MUTED }),
                        scrolling: self.scrolling,
                    });
                }
            }
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            NodeKind::PlayingProgress { style: ProgressStyle::Space, .. } => {}
            #[cfg(any(feature = "ui-playing", feature = "video"))]
            NodeKind::PlayingProgress { position, duration, playing, seek, style, clock, speed } => {
                let anchor = clock.and_then(|id| self.playback_clocks.get(&id)).cloned();
                let scrub = self.scrub.filter(|scrub| scrub.progress == node.identity).map(|scrub| scrub.position);
                let position = scrub.as_ref().or(anchor.as_ref().map(|value| &value.position)).unwrap_or(position);
                let duration = anchor.as_ref().map(|value| &value.duration).unwrap_or(duration);
                let playing = if scrub.is_some() { &false } else { anchor.as_ref().map(|value| &value.playing).unwrap_or(playing) };
                let speed = anchor.as_ref().map(|value| value.speed).unwrap_or(*speed);
                let bar = Rect { height: self.scaled(6.0), ..rect };
                let ratio = if *duration > 0.0 { (position / duration).clamp(0.0, 1.0) } else { 0.0 };
                for (width, height) in [(rect.width, self.scaled(2.0)), (rect.width * ratio, self.scaled(6.0))] {
                    self.scene.quads.push(Quad { rect: Rect { y: bar.y + (bar.height - height) / 2.0, width, height, ..bar }, clip: self.clip, colour: self.scene.colour(Colour::WHITE), scrolling: self.scrolling });
                }
                let quad = self.scene.quads.len() - 1;
                let progress = self.playback_progress.entry(node.identity).or_insert_with(|| PlaybackProgress {
                    position: *position, duration: *duration, playing: *playing, looping: false, clock: *clock, speed,
                    started: Instant::now(), quad, width: rect.width, visible: true,
                    elapsed_label: None,
                });
                if (progress.position, progress.duration, progress.playing, progress.speed) != (*position, *duration, *playing, speed) {
                    progress.position = *position;
                    progress.duration = *duration;
                    progress.playing = *playing;
                    progress.started = Instant::now();
                }
                progress.clock = *clock;
                progress.speed = speed;
                if let Some(anchor) = anchor.as_ref().filter(|_| scrub.is_none()) { progress.started = anchor.started; }
                progress.quad = quad;
                progress.width = rect.width;
                progress.visible = true;
                progress.elapsed_label = None;
                let current = progress.current().max(0.0).floor() as u64;
                let label = Rect { y: rect.y + self.scaled(7.0), height: self.text_line_height(12.0), ..rect };
                match style {
                    ProgressStyle::Bar | ProgressStyle::Space => {}
                    ProgressStyle::Times => {
                        let run = self.scene.text.len();
                        self.layout_text(&playback_time(current), Some(12.0), TextAlign::Start, Some(1), TextStyle::tabular(true), label);
                        let elapsed_run = (self.scene.text.len() > run).then_some((run, current));
                        self.layout_text(&playback_time(duration.max(0.0).floor() as u64), Some(12.0), TextAlign::End, Some(1), TextStyle::tabular(true), label);
                        self.playback_progress.get_mut(&node.identity).unwrap().elapsed_label = elapsed_run;
                    }
                    ProgressStyle::Labels(text) => {
                        self.layout_text(&text[0], Some(12.0), TextAlign::Start, Some(1), TextStyle::tabular(true), label);
                        self.layout_text(&text[1], Some(12.0), TextAlign::End, Some(1), TextStyle::tabular(true), label);
                    }
                }
                if *seek && *duration > 0.0 {
                    self.push_hit_region(Rect { y: bar.y - self.scaled(15.0), height: self.scaled(36.0), ..bar }, Action::Seek { id: node.identity.0, left: rect.x, width: rect.width, duration: *duration });
                }
            },
            NodeKind::Row { children, has_image, selected, action, long_action, .. } => {
                let image_width = if *has_image { self.scaled(65.0).min(rect.width) } else { 0.0 };
                if *has_image {
                    if let Some(image) = children.first() {
                        let size = self.scaled(50.0).min(rect.width);
                        self.layout(image, Rect { width: size, height: size, y: rect.y + (rect.height - size) / 2.0, ..rect });
                    }
                }
                if let Some(text) = children.last() {
                    let available = Rect { x: rect.x + image_width, width: (rect.width - image_width).max(0.0), ..rect };
                    let size = self.measure(text, available);
                    let top = rect.y + (rect.height - size.height) / 2.0;
                    self.layout(text, Rect { y: top, height: size.height, ..available });
                    if *selected {
                        let height = self.control_line_height();
                        let width = self.row_text_width(text, available.width);
                        self.scene.quads.push(Quad {
                            rect: Rect { x: available.x, y: (top + size.height + self.scaled(4.0)).round(), width, height },
                            clip: self.clip, colour: self.scene.colour(Colour::WHITE), scrolling: self.scrolling,
                        });
                    }
                }
                if let Some(action) = action { self.push_press_region(rect, action.clone(), long_action.clone()); }
            }
            NodeKind::Screen(screen) => {
                let ScreenNode {
                    children,
                    overlay,
                    title,
                    centred,
                    footer,
                    pinned_header,
                    header_gap,
                    gap,
                    pinned_footer,
                    back,
                    wide,
                    left_action,
                    right_action,
                    media_picker,
                    bottom_inset,
                    background,
                    auto_scroll_bar,
                    action_bar,
                    immersive,
                    title_action,
                    overlay_bars,
                } = screen.as_ref();
                if let Some(colour) = background {
                    self.scene.quads.push(Quad {
                        rect, clip: self.clip, colour: self.scene.colour(*colour), scrolling: false,
                    });
                }
                self.back_blocked = sets!("back") && !back;
                self.visible_image_screens.insert(node.identity);
                let waiting = self.image_screens.get(&node.identity) != Some(&None);
                let pending_start = self.pending_images.len();
                let image_start = self.scene.images.len();
                self.layout_screen(
                    children,
                    overlay,
                    title.as_deref(),
                    *centred,
                    footer,
                    *pinned_header,
                    *header_gap,
                    *gap,
                    *pinned_footer,
                    *wide,
                    left_action.as_ref(),
                    right_action.as_ref(),
                    *media_picker,
                    screen_bottom_inset && *bottom_inset,
                    *auto_scroll_bar,
                    action_bar,
                    *immersive,
                    title_action.as_ref(),
                    *overlay_bars,
                    rect,
                );
                // A retained image loading a new source, such as a changed cover, waits like a new screen.
                let retained = self.pending_images[pending_start..].iter().find(|image| image.retained).map(|image| image.key.clone());
                let replacing = match retained {
                    Some(key) => self.screen_retained_waits.insert(node.identity, key.clone()) != Some(key),
                    None => { self.screen_retained_waits.remove(&node.identity); false }
                };
                if (waiting || replacing) && (self.scene.images.len() > image_start || self.pending_images.len() > pending_start) {
                    let blocking: Vec<_> = self.pending_images[pending_start..].iter()
                        .filter(|image| pending_image_on_screen(&self.scene, image))
                        .map(|image| image.key.clone()).collect();
                    let ready = !blocking.iter().any(|key| {
                        matches!(self.remote_images.get(key), Some(RemoteImageState::Loading { .. }))
                    });
                    let started = self.image_screens.entry(node.identity).or_insert(None);
                    if ready { *started = None; } else if started.is_none() { *started = Some(Instant::now()); }
                    for key in blocking { self.blocking_images.insert(key); }
                }
            },
            NodeKind::Stack {
                children,
                axis,
                gap,
                align,
                justify,
            } => self.layout_stack(
                children,
                *axis,
                self.scaled(gap.unwrap_or_default()),
                *align,
                *justify,
                rect,
            ),
            NodeKind::Text {
                text,
                font_size,
                align,
                max_lines,
                style,
                links, width,
                strikethrough,
                line_height,
                scroll,
            } => {
                let size = font_size.unwrap_or(DEFAULT_TEXT_SIZE);
                let font = self.scaled_font(size);
                if *scroll && uses!("marquee") {
                    let line = Rect { height: self.line_height(size, *line_height).min(rect.height), ..rect };
                    self.layout_marquee(node.identity, text, font, *style, *align, line);
                    // Scrolling text has no inline link positions; a press anywhere takes the first.
                    if let Some((_, action)) = links.first() {
                        self.push_press_region(line, action.clone(), None);
                    }
                    return;
                }
                let lines = self.wrap_linked_text(text, font, rect.width, *max_lines, *style, links);
                if !links.is_empty() {
                    let line_height = self.line_height(size, *line_height);
                    let mut offset = 0;
                    for (index, line) in lines.iter().enumerate() {
                        let Some(relative) = text[offset..].find(line.text.as_str()) else { break; };
                        let start = offset + relative;
                        let end = start + line.text.len();
                        let inset = match align { TextAlign::Centre => (rect.width - line.width) / 2.0, TextAlign::End => rect.width - line.width, _ => 0.0 };
                        for (range, action) in links {
                            let from = range.start.max(start);
                            let to = range.end.min(end);
                            if from < to {
                                let x = styled_text_width(&text[start..from], font, *style);
                                let width = styled_text_width(&text[start..to], font, *style) - x;
                                let hit = Rect { x: rect.x + inset + x, y: rect.y + index as f32 * line_height, width, height: line_height };
                                let long_action = self.hit_regions.iter().rev()
                                    .find(|region| region.rect.contains(hit.x, hit.y))
                                    .and_then(|region| region.long_action.clone());
                                self.push_press_region(hit, action.clone(), long_action);
                                self.scene.quads.push(Quad {
                                    rect: Rect { x: rect.x + inset + x, y: rect.y + (index + 1) as f32 * line_height - self.control_line_height(), width, height: self.control_line_height() },
                                    clip: self.clip, colour: self.scene.colour(Colour::WHITE), scrolling: self.scrolling,
                                });
                            }
                        }
                        offset = end;
                    }
                }
                let run = self.scene.text.len();
                self.layout_text_lines(&lines, size, *line_height, *align, *style, *strikethrough, rect);
                if sets!("width") && sets!("maxLines") && node.identity.0 != 0 && *max_lines == Some(1) && links.is_empty() && !strikethrough && self.scene.text.len() == run + 1 {
                    if let Some(width) = width { let fixed = FixedTextRun {
                        run, width: *width, font_size: *font_size, align: *align, style: *style, line_height: *line_height,
                    };
                    self.fixed_text_runs.insert(node.identity, fixed.clone());
                    self.reuse.fixed.push((node.identity, fixed)); }
                }
            }
            #[cfg(feature = "text-input")]
            NodeKind::TextInput {
                placeholder,
                state,
                action,
                mode,
                prefix,
                suffix,
                clear,
                ..
            } => self.layout_text_input(placeholder, *state, *action, *mode, prefix, suffix, clear, rect, 0.0),
            NodeKind::Button {
                label,
                icon,
                underline,
                action,
                long_action,
            } => self.layout_button(label, icon.clone(), *underline, action, long_action, rect),
            NodeKind::Field {
                label,
                value,
                action,
                disabled,
                ..
            } => self.layout_field(label, value, action, *disabled, rect),
            NodeKind::Icon { mask, tone, bounds, .. } => self.scene.masks.push(MaskRun {
                mask: mask.clone(),
                rect: bounds.map_or(rect, |bounds| {
                    let width = rect.width / bounds.width;
                    let height = rect.height / bounds.height;
                    Rect { x: rect.x - bounds.x * width, y: rect.y - bounds.y * height, width, height }
                }),
                clip: self.clip,
                colour: self.scene.colour(tone_colour(*tone)),
                scrolling: self.scrolling,
            }),
            NodeKind::Image { support, source, fallback, fit, zoomable, looping, preload, retain_while_loading, avatar, rotation, background, crop, crop_events, horizontal_guides, overlay, press, swipe, video, play_icon, .. } => {
                let (video, background) = (video.filter(|_| sets!("videoController")), background.filter(|_| sets!("background")));
                let rotation = rotation.filter(|_| sets!("rotation"));
                let overlay = overlay.as_ref().filter(|_| sets!("overlay"));
                let looping = *looping && (sets!("loop") || has!("ui-messages"));
                let retain_while_loading = *retain_while_loading && (sets!("retainWhileLoading") || has!("ui-playing"));
                let preload = if sets!("preload") || has!("ui-playing") { preload.as_slice() } else { &[] };
                if let Some(controller) = video && rect.intersection(self.clip).width > 0.0 {
                    self.scene.video_portal = Some(MapPortal { controller, rect, clip: rect.intersection(self.clip) });
                }
                if let Some(colour) = background {
                    self.scene.quads.push(Quad { rect, clip: self.clip, colour: self.scene.colour(colour), scrolling: self.scrolling });
                }
                if let Some(action) = press { self.push_hit_region(rect, action.clone()); }
                if let Some((next, previous)) = swipe && let Some(support) = supported!("gestures") {
                    self.swipe_regions.push(SwipeRegion {
                        _support: support, node: node.identity, rect: rect.intersection(self.clip), image: true,
                        directions: SwipeDirections { left: *next, right: *previous, ..SwipeDirections::default() },
                    });
                }
                if rotation.unwrap_or(0) == 0 { self.layout_media_placeholder(*support, source, *fit, rotation.is_some(), rect); }
                self.layout_image(*support, node.identity, source, fallback.as_ref(), *fit, *zoomable, retain_while_loading, looping, *avatar, rotation, *crop, *crop_events, rect);
                if uses!("image-guides") { self.layout_image_guides(horizontal_guides, rect); }
                if *play_icon && sets!("playIcon") { self.layout_play_icon(rect); }
                if let Some((source, bounds)) = overlay {
                    let overlay_rect = Rect { x: rect.x + bounds.x * rect.width, y: rect.y + bounds.y * rect.height,
                        width: bounds.width * rect.width, height: bounds.height * rect.height };
                    let clip = self.clip;
                    self.clip = self.clip.intersection(rect);
                    self.layout_image(*support, node.identity, source, None, ImageFit::Contain, false, false, false, None, None, None, false, overlay_rect);
                    self.clip = clip;
                }
                let visible = rect.intersection(self.clip);
                if visible.width > 0.0 && visible.height > 0.0 {
                    for source in preload {
                        if let ImageSource::Native(module, url) = source {
                            let key = remote_image_key(*support, module, url, rect, *fit, looping, rotation.is_some());
                            self.visible_images.insert(key.clone());
                            if self.preloaded_images.insert(key.clone()) {
                                if let Some(RemoteImageState::Ready { image, .. }) = self.remote_images.get(&key) {
                                    self.scene.preloaded_images.push(ImageData::Remote(image.clone()));
                                } else {
                                    self.queue_remote_image(key);
                                }
                            }
                        }
                    }
                }
            }
            #[cfg(feature = "camera")]
            NodeKind::CameraPreview { controller, kind } => {
                self.layout_camera_preview(*controller, *kind, rect)
            },
            #[cfg(feature = "video")]
            NodeKind::VideoView { controller, loading } => {
                if !cfg!(feature = "video") { return; }
                self.scene.video_portal = controller.map(|controller| MapPortal { controller, rect, clip: rect });
                if *loading {
                    let height = self.text_line_height(18.0);
                    self.layout_text("Loading…", Some(18.0), TextAlign::Centre, Some(1), TextStyle::default(),
                        Rect { y: rect.y + (rect.height - height) / 2.0, height, ..rect });
                }
            },
            #[cfg(feature = "maps")]
            NodeKind::MapView { controller } => {
                if !cfg!(feature = "maps") { return; }
                self.scene.map_portal = Some(MapPortal { controller: *controller, rect, clip: rect });
            },
            NodeKind::Toggle {
                label,
                subtitle,
                value,
                action,
                off,
                on,
                ..
            } => {
                let enabled = *value;
                self.layout_toggle(
                    label,
                    subtitle.as_deref(),
                    enabled,
                    action.as_ref(),
                    off.clone(),
                    on.clone(),
                    rect,
                );
            }
            NodeKind::Tabs { value, tabs, .. } => self.layout_tabs(value, tabs, rect),
        }
    }

    fn unobstructed_header(&self, rect: Rect) -> Rect {
        let mut cutouts: Vec<_> = self.display_cutouts.iter()
            .map(|cutout| cutout.intersection(rect))
            .filter(|cutout| cutout.width > 0.0 && cutout.height > 0.0)
            .collect();
        cutouts.sort_by(|a, b| a.x.total_cmp(&b.x));
        let mut start = rect.x;
        let mut best = Rect { width: 0.0, ..rect };
        for cutout in cutouts {
            let width = cutout.x - start;
            if width > best.width {
                best = Rect { x: start, width, ..rect };
            }
            start = start.max(cutout.x + cutout.width);
        }
        let width = rect.x + rect.width - start;
        if width > best.width {
            best = Rect { x: start, width, ..rect };
        }
        best
    }

    fn layout_screen(
        &mut self,
        children: &[Node],
        overlays: &[Node],
        title: Option<&str>,
        centred: bool,
        footer: &[(String, Option<Action>)],
        pinned_header: bool,
        header_gap: Option<f32>,
        content_gap: Option<f32>,
        pinned_footer: bool,
        wide: bool,
        left_action: Option<&(Mask, Action)>,
        right_action: Option<&(Mask, Action)>,
        media_picker: bool,
        bottom_inset: bool,
        auto_scroll_bar: bool,
        action_bar: &[Option<ActionBarItem>],
        immersive: bool,
        title_action: Option<&(Option<Mask>, Action)>,
        overlay_bars: bool,
        rect: Rect,
    ) {
        let bar_regions_start = self.hit_regions.len();
        let footer = if uses!("footer") { footer } else { &[] };
        let pinned_footer = pinned_footer && uses!("pinned-footer");
        let title_action = title_action.filter(|_| uses!("title-action"));
        let immersive = immersive && uses!("overlay-bars");
        let overlay_bars = overlay_bars && uses!("overlay-bars");
        let media_picker = media_picker && uses!("media-picker");
        let auto_scroll_bar = auto_scroll_bar && uses!("auto-scroll-bar");
        let left_action = left_action.filter(|_| sets!("leftIcon"));
        let right_action = right_action.filter(|_| sets!("rightIcon"));
        let pinned_header = pinned_header && sets!("pinnedHeader");
        let wide = wide && sets!("wide");
        let overlays = if uses!("screen-overlay") { overlays } else { &[] };
        let action_bar = if uses!("action-bar") { action_bar } else { &[] };
        // Immersive screens keep the header's space, so hiding it never moves the content.
        let back_icon = self.back_icon.clone().filter(|_| !self.back_blocked);
        let has_header = title.is_some() || back_icon.is_some() || left_action.is_some() || right_action.is_some();
        let back_icon = back_icon.filter(|_| !immersive);
        let (title, left_action, right_action) = if immersive { (None, None, None) } else { (title, left_action, right_action) };
        let automatic_back = left_action.is_none();
        let header_height = if has_header {
            self.scaled(HEADER_HEIGHT)
        } else {
            0.0
        };
        let header_inset = self.scaled(HEADER_HORIZONTAL_INSET);
        let header_button_size = self.scaled(HEADER_BUTTON_SIZE);
        let header = self.unobstructed_header(Rect { height: header_height, ..rect });
        if back_icon.is_some() && automatic_back {
            self.push_hit_region(
                Rect {
                    x: header.x + header_inset,
                    y: rect.y + (header_height - header_button_size) / 2.0,
                    width: header_button_size,
                    height: header_button_size,
                },
                Action::Back,
            );
        }
        for (is_left, action) in [(true, left_action), (false, right_action)] {
            let Some((icon, action)) = action else { continue };
            let action_rect = Rect {
                x: if is_left { header.x + header_inset } else { header.x + header.width - header_inset - header_button_size },
                y: rect.y + (header_height - header_button_size) / 2.0,
                width: header_button_size,
                height: header_button_size,
            };
            self.push_hit_region(action_rect, action.clone());
            let size = self.scaled(HEADER_BACK_ICON_SIZE);
            self.scene.masks.push(MaskRun {
                mask: icon.clone(),
                rect: Rect { x: action_rect.x + (header_button_size - size) / 2.0, y: action_rect.y + (header_button_size - size) / 2.0, width: size, height: size },
                clip: self.clip,
                colour: self.scene.colour(Colour::WHITE),
                scrolling: false,
            });
        }
        if let Some(title) = title {
            let title_inset = header_inset
                + if back_icon.is_some() || left_action.is_some() || right_action.is_some() {
                    header_button_size
                } else {
                    0.0
                };
            let title_height = self.scaled(32.0);
            let title_rect = Rect {
                x: header.x + title_inset,
                y: rect.y + (header_height - title_height) / 2.0,
                width: (header.width - title_inset * 2.0).max(0.0),
                height: title_height,
            };
            let font_size = self.scaled_font(HEADER_TEXT_SIZE);
            let icon = title_action.and_then(|(icon, _)| icon.as_ref());
            let icon_size = self.scaled(HEADER_TITLE_ICON_SIZE);
            let icon_space = if icon.is_some() { icon_size + self.scaled(4.0) } else { 0.0 };
            let text = self.ellipsize(title, font_size, (title_rect.width - icon_space).max(0.0));
            let text_width = self.text_width(&text, font_size);
            let left = title_rect.x + (title_rect.width - text_width - icon_space) / 2.0;
            self.scene.text.push(TextRun {
                style: TextStyle::default(),
                text: text.into(),
                rect: if icon.is_some() { Rect { x: left, width: text_width + 1.0, ..title_rect } } else { title_rect },
                clip: self.clip,
                font_size,
                colour: self.scene.colour(Colour::WHITE),
                align: if icon.is_some() { TextAlign::Start } else { TextAlign::Centre },
                scrolling: self.scrolling,
            });
            if let Some(icon) = icon {
                self.scene.masks.push(MaskRun {
                    mask: icon.clone(),
                    rect: Rect {
                        x: left + text_width + icon_space - icon_size,
                        y: title_rect.y + (title_rect.height - icon_size) / 2.0,
                        width: icon_size, height: icon_size,
                    },
                    clip: self.clip, colour: self.scene.colour(Colour::WHITE), scrolling: self.scrolling,
                });
            }
            if let Some((_, action)) = title_action {
                let press = Rect { x: left - self.scaled(12.0), width: text_width + icon_space + self.scaled(24.0), y: rect.y, height: header_height };
                self.push_hit_region(press, action.clone());
            }
        }

        let content_inset = if media_picker { 0.0 } else if pinned_footer { 16.0 } else if wide { WIDE_CONTENT_INSET } else { CONTENT_INSET_START };
        // Edge-to-edge media grids place the track where wide screens do.
        let track_inset = if media_picker { WIDE_CONTENT_INSET } else { content_inset };
        let scroll_track_end = SCROLL_TRACK_END + track_inset - CONTENT_INSET_START;
        let scroll_content_inset_end = scroll_track_end * 2.0 - SCROLL_TRACK_WIDTH;

        let full = rect;
        let rect = if action_bar.is_empty() { rect }
            else if immersive { Rect { height: (rect.height - self.scaled(ACTION_BAR_HEIGHT)).max(0.0), ..rect } }
            else { self.layout_action_bar(action_bar, rect) };
        // The bars take taps before the full-screen content beneath them.
        let bar_regions: Vec<_> = if overlay_bars { self.hit_regions.drain(bar_regions_start..).collect() } else { Vec::new() };
        let overlay_inset = self.scaled(CONTENT_INSET_START);
        let overlay_width = (full.width - overlay_inset * 2.0).max(0.0);
        let overlay_sizes: Vec<_> = if immersive { Vec::new() } else {
            overlays.iter().map(|child| self.measure(child, Rect { x: full.x + overlay_inset, width: overlay_width, ..full }).height).collect()
        };
        let overlay_gap = self.scaled(16.0);
        let overlay_height: f32 = overlay_sizes.iter().map(|height| height + overlay_gap).sum();
        // While the bars show, content is clipped between them rather than moved.
        let visible_content = (overlay_bars && !immersive).then(|| Rect {
            y: full.y + header_height,
            height: (rect.y + rect.height - overlay_height - full.y - header_height).max(0.0),
            ..full
        });
        let overlay_bottom = rect.y + rect.height;
        let (rect, header_height) = if overlay_bars { (full, 0.0) } else {
            (Rect { height: (rect.height - overlay_height).max(0.0), ..rect }, header_height)
        };

        let (children, rect) = if pinned_footer {
            let (composer, messages) = children.split_last().expect("screen footer requires a child");
            let inset = self.scaled(content_inset);
            let available = Rect { x: rect.x + inset, width: (rect.width - inset * 2.0).max(0.0), height: (rect.height - header_height).max(0.0), ..rect };
            let size = self.measure(composer, available);
            let bottom = self.scaled(if self.keyboard_inset > 0 { 4.0 } else { CONTENT_BOTTOM });
            let height = size.height + bottom + self.scaled(10.0);
            self.layout(composer, Rect { y: rect.y + rect.height - bottom - size.height, height: size.height, ..available });
            (messages, Rect { height: (rect.height - height).max(header_height), ..rect })
        } else { (children, rect) };

        let rect = if footer.is_empty() { rect } else { self.layout_footer(footer, rect, header_height) };

        let (children, header_height) = if pinned_header && !children.is_empty() {
            let top = self.scaled(if has_header { HEADER_CONTENT_TOP } else { CONTENT_TOP });
            let available = Rect {
                x: rect.x + self.scaled(content_inset),
                y: rect.y + header_height + top,
                width: (rect.width - self.scaled(content_inset * 2.0)).max(0.0),
                height: (rect.height - header_height - top - self.scaled(CONTENT_BOTTOM)).max(0.0),
            };
            let size = self.measure(&children[0], available);
            self.layout(&children[0], Rect { height: size.height, ..available });
            (&children[1..], header_height + size.height + self.scaled(header_gap.unwrap_or(CONTENT_GAP)))
        } else {
            (children, header_height)
        };

        let fills_remaining = children.len() == 1 && fills_remaining_screen(&children[0]);
        let inset_start = if fills_remaining {
            0.0
        } else {
            self.scaled(content_inset)
        };
        let inset_end = if fills_remaining {
            0.0
        } else {
            self.scaled(content_inset)
        };
        let first_child_is_full_bleed = children.first().is_some_and(full_bleed_image);
        let inset_top = if media_picker || fills_remaining || first_child_is_full_bleed {
            0.0
        } else if has_header {
            self.scaled(HEADER_CONTENT_TOP)
        } else {
            self.scaled(CONTENT_TOP)
        };
        let requested_bottom_inset = if bottom_inset && !media_picker && !fills_remaining && !pinned_footer {
            self.scaled(CONTENT_BOTTOM)
        } else {
            0.0
        };
        let mut unbounded_content = Rect {
            x: rect.x + inset_start,
            y: rect.y + header_height + inset_top,
            width: (rect.width - inset_start - inset_end).max(0.0),
            height: if fills_remaining {
                (rect.height - header_height).max(0.0)
            } else {
                f32::INFINITY
            },
        };
        let gap = if media_picker || fills_remaining {
            0.0
        } else {
            self.scaled(content_gap.unwrap_or(CONTENT_GAP))
        };
        let (mut sizes, mut content_height) = if fills_remaining {
            (
                vec![MeasuredSize {
                    width: unbounded_content.width,
                    height: unbounded_content.height,
                }],
                unbounded_content.height,
            )
        } else {
            self.measure_screen_content(children, unbounded_content, gap)
        };
        let mut inset_bottom = if first_child_is_full_bleed {
            requested_bottom_inset
                .min((rect.height - header_height - inset_top - content_height).max(0.0))
        } else {
            requested_bottom_inset
        };
        let mut content = Rect {
            height: (rect.height - header_height - inset_top - inset_bottom).max(0.0),
            ..unbounded_content
        };
        if content_height > content.height && !fills_remaining && !media_picker {
            unbounded_content.width =
                (rect.width - inset_start - self.scaled(scroll_content_inset_end)).max(0.0);
            (sizes, content_height) = self.measure_screen_content(children, unbounded_content, gap);
            inset_bottom = if first_child_is_full_bleed {
                requested_bottom_inset
                    .min((rect.height - header_height - inset_top - content_height).max(0.0))
            } else {
                requested_bottom_inset
            };
            content = Rect {
                height: (rect.height - header_height - inset_top - inset_bottom).max(0.0),
                ..unbounded_content
            };
        }
        if children.len() == 1
            && matches!(*laid_out(&children[0]).kind, NodeKind::Stack {
                axis: Axis::Vertical, justify: Justification::SpaceBetween, ..
            })
        {
            sizes[0].height = sizes[0].height.max(content.height);
        }
        self.scroll_max = (content_height - content.height).max(0.0);
        self.scroll_offset = self.scroll_offset.clamp(0.0, self.scroll_max);
        self.scroll_origin = self.scroll_offset;
        self.scene.scroll_origin = self.scroll_origin;
        self.scene.scroll_offset = self.scroll_offset;
        self.scene.scroll_max = self.scroll_max;

        let scroll_clip = Rect {
            x: rect.x,
            y: content.y,
            width: rect.width,
            height: content.height,
        };
        self.scene.scroll_clip = Some(scroll_clip);
        let previous_clip = self.clip;
        // Short content is laid out whole, so its images load before a fast scroll reaches them.
        let overscan = if self.scroll_max <= scroll_clip.height * (SHORT_LIST_SCREENS - 1.0) {
            SHORT_LIST_SCREENS
        } else {
            SCROLL_OVERSCAN
        };
        self.clip = Rect {
            y: scroll_clip.y - scroll_clip.height * overscan,
            height: scroll_clip.height * (1.0 + 2.0 * overscan),
            ..scroll_clip
        };
        if let Some(visible) = visible_content { self.clip = self.clip.intersection(visible); }
        self.scrolling = !overlay_bars;
        self.layout_vertical_children_with_sizes(
            children,
            sizes,
            gap,
            if centred { Alignment::Centre } else { Alignment::Stretch },
            if centred && self.scroll_max == 0.0 {
                Justification::Centre
            } else {
                Justification::Start
            },
            Rect {
                y: content.y - self.scroll_origin,
                height: content.height.max(content_height),
                ..content
            },
        );
        self.scrolling = false;
        self.clip = previous_clip;

        if self.scroll_max > 0.0 {
            let track_width = self.scaled(SCROLL_TRACK_WIDTH);
            let thumb_width = self.scaled(SCROLL_THUMB_WIDTH);
            let track_x = rect.x + rect.width - self.scaled(scroll_track_end);
            let track_inset = if media_picker { self.scaled(16.0).min(content.height / 2.0) } else { 0.0 };
            self.scene.scroll_bar = Some(ScrollBar {
                track: Rect {
                    x: track_x,
                    y: content.y + track_inset,
                    width: track_width,
                    height: content.height - track_inset * 2.0,
                },
                thumb_width,
            });
        }
        self.auto_scroll_bar = auto_scroll_bar && self.scene.scroll_bar.is_some();
        self.scene.scroll_bar_alpha = self.scroll_bar_alpha();

        let mut bottom = overlay_bottom;
        for (child, height) in overlays.iter().zip(&overlay_sizes).rev() {
            bottom -= height;
            self.layout(child, Rect { x: full.x + overlay_inset, y: bottom, width: overlay_width, height: *height });
            bottom -= overlay_gap;
        }
        if overlay_bars {
            self.hit_regions.extend(bar_regions);
        }

        if let Some(back) = back_icon.as_ref().filter(|_| automatic_back) {
            let icon_size = self.scaled(HEADER_BACK_ICON_SIZE);
            self.scene.masks.push(MaskRun {
                mask: back.clone(),
                rect: Rect {
                    x: header.x + header_inset + self.scaled(HEADER_BACK_OFFSET_X),
                    y: rect.y + self.scaled(HEADER_BACK_OFFSET_Y),
                    width: icon_size,
                    height: icon_size,
                },
                clip: self.clip,
                colour: self.scene.colour(Colour::WHITE),
                scrolling: self.scrolling,
            });
        }
    }

    /// Draws large bottom actions and returns the area above them. Two share a row if they fit; more
    /// stack, smaller as there are more, and shrink until the longest fits.
    fn layout_footer(&mut self, items: &[(String, Option<Action>)], rect: Rect, header_height: f32) -> Rect {
        let inset = self.scaled(CONTENT_INSET_START);
        let width = (rect.width - inset * 2.0).max(0.0);
        let widest = |engine: &Self, size: f32| items.iter()
            .map(|(label, _)| engine.text_width(label, engine.scaled_font(size)))
            .fold(0.0, f32::max);
        // Two have the same space before, between and after them.
        let space = |engine: &Self, size: f32| {
            let both: f32 = items.iter().map(|(label, _)| engine.text_width(label, engine.scaled_font(size))).sum();
            (rect.width - both) / 3.0
        };
        let paired = (items.len() == 2).then(|| [40.0, 36.0, 32.0].into_iter()
            .find(|&size| space(self, size) >= self.scaled(FOOTER_COLUMN_GAP))).flatten();
        let columns = if paired.is_some() { 2 } else { 1 };
        let size = paired.unwrap_or_else(|| {
            let largest: f32 = match items.len() { 1 => 40.0, 2 | 3 => 32.0, 4 => 28.0, _ => 26.0 };
            // A lone label wraps instead.
            if items.len() == 1 { return largest; }
            (largest * (width / widest(self, largest)).min(1.0)).max(18.0)
        });
        let font_size = self.scaled_font(size);
        let line_height = self.text_line_height(size);
        let labels: Vec<Vec<_>> = items.iter().map(|(label, _)| if items.len() == 1 {
            self.wrap_text(label, font_size, width, None, TextStyle::default()).iter().map(|line| line.text.clone()).collect()
        } else {
            vec![self.ellipsize(label, font_size, if columns == 2 { rect.width } else { width }).into()]
        }).collect();
        let row_height = if items.len() == columns { line_height * labels[0].len() as f32 } else { self.scaled(match items.len() { 2 | 3 => 58.0, 4 => 50.0, _ => 44.0 }) };
        let rows = items.len().div_ceil(columns);
        let bottom = self.scaled(CONTENT_BOTTOM);
        let height = (row_height * rows as f32 + bottom).min((rect.height - header_height).max(0.0));
        let baseline = (line_height - font_size) / 2.0 + self.font.ascent(font_size);
        let ink_bottom = labels.iter().filter_map(|lines| lines.last()).flat_map(|line| line.chars())
            .filter_map(|character| {
                let (_, font) = font_for_character(character, FontWeight::Regular);
                font.raster(font.glyph_id(character), font_size)
            })
            .map(|glyph| glyph.top + glyph.height as f32)
            .reduce(f32::max)
            .unwrap_or(0.0);
        let baseline_shift = line_height - baseline - ink_bottom;
        let space = space(self, size);
        let mut left = rect.x + if columns == 2 { space / 2.0 } else { inset };
        for (index, ((label, action), lines)) in items.iter().zip(&labels).enumerate() {
            let row = index / columns;
            let cell_width = if columns == 2 { self.text_width(label, font_size) + space } else { width };
            let cell = Rect {
                x: left,
                y: rect.y + rect.height - height + row_height * row as f32,
                width: cell_width,
                // The last row reaches the edge of the screen.
                height: if row + 1 == rows { height - row_height * row as f32 } else { row_height },
            };
            if columns == 2 { left += cell_width; }
            let top = cell.y + row_height - line_height * lines.len() as f32 + baseline_shift;
            for (line, text) in lines.iter().enumerate() {
                self.scene.text.push(TextRun {
                    style: TextStyle::default(),
                    text: text.clone(),
                    rect: Rect { y: top + line as f32 * line_height, height: line_height, ..cell },
                    clip: cell.intersection(self.clip),
                    font_size,
                    colour: self.scene.colour(if action.is_some() { Colour::WHITE } else { Colour::MUTED }),
                    align: TextAlign::Centre,
                    scrolling: false,
                });
            }
            if let Some(action) = action { self.push_hit_region(cell, action.clone()); }
        }
        Rect { height: rect.height - height, ..rect }
    }

    /// Draws up to three bottom actions in equal slots and returns the area above them.
    fn layout_action_bar(&mut self, items: &[Option<ActionBarItem>], rect: Rect) -> Rect {
        let height = self.scaled(ACTION_BAR_HEIGHT);
        let bar = Rect { y: rect.y + rect.height - height, height, ..rect };
        // A lone labelled action spans the bar, as LightOS's text actions do; otherwise actions take
        // thirds, centred.
        let lone_label = matches!(items, [Some(ActionBarItem { label: Some(_), .. })]);
        let slot_width = bar.width / if lone_label { 1 } else { items.len().max(3) } as f32;
        let offset = (bar.width - slot_width * items.len() as f32) / 2.0;
        for (index, item) in items.iter().enumerate() {
            let Some(item) = item else { continue };
            let slot = Rect { x: bar.x + offset + slot_width * index as f32, width: slot_width, ..bar };
            let colour = self.scene.colour(if item.action.is_some() { Colour::WHITE } else { Colour::MUTED });
            let icon_size = self.scaled(HEADER_BACK_ICON_SIZE);
            let font_size = self.scaled_font(HEADER_TEXT_SIZE);
            let label_width = item.label.as_ref().map_or(0.0, |label| self.text_width(label, font_size));
            let gap = if item.icon.is_some() && item.label.is_some() { self.scaled(8.0) } else { 0.0 };
            let content = (if item.icon.is_some() { icon_size } else { 0.0 } + gap + label_width).min(slot.width);
            let mut x = slot.x + (slot.width - content) / 2.0;
            if let Some(icon) = &item.icon {
                self.scene.masks.push(MaskRun {
                    mask: icon.clone(),
                    rect: Rect { x, y: slot.y + (slot.height - icon_size) / 2.0, width: icon_size, height: icon_size },
                    clip: self.clip, colour, scrolling: false,
                });
                x += icon_size + gap;
            }
            if let Some(label) = &item.label {
                let width = (slot.x + slot.width - x).max(0.0);
                let line = self.scaled(32.0);
                self.scene.text.push(TextRun {
                    style: TextStyle::default(),
                    text: self.ellipsize(label, font_size, width).into(),
                    rect: Rect { x, y: slot.y + (slot.height - line) / 2.0, width, height: line },
                    clip: self.clip, font_size, colour, align: TextAlign::Start, scrolling: false,
                });
            }
            if let Some(action) = &item.action { self.push_hit_region(slot, action.clone()); }
        }
        Rect { height: (rect.height - height).max(0.0), ..rect }
    }

    fn scroll_bar_alpha(&self) -> f32 {
        if !self.auto_scroll_bar { return 1.0; }
        let Some(activity) = self.scroll_activity else { return 0.0; };
        let elapsed = activity.elapsed().as_secs_f32();
        (1.0 - (elapsed - SCROLL_BAR_HOLD) / SCROLL_BAR_FADE).clamp(0.0, 1.0)
    }

    /// Shows a dragged progress position and seeks: quickly while dragging, exactly on release.
    #[cfg(any(feature = "ui-playing", feature = "video"))]
    fn move_scrub(&mut self, id: i32, mut pointer: ScrubPointer, x: f32, released: bool) -> PointerOutcome {
        let position = ((x - pointer.left) / pointer.width).clamp(0.0, 1.0) * pointer.duration;
        self.scrub = Some(Scrub { progress: pointer.progress, position, released });
        let due = pointer.emitted.is_none_or(|emitted| emitted.elapsed() >= SCRUB_SEEK_INTERVAL);
        let mut activated = false;
        if released || due {
            pointer.emitted = Some(Instant::now());
            activated = self.apply(react::event(pointer.progress.0, prop!("onSeek"), vec![position.into(), released.into()]));
        }
        if !released { self.pointers.insert(id, Pointer::Scrub(pointer)); }
        self.relayout_scene();
        PointerOutcome { changed: true, activated, ..PointerOutcome::default() }
    }

    /// The native paused-video triangle: 18% of the shorter side, drawn at its exact size.
    fn layout_play_icon(&mut self, rect: Rect) {
        let size = (rect.width.min(rect.height) * 0.18).round().max(4.0) as u16;
        let mask = self.play_masks.entry(size).or_insert_with(|| play_triangle(size)).clone();
        let (centre_x, centre_y) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
        let size = f32::from(size);
        let (width, height) = mask.size(size);
        self.scene.masks.push(MaskRun {
            rect: Rect { x: (centre_x - size * 0.35).round() - 1.0, y: (centre_y - size / 2.0).round() - 1.0,
                width: f32::from(width), height: f32::from(height) },
            mask, clip: self.clip, colour: Colour::WHITE, scrolling: self.scrolling,
        });
    }

    /// The widest line of a row's title and subtitle.
    fn row_text_width(&mut self, text: &Node, available: f32) -> f32 {
        let NodeKind::Stack { children, .. } = &*text.kind else { return available; };
        children.iter().map(|line| self.measure(line, Rect { x: 0.0, y: 0.0, width: available, height: f32::INFINITY }).width)
            .fold(0.0, f32::max).min(available)
    }

    fn layout_image_guides(&mut self, guides: &[f32], rect: Rect) {
        if guides.is_empty() { return; }
        let dash = self.scaled(6.0).round().max(1.0);
        let step = dash + self.scaled(4.0).round().max(1.0);
        let thickness = self.scaled(0.75).round().max(1.0);
        let clip = rect.intersection(self.clip);
        for position in guides {
            let y = (rect.y + rect.height * position).round();
            for index in 0..(rect.width / step).ceil() as usize {
                let x = rect.x.round() + index as f32 * step;
                let width = dash.min(rect.x + rect.width - x);
                // Masks render above the photo and do not participate in crop gestures.
                for (height, colour) in [(thickness + 2.0, Colour::BLACK), (thickness, Colour::WHITE)] {
                    self.scene.masks.push(MaskRun {
                        mask: Mask::solid(),
                        rect: Rect { x, y: y - (height / 2.0).floor(), width, height },
                        clip, colour: self.scene.colour(colour), scrolling: self.scrolling,
                    });
                }
            }
        }
    }

    fn measure_screen_content(
        &mut self,
        children: &[Node],
        available: Rect,
        gap: f32,
    ) -> (Vec<MeasuredSize>, f32) {
        let sizes = self.measure_vertical_children(children, available);
        let entries = sizes.len();
        let height = sizes.iter().map(|measure| measure.height).sum::<f32>()
            + gap * entries.saturating_sub(1) as f32;
        (sizes, height)
    }

    fn layout_stack(
        &mut self,
        children: &[Node],
        axis: Axis,
        gap: f32,
        align: Alignment,
        justify: Justification,
        rect: Rect,
    ) {
        match axis {
            Axis::Vertical => self.layout_vertical_children(children, gap, align, justify, rect),
            Axis::Horizontal => {
                self.layout_horizontal_children(children, gap, align, justify, rect)
            }
        }
    }

    fn layout_vertical_children(
        &mut self,
        children: &[Node],
        gap: f32,
        align: Alignment,
        justify: Justification,
        rect: Rect,
    ) {
        let sizes = self.measure_vertical_children(children, rect);
        self.layout_vertical_children_with_sizes(children, sizes, gap, align, justify, rect);
    }

    fn layout_vertical_children_with_sizes(
        &mut self,
        children: &[Node],
        sizes: Vec<MeasuredSize>,
        gap: f32,
        align: Alignment,
        justify: Justification,
        rect: Rect,
    ) {
        let entries = sizes.len();
        let content_height = sizes.iter().map(|measure| measure.height).sum::<f32>()
            + gap * entries.saturating_sub(1) as f32;
        let (mut cursor, actual_gap) =
            distribution(rect.y, rect.height, content_height, gap, entries, justify);
        for (child, size) in children.iter().zip(sizes) {
            let bleed = full_bleed_image(child);
            let width = if bleed {
                self.viewport.width as f32
            } else if align == Alignment::Stretch && stretchable(child) {
                rect.width
            } else {
                size.width.min(rect.width)
            };
            let page_centred_child = (matches!(*child.kind, NodeKind::Image { .. })
                && matches!(align, Alignment::Centre | Alignment::Stretch)
                || matches!(*laid_out(child).kind, NodeKind::Stack { axis: Axis::Vertical, align: Alignment::Centre, .. }))
                && self.scroll_max > 0.0
                && (rect.x - self.scaled(CONTENT_INSET_START)).abs() < 1.0
                && (rect.width
                    - (self.viewport.width as f32
                        - self.scaled(CONTENT_INSET_START)
                        - self.scaled(SCROLL_CONTENT_INSET_END)))
                .abs()
                    < 1.0;
            let x = if bleed {
                0.0
            } else if page_centred_child {
                (self.viewport.width as f32 - width) / 2.0
            } else {
                cross_position(rect.x, rect.width, width, align)
            };
            self.layout(
                child,
                Rect {
                    x,
                    y: cursor,
                    width,
                    height: size.height,
                },
            );
            cursor += size.height + actual_gap;
        }
    }

    fn measure_horizontal_children(&mut self, children: &[Node], gap: f32, rect: Rect) -> Vec<MeasuredSize> {
        let mut sizes: Vec<_> = children.iter().map(|child| self.measure(child, rect)).collect();
        let shrinkable = |child: &Node| matches!(*laid_out(child).kind,
            NodeKind::Text { width: None, .. } | NodeKind::Stack { axis: Axis::Vertical, .. } | NodeKind::Row { .. });
        let label_width: f32 = children.iter().zip(&sizes)
            .filter(|(child, _)| shrinkable(child)).map(|(_, size)| size.width).sum();
        let total = sizes.iter().map(|size| size.width).sum::<f32>()
            + gap * children.len().saturating_sub(1) as f32;
        if total > rect.width && label_width > 0.0 {
            let remaining = (label_width - (total - rect.width)).max(0.0);
            for (child, size) in children.iter().zip(&mut sizes) {
                if shrinkable(child) {
                    let width = size.width * remaining / label_width;
                    *size = self.measure(child, Rect { width, ..rect });
                }
            }
        }
        sizes
    }

    fn layout_horizontal_children(
        &mut self,
        children: &[Node],
        gap: f32,
        align: Alignment,
        justify: Justification,
        rect: Rect,
    ) {
        let sizes = self.measure_horizontal_children(children, gap, rect);
        let content_width = sizes.iter().map(|size| size.width).sum::<f32>()
            + gap * children.len().saturating_sub(1) as f32;
        let (mut cursor, actual_gap) = distribution(
            rect.x,
            rect.width,
            content_width,
            gap,
            children.len(),
            justify,
        );
        for (child, size) in children.iter().zip(sizes) {
            let height = if align == Alignment::Stretch && stretchable(child) {
                rect.height
            } else {
                size.height.min(rect.height)
            };
            let y = cross_position(rect.y, rect.height, height, align);
            self.layout(
                child,
                Rect {
                    x: cursor,
                    y,
                    width: size.width,
                    height,
                },
            );
            cursor += size.width + actual_gap;
        }
    }

    fn layout_button(
        &mut self,
        label: &str,
        icon: Option<Mask>,
        underline: bool,
        action: &Option<Action>,
        long_action: &Option<Action>,
        rect: Rect,
    ) {
        let colour = self.scene.colour(if action.is_some() { Colour::WHITE } else { Colour::MUTED });
        let mut text_x = rect.x;
        if let Some(mask) = icon {
            let size = self.scaled(if label.is_empty() { BUTTON_HEIGHT } else { BUTTON_ICON_SIZE });
            self.scene.masks.push(MaskRun {
                mask,
                rect: Rect {
                    x: rect.x,
                    y: rect.y + (rect.height - size).max(0.0) / 2.0,
                    width: size,
                    height: size,
                },
                clip: self.clip,
                colour,
                scrolling: self.scrolling,
            });
            text_x += size + if label.is_empty() { 0.0 } else { self.scaled(BUTTON_ICON_GAP) };
        }

        let font_size = self.scaled_font(DEFAULT_TEXT_SIZE);
        let text_rect = Rect {
            x: text_x,
            y: rect.y + self.scaled(1.0),
            width: (rect.x + rect.width - text_x).max(0.0),
            height: (rect.height - self.scaled(1.0)).max(0.0),
        };
        let visible_label = self.ellipsize(label, font_size, text_rect.width);
        let text_width = self.text_width(&visible_label, font_size);
        self.scene.text.push(TextRun {
            style: TextStyle::default(),
            text: visible_label.into(),
            rect: text_rect,
            clip: self.clip,
            font_size,
            colour,
            align: TextAlign::Start,
            scrolling: self.scrolling,
        });
        if underline {
            let underline_height = self.control_line_height();
            self.scene.quads.push(Quad {
                rect: Rect {
                    x: text_x,
                    y: (rect.y + rect.height).round() - underline_height,
                    width: text_width.min(text_rect.width),
                    height: underline_height,
                },
                clip: self.clip,
                colour,
                scrolling: self.scrolling,
            });
        }
        if let Some(action) = action {
            self.push_press_region(rect, action.clone(), long_action.clone());
        }
    }

    /// One line of text that scrolls when it is wider than `rect`, as on the playing screen.
    /// Text that fits stays still at `align`. Scrolling pauses at the start of each pass.
    fn layout_marquee(&mut self, identity: NodeIdentity, text: &str, font_size: f32, style: TextStyle, align: TextAlign, rect: Rect) {
        let width = styled_text_width(text, font_size, style);
        let overflow = width > rect.width;
        let run = self.scene.text.len();
        let distance = width + self.scaled(25.0);
        let speed = self.scaled(24.0);
        self.scene.text.push(TextRun {
            text: text.into(), rect: Rect { width: width.max(rect.width), ..rect },
            clip: rect.intersection(self.clip), font_size,
            colour: self.scene.colour(Colour::WHITE),
            align: if overflow || align == TextAlign::Justify { TextAlign::Start } else { align },
            style, scrolling: self.scrolling,
        });
        if !overflow { return; }
        let mut copy = self.scene.text[run].clone();
        copy.rect.x += distance;
        self.scene.text.push(copy);
        let marquee = self.marquees.entry(identity).or_insert_with(|| Marquee {
            text: text.to_owned(), started: Instant::now(), run, x: rect.x,
            distance, speed, visible: true,
        });
        if marquee.text != text || marquee.distance != distance {
            marquee.text = text.to_owned();
            marquee.started = Instant::now();
        }
        marquee.run = run;
        marquee.x = rect.x;
        marquee.distance = distance;
        marquee.speed = speed;
        marquee.visible = true;
    }

    fn layout_text(&mut self, text: &str, font_size: Option<f32>, align: TextAlign, max_lines: Option<u32>, style: TextStyle, rect: Rect) {
        let size = font_size.unwrap_or(DEFAULT_TEXT_SIZE);
        let font_size = self.scaled_font(size);
        let lines = self.wrap_text(text, font_size, rect.width, max_lines, style);
        self.layout_text_lines(&lines, size, None, align, style, false, rect);
    }

    fn layout_text_lines(&mut self, lines: &[WrappedLine], size: f32, line_height_em: Option<f32>, align: TextAlign, style: TextStyle, strikethrough: bool, rect: Rect) {
        let font_size = self.scaled_font(size);
        let line_height = self.line_height(size, line_height_em);
        let midline = (strikethrough && uses!("strikethrough")).then(|| {
            let x = self.font.raster(self.font.glyph_id('x'), font_size).expect("Public Sans has an x glyph");
            self.font.ascent(font_size) + (x.top + (x.top + x.height as f32)) / 2.0 - font_size / 2.0
        });
        for (index, line) in lines.iter().enumerate() {
            let mut line_rect = Rect {
                y: rect.y + line_height * index as f32,
                height: line_height
                    .min((rect.height - line_height * index as f32).max(0.0)),
                ..rect
            };
            if size == DEFAULT_TEXT_SIZE && line_height_em.is_none() {
                line_rect.y += self.scaled(1.0);
                line_rect.height = (line_rect.height - self.scaled(1.0)).max(0.0);
            }
            self.scene.text.push(TextRun {
                style,
                text: line.text.clone(),
                rect: line_rect,
                clip: self.clip,
                font_size,
                colour: self.scene.colour(Colour::WHITE),
                align: if uses!("justify") && align == TextAlign::Justify && !line.wrapped {
                    TextAlign::Start
                } else {
                    align
                },
                scrolling: self.scrolling,
            });
            if let Some(midline) = midline {
                let width = if uses!("justify") && align == TextAlign::Justify && line.wrapped && line.text.chars().any(char::is_whitespace) {
                    line_rect.width
                } else { line.width.min(line_rect.width) };
                let inset = match align {
                    TextAlign::Centre => (line_rect.width - width).max(0.0) / 2.0,
                    TextAlign::End => (line_rect.width - width).max(0.0),
                    _ => 0.0,
                };
                let height = self.control_line_height();
                self.scene.quads.push(Quad {
                    rect: Rect {
                        x: line_rect.x + inset,
                        y: (line_rect.y + line_rect.height / 2.0 + midline - height / 2.0).round(),
                        width, height,
                    },
                    clip: line_rect.intersection(self.clip),
                    colour: self.scene.colour(Colour::WHITE),
                    scrolling: self.scrolling,
                });
            }
        }
    }

    fn layout_field(&mut self, label: &str, value: &str, action: &Option<Action>, disabled: bool, rect: Rect) {
        let start = self.scene.text.len();
        let label_height = self.scaled(FIELD_LABEL_HEIGHT).min(rect.height);
        let label_font_size = self.scaled_font(FIELD_LABEL_SIZE);
        self.scene.text.push(TextRun {
            style: TextStyle::default(),
            text: self.ellipsize(label, label_font_size, rect.width).into(),
            rect: Rect {
                height: label_height,
                ..rect
            },
            clip: self.clip,
            font_size: label_font_size,
            colour: self.scene.colour(Colour::WHITE),
            align: TextAlign::Start,
            scrolling: self.scrolling,
        });
        self.layout_text(
            value,
            None,
            TextAlign::Start,
            None,
            TextStyle::default(),
            Rect {
                y: rect.y + label_height,
                height: (rect.height - label_height).max(0.0),
                ..rect
            },
        );
        if disabled {
            let colour = self.scene.colour(Colour::MUTED);
            for run in &mut self.scene.text[start..] {
                run.colour = colour;
            }
        } else if let Some(action) = action {
            self.push_hit_region(rect, action.clone());
        }
    }

    #[cfg(feature = "text-input")]
    fn input_lines(&self, value: &str, width: f32) -> Vec<(usize, usize)> {
        let font_size = self.scaled_font(TEXT_INPUT_TEXT_SIZE);
        let mut lines = Vec::new();
        let mut offset = 0;
        for paragraph in value.split('\n') {
            let breakpoints = unicode::line_breaks(paragraph).collect::<Vec<_>>();
            let mut start = 0;
            if paragraph.is_empty() { lines.push((offset, offset)); }
            while start < paragraph.len() {
                let end = breakpoints.iter().copied()
                    .filter(|end| *end > start)
                    .take_while(|end| self.text_width(&paragraph[start..*end], font_size) <= width)
                    .last()
                    .unwrap_or_else(|| Self::forced_text_break(paragraph, start, font_size, width, TextStyle::default(), fonts::has_rtl(paragraph)).0);
                lines.push((offset + start, offset + end));
                start = end;
            }
            offset += paragraph.len() + 1;
        }
        lines
    }

    #[cfg(feature = "text-input")]
    fn input_affix_widths(&self, prefix: &str, suffix: &str, width: f32) -> (f32, f32) {
        let font_size = self.scaled_font(TEXT_INPUT_AFFIX_SIZE);
        let measure = |text: &str| if text.is_empty() { 0.0 } else {
            (self.text_width(text, font_size) + self.scaled(TEXT_INPUT_AFFIX_GAP)).min(width / 3.0)
        };
        (measure(prefix), measure(suffix))
    }

    #[cfg(feature = "text-input")]
    fn layout_multiline_input(&mut self, placeholder: &str, state: StateId, rect: Rect, content: Rect, trailing_width: f32) {
        let value = match self.state.get(state.0) { Some(StateValue::String(value)) => value.clone(), _ => String::new() };
        let focused = self.focused_input == Some(state);
        let font_size = self.scaled_font(TEXT_INPUT_TEXT_SIZE);
        let line_height = self.scaled(TEXT_INPUT_HEIGHT - TEXT_INPUT_BOTTOM_PADDING);
        let cursor_width = self.scaled(1.0);
        let viewport = Rect { x: content.x, width: (content.width - trailing_width - cursor_width).max(0.0), height: (rect.height - self.scaled(TEXT_INPUT_BOTTOM_PADDING)).max(0.0), ..rect };
        let lines = self.input_lines(&value, viewport.width);
        let cursor = if focused { self.focused_input_cursor } else { value.len() };
        let cursor_line = lines.iter().rposition(|(start, _)| *start <= cursor).unwrap_or(0);
        let scroll_max = (lines.len() as f32 * line_height - viewport.height).max(0.0);
        let scroll_offset = self.text_input_scroll_offsets.get(&state).copied()
            .unwrap_or((cursor_line + 1) as f32 * line_height - viewport.height)
            .clamp(0.0, scroll_max);
        let clip = viewport.intersection(self.clip);
        let text_run = self.scene.text.len();
        let showing_placeholder = value.is_empty();
        // Android places the line's extra spacing above the text.
        let baseline_offset = (line_height - font_size) / 2.0;
        for (index, (start, end)) in lines.iter().copied().enumerate() {
            self.scene.text.push(TextRun {
                style: TextStyle::default(),
                text: if self.native_editor_state == Some(state) { "" } else if showing_placeholder { placeholder } else { &value[start..end] }.into(),
                rect: Rect { y: (viewport.y + index as f32 * line_height - scroll_offset + baseline_offset).round(), height: line_height, ..viewport },
                clip, font_size, colour: self.scene.colour(if showing_placeholder { Colour::MUTED } else { Colour::WHITE }),
                align: TextAlign::Start, scrolling: self.scrolling,
            });
        }
        let underline_height = self.control_line_height();
        self.scene.quads.push(Quad {
            rect: Rect { y: (rect.y + rect.height).round() - underline_height, height: underline_height, ..rect },
            clip: self.clip, colour: self.scene.colour(Colour::WHITE), scrolling: self.scrolling,
        });
        self.text_inputs.push(TextInputLayout {
            node: self.layout_owner,
            state, action: TextInputAction::Return, mode: TextInputMode::Text, text_run, rect, text_rect: viewport,
            hit_rect: Rect { width: (rect.width - trailing_width).max(0.0), ..rect }.intersection(self.clip),
            scroll_offset, scroll_max, scrolling: self.scrolling,
        });
        self.push_hit_region(rect, Action::FocusTextInput { state, action: TextInputAction::Return });
    }

    #[cfg(feature = "text-input")]
    fn layout_text_input(
        &mut self,
        placeholder: &str,
        state: StateId,
        action: TextInputAction,
        mode: TextInputMode,
        prefix: &str,
        suffix: &str,
        clear: &Mask,
        rect: Rect,
        trailing_width: f32,
    ) {
        if !cfg!(feature = "text-input") { return; }
        let font_size = self.scaled_font(TEXT_INPUT_AFFIX_SIZE);
        let (prefix_width, suffix_width) = self.input_affix_widths(prefix, suffix, (rect.width - trailing_width).max(0.0));
        let gap = self.scaled(TEXT_INPUT_AFFIX_GAP);
        for (text, x, width) in [
            (prefix, rect.x, prefix_width),
            (suffix, rect.x + rect.width - trailing_width - suffix_width + gap, suffix_width),
        ] {
            if text.is_empty() { continue; }
            let bounds = Rect {
                x,
                y: rect.y,
                width: (width - gap).max(0.0),
                height: self.scaled(TEXT_INPUT_HEIGHT - TEXT_INPUT_BOTTOM_PADDING),
            };
            self.scene.text.push(TextRun {
                style: TextStyle::default(),
                text: text.into(),
                rect: bounds,
                clip: bounds.intersection(self.clip),
                font_size,
                colour: self.scene.colour(Colour::WHITE),
                align: TextAlign::Start,
                scrolling: self.scrolling,
            });
        }
        let content = Rect { x: rect.x + prefix_width, width: (rect.width - prefix_width - suffix_width).max(0.0), ..rect };
        if action == TextInputAction::Return {
            self.layout_multiline_input(placeholder, state, rect, content, trailing_width);
            return;
        }
        let value = match self.state.get(state.0) {
            Some(StateValue::String(value)) => value.clone(),
            _ => String::new(),
        };
        let showing_placeholder = value.is_empty();
        let shown = shown_input(&value, mode);
        let text = if showing_placeholder {
            placeholder
        } else {
            &shown
        };
        let text_height = (rect.height - self.scaled(TEXT_INPUT_BOTTOM_PADDING)).max(0.0);
        let font_size = self.scaled_font(TEXT_INPUT_TEXT_SIZE);
        let clear_button_width = if value.is_empty() || trailing_width > 0.0 {
            0.0
        } else {
            self.scaled(TEXT_INPUT_CLEAR_ICON_SIZE + TEXT_INPUT_CLEAR_PADDING * 2.0)
        };
        let clear_gap = if value.is_empty() || trailing_width > 0.0 {
            0.0
        } else {
            self.scaled(TEXT_INPUT_CLEAR_GAP)
        };
        let cursor_width = self.scaled(1.0);
        let text_viewport = Rect {
            x: content.x,
            width: (content.width - trailing_width - clear_button_width - clear_gap - cursor_width).max(0.0),
            height: text_height,
            ..rect
        };
        let text_width = self.text_width(text, font_size);
        let scroll_max = if value.is_empty() {
            0.0
        } else {
            (text_width - text_viewport.width).max(0.0)
        };
        let scroll_offset = if value.is_empty() {
            0.0
        } else {
            self.text_input_scroll_offsets
                .get(&state)
                .copied()
                .unwrap_or(scroll_max)
                .clamp(0.0, scroll_max)
        };
        let text_run = self.scene.text.len();
        self.scene.text.push(TextRun {
            style: TextStyle::default(),
            text: if self.native_editor_state == Some(state) { "" } else { text }.into(),
            rect: Rect {
                x: text_viewport.x - scroll_offset,
                y: text_viewport.y.round(),
                width: text_width.max(text_viewport.width),
                ..text_viewport
            },
            clip: text_viewport.intersection(self.clip),
            font_size,
            colour: self.scene.colour(if showing_placeholder { Colour::MUTED } else { Colour::WHITE }),
            align: TextAlign::Start,
            scrolling: self.scrolling,
        });
        let underline_height = self.control_line_height();
        self.scene.quads.push(Quad {
            rect: Rect {
                x: rect.x,
                y: (rect.y + rect.height).round() - underline_height,
                width: rect.width,
                height: underline_height,
            },
            clip: self.clip,
            colour: self.scene.colour(Colour::WHITE),
            scrolling: self.scrolling,
        });
        self.text_inputs.push(TextInputLayout {
            node: self.layout_owner,
            state,
            action,
            mode,
            text_run,
            hit_rect: Rect {
                width: (rect.width - suffix_width - trailing_width - clear_button_width).max(0.0),
                ..rect
            }
            .intersection(self.clip),
            text_rect: text_viewport,
            rect,
            scroll_offset,
            scroll_max,
            scrolling: self.scrolling,
        });
        self.push_hit_region(rect, Action::FocusTextInput { state, action });
        if !value.is_empty() && trailing_width == 0.0 {
            let icon_size = self.scaled(TEXT_INPUT_CLEAR_ICON_SIZE);
            let clear_rect = Rect {
                x: content.x + content.width - clear_button_width,
                y: rect.y,
                width: clear_button_width,
                height: rect.height,
            };
            self.scene.masks.push(MaskRun {
                mask: clear.clone(),
                rect: Rect {
                    x: clear_rect.x + self.scaled(TEXT_INPUT_CLEAR_PADDING),
                    y: rect.y + (text_height - icon_size) / 2.0,
                    width: icon_size,
                    height: icon_size,
                },
                clip: rect.intersection(self.clip),
                colour: self.scene.colour(Colour::WHITE),
                scrolling: self.scrolling,
            });
            self.push_hit_region(clear_rect, Action::ClearInput { state });
        }
    }

    fn layout_toggle(
        &mut self,
        label: &str,
        subtitle: Option<&str>,
        enabled: bool,
        action: Option<&Action>,
        off: Mask,
        on: Mask,
        rect: Rect,
    ) {
        let colour = self.scene.colour(if action.is_some() { Colour::WHITE } else { Colour::MUTED });
        let icon_size = self.scaled(TOGGLE_ICON_SIZE);
        let mask_padding = self.scaled(TOGGLE_MASK_PADDING);
        let mask_size = icon_size + mask_padding * 2.0;
        let line_width = self.scaled(TOGGLE_LINE_WIDTH);
        let line_height = self.scaled(TOGGLE_LINE_HEIGHT);
        let mut x = rect.x + self.scaled(TOGGLE_START);
        let centre_y = rect.y + rect.height / 2.0;

        if enabled {
            self.scene.quads.push(Quad {
                rect: Rect {
                    x,
                    y: centre_y - line_height / 2.0,
                    width: line_width,
                    height: line_height,
                },
                clip: self.clip,
                colour,
                scrolling: self.scrolling,
            });
            x += line_width;
            self.scene.masks.push(MaskRun {
                mask: on,
                rect: Rect {
                    x: x - mask_padding,
                    y: centre_y - mask_size / 2.0,
                    width: mask_size,
                    height: mask_size,
                },
                clip: self.clip,
                colour,
                scrolling: self.scrolling,
            });
        } else {
            self.scene.masks.push(MaskRun {
                mask: off,
                rect: Rect {
                    x: x - mask_padding,
                    y: centre_y - mask_size / 2.0,
                    width: mask_size,
                    height: mask_size,
                },
                clip: self.clip,
                colour,
                scrolling: self.scrolling,
            });
            x += icon_size;
            self.scene.quads.push(Quad {
                rect: Rect {
                    x,
                    y: centre_y - line_height / 2.0,
                    width: line_width,
                    height: line_height,
                },
                clip: self.clip,
                colour,
                scrolling: self.scrolling,
            });
        }

        let label_x = rect.x
            + self.scaled(TOGGLE_START + TOGGLE_ICON_SIZE + TOGGLE_LINE_WIDTH + TOGGLE_LABEL_GAP);
        let label_rect = Rect {
            x: label_x,
            y: rect.y,
            width: (rect.x + rect.width - label_x).max(0.0),
            height: rect.height,
        };
        let label_font_size = self.scaled_font(DEFAULT_TEXT_SIZE);
        let lines = self.wrap_text(label, label_font_size, label_rect.width, None, TextStyle::default());
        let text_height = self.text_line_height(DEFAULT_TEXT_SIZE) * lines.len() as f32;
        let subtitle_height = if subtitle.is_some() { self.text_line_height(16.0) } else { 0.0 };
        let text_y = rect.y + (rect.height - text_height - subtitle_height).max(0.0) / 2.0;
        let start = self.scene.text.len();
        self.layout_text(
            label, None, TextAlign::Start, None, TextStyle::default(),
            Rect {
                y: text_y,
                height: text_height.min(rect.height),
                ..label_rect
            },
        );
        if let Some(subtitle) = subtitle {
            self.layout_text(subtitle, Some(16.0), TextAlign::Start, Some(1), TextStyle::tabular(true),
                Rect { y: text_y + text_height, height: subtitle_height, ..label_rect });
        }
        for run in &mut self.scene.text[start..] {
            run.colour = colour;
        }
        if let Some(action) = action {
            self.push_hit_region(rect, action.clone());
        }
    }

    fn layout_tabs(&mut self, value: &usize, tabs: &[Tab], rect: Rect) {
        let keyboard_visible = self.keyboard_inset > 0;
        let nav_height = if keyboard_visible {
            0.0
        } else {
            self.scaled(NAV_HEIGHT).min(rect.height)
        };
        let content = Rect {
            height: (rect.height - nav_height).max(0.0),
            ..rect
        };
        let active = self.active_tab_index(value, tabs.len()).unwrap_or(0);
        if let Some(tab) = tabs.get(active) {
            self.layout_node(&tab.screen, content, false);
        }

        if keyboard_visible || tabs.is_empty() {
            return;
        }
        let nav_y = rect.y + rect.height - nav_height;
        let icon_size = self.scaled(NAV_ICON_SIZE).min(nav_height);
        let icon_y = nav_y + self.scaled(NAV_VERTICAL_INSET);
        let nav_inset = self.scaled(20.0);
        let first_centre = rect.x + nav_inset + icon_size / 2.0;
        let last_centre = rect.x + rect.width - nav_inset - icon_size / 2.0;
        let centre_gap = if tabs.len() > 1 {
            (last_centre - first_centre) / (tabs.len() - 1) as f32
        } else {
            0.0
        };
        let centres: Vec<_> = (0..tabs.len())
            .map(|index| {
                if tabs.len() == 1 {
                    rect.x + rect.width / 2.0
                } else {
                    first_centre + centre_gap * index as f32
                }
            })
            .collect();
        for (index, tab) in tabs.iter().enumerate() {
            let left = if index == 0 {
                rect.x
            } else {
                (centres[index - 1] + centres[index]) / 2.0
            };
            let right = if index + 1 == tabs.len() {
                rect.x + rect.width
            } else {
                (centres[index] + centres[index + 1]) / 2.0
            };
            let slot = Rect {
                x: left,
                y: nav_y,
                width: right - left,
                height: nav_height,
            };
            self.scene.masks.push(MaskRun {
                mask: tab.icon.clone(),
                rect: Rect {
                    x: centres[index] - icon_size / 2.0,
                    y: icon_y,
                    width: icon_size,
                    height: icon_size,
                },
                clip: self.clip,
                colour: if index == active {
                    self.scene.colour(Colour::WHITE)
                } else {
                    self.scene.colour(Colour::MUTED)
                },
                scrolling: self.scrolling,
            });
            self.push_hit_region(slot, tab.action.clone());
        }
    }

    fn active_tab_index(&self, value: &usize, tab_count: usize) -> Option<usize> {
        (*value < tab_count).then_some(*value)
    }

    /// Draws the stored preview beneath a media cell until its thumbnail is ready.
    #[cfg(feature = "ui-lists")]
    fn layout_media_preview(&mut self, support: ImageSupport, source: &ImageSource, rect: Rect) {
        let ImageSource::Native(module, url) = source else { return; };
        let visible = rect.intersection(self.clip);
        if visible.width <= 0.0 || visible.height <= 0.0 { return; }
        let thumbnail = RemoteImageKey {
            support, looping: false, module: module.clone(), url: url.clone(),
            width: rect.width.ceil().max(1.0) as u32, height: rect.height.ceil().max(1.0) as u32, fit: ImageFit::Cover,
        };
        if matches!(self.remote_images.get(&thumbnail), Some(RemoteImageState::Ready { .. })) { return; }
        let image = if let Some(image) = self.media_previews.get(url) { image.clone() } else {
            let Some(key) = media_previews::media_key(url) else { return; };
            let Some(pixels) = media_previews::previews().and_then(|previews| previews.get(key)) else { return; };
            let preview = RemoteImageKey { module: "media-preview".into(), width: media_previews::PREVIEW_SIZE, height: media_previews::PREVIEW_SIZE, ..thumbnail };
            let image = RemoteImage {
                support, id: image_id(&preview), generation: 1,
                width: media_previews::PREVIEW_SIZE, height: media_previews::PREVIEW_SIZE, pixels,
            };
            if self.media_previews.len() >= 2048 { self.media_previews.clear(); }
            self.media_previews.insert(url.clone(), image.clone());
            image
        };
        self.scene.images.push(ImageRun {
            avatar: None, image: ImageData::Remote(image), zoom_id: None, rect, clip: self.clip,
            fit: ImageFit::Cover, scrolling: self.scrolling, transform: ImageTransform::default(),
        });
    }

    /// Shows a decoded grid thumbnail while a full-resolution library photo loads.
    fn layout_media_placeholder(&mut self, support: ImageSupport, source: &ImageSource, fit: ImageFit, rotates: bool, rect: Rect) {
        if !cfg!(feature = "media-library") { return; }
        let ImageSource::Native(module, url) = source else { return; };
        let Some(thumbnail) = url.strip_suffix("&full=1") else { return; };
        let full = remote_image_key(support, module, url, rect, fit, false, rotates);
        if matches!(self.remote_images.get(&full), Some(RemoteImageState::Ready { .. })) { return; }
        let cached = self.remote_images.iter().find_map(|(key, state)| match state {
            RemoteImageState::Ready { image, .. } if key.module == *module && key.url == thumbnail => Some(image.clone()),
            _ => None,
        });
        let Some(image) = cached else {
            // Decode the grid-sized thumbnail, which is much quicker than the full photo.
            let cell = (self.scene.width as f32 / 3.0).ceil().max(1.0);
            let key = remote_image_key(support, module, thumbnail, Rect { x: 0.0, y: 0.0, width: cell, height: cell }, ImageFit::Cover, false, false);
            self.visible_images.insert(key.clone());
            self.queue_remote_image(key.clone());
            if rect.intersection(self.clip).width > 0.0 {
                self.pending_images.push(PendingImage {
                    avatar: None, key, index: self.scene.images.len(), rect, clip: self.clip, fit,
                    scrolling: self.scrolling, needs_layout: true, retained: false,
                });
            }
            return;
        };
        self.scene.images.push(ImageRun {
            avatar: None, image: ImageData::Remote(image), zoom_id: None, rect, clip: self.clip,
            fit, scrolling: self.scrolling, transform: ImageTransform::default(),
        });
    }

    fn layout_image(
        &mut self,
        support: ImageSupport,
        identity: NodeIdentity,
        source: &ImageSource,
        fallback: Option<&ImageAsset>,
        fit: ImageFit,
        zoomable: bool,
        retain_while_loading: bool,
        looping: bool,
        avatar: Option<bool>,
        rotation: Option<u16>,
        crop: Option<ImageCrop>,
        crop_events: bool,
        rect: Rect,
    ) {
        let zoomable = zoomable && uses!("image-zoom");
        let crop = crop.filter(|_| uses!("image-zoom"));
        let crop_events = crop_events && uses!("image-zoom");
        let visible = rect.intersection(self.clip);
        if visible.width <= 0.0 || visible.height <= 0.0 {
            // Loaded images start a further window ahead, so a fast scroll finds them decoded.
            let nearby = rect.intersection(Rect {
                y: self.clip.y - self.clip.height,
                height: self.clip.height * 3.0,
                ..self.clip
            });
            if !matches!(source, ImageSource::Native(..)) || nearby.width <= 0.0 || nearby.height <= 0.0 {
                return;
            }
        }
        let mut failed = false;
        let image = match source {
            ImageSource::Asset(asset) => Some(ImageData::Asset(asset.clone())),
            ImageSource::Native(module, source) => {
                if source.is_empty() {
                    fallback.cloned().map(ImageData::Asset)
                } else {
                    let key = remote_image_key(support, module, source, rect, fit, looping, rotation.is_some());
                    self.visible_images.insert(key.clone());
                    let loaded = match self.remote_images.get(&key) {
                        Some(RemoteImageState::Ready { image, .. }) => {
                            Some(ImageData::Remote(image.clone()))
                        }
                        Some(RemoteImageState::Failed) => { failed = true; None },
                        _ => None,
                    };
                    if loaded.is_none() {
                        if visible.width > 0.0 && visible.height > 0.0 {
                            self.pending_images.push(PendingImage {
                                avatar,
                                key: key.clone(),
                                index: self.scene.images.len(),
                                rect,
                                clip: self.clip,
                                fit,
                                scrolling: self.scrolling,
                                needs_layout: zoomable || fallback.is_some() || retain_while_loading || rotation.is_some(),
                                retained: retain_while_loading,
                            });
                        }
                        self.queue_remote_image(key);
                    }
                    loaded.or_else(|| fallback.cloned().map(ImageData::Asset))
                }
            }
        };
        if visible.width <= 0.0 || visible.height <= 0.0 { return; }
        let image = if retain_while_loading {
            self.visible_retained_images.insert(identity);
            if let Some(image) = &image {
                self.retained_images.insert(identity, image.clone());
            } else if failed {
                self.retained_images.remove(&identity);
            }
            image.or_else(|| self.retained_images.get(&identity).cloned())
        } else { image };
        if let Some(image) = image {
            let rotation = rotation.unwrap_or(0);
            let transform = if zoomable && let Some(support) = supported!("image-zoom") {
                let content = image_content_rect(&image, rect, fit, rotation);
                let zoom = self.image_zooms.entry(identity).or_insert(ImageZoomState {
                    _support: support,
                    viewport: rect,
                    content,
                    scrolling: self.scrolling,
                    transform: ImageTransform::default(),
                    crop: None,
                    crop_events,
                });
                zoom.viewport = rect;
                zoom.content = content;
                zoom.scrolling = self.scrolling;
                zoom.crop_events = crop_events;
                if crop != zoom.crop {
                    if let Some(crop) = crop {
                        zoom.transform = ImageTransform {
                            scale: crop.zoom,
                            translation_x: rect.x + rect.width / 2.0 - (content.x + crop.x * content.width) * crop.zoom,
                            translation_y: rect.y + rect.height / 2.0 - (content.y + crop.y * content.height) * crop.zoom,
                            ..zoom.transform
                        };
                    }
                    zoom.crop = crop;
                }
                zoom.transform.rotation = rotation;
                zoom.transform = constrain_image_transform(*zoom, zoom.transform);
                self.visible_zoom_images.insert(identity);
                zoom.transform
            } else {
                ImageTransform { rotation, ..ImageTransform::default() }
            };
            self.scene.images.push(ImageRun {
                avatar,
                image,
                zoom_id: zoomable.then_some(identity.0),
                rect,
                clip: self.clip,
                fit,
                scrolling: self.scrolling,
                transform,
            });
        } else if zoomable && crop.is_none() && !matches!(source, ImageSource::Native(_, url) if url.starts_with("ink-media://") && !failed) {
            let height = self.text_line_height(18.0);
            self.layout_text(
                if failed { "Could not load photo" } else { "Loading…" },
                Some(18.0), TextAlign::Centre, Some(1), TextStyle::default(),
                Rect { y: rect.y + (rect.height - height) / 2.0, height, ..rect },
            );
        }
    }

    #[cfg(feature = "camera")]
    fn layout_camera_preview(
        &mut self,
        controller: ControllerId,
        kind: CameraPreviewKind,
        rect: Rect,
    ) {
        if !cfg!(feature = "camera") { return; }
        self.scene.quads.push(Quad {
            rect,
            clip: self.clip,
            colour: Colour::BLACK,
            scrolling: self.scrolling,
        });
        self.scene.camera_portal = Some(CameraPortal {
            controller,
            kind,
            rect,
            clip: rect.intersection(self.clip),
        });
    }

    fn wrap_text(
        &mut self,
        text: &str,
        font_size: f32,
        available_width: f32,
        max_lines: Option<u32>,
        style: TextStyle,
    ) -> WrappedLines {
        self.wrap_linked_text(text, font_size, available_width, max_lines, style, &[])
    }

    fn wrap_linked_text(
        &mut self,
        text: &str,
        font_size: f32,
        available_width: f32,
        max_lines: Option<u32>,
        style: TextStyle,
        links: &[(std::ops::Range<usize>, Action)],
    ) -> WrappedLines {
        self.wrap_inset_text(text, font_size, available_width, max_lines, style, links, 0.0)
    }

    fn wrap_inset_text(
        &mut self,
        text: &str,
        font_size: f32,
        available_width: f32,
        max_lines: Option<u32>,
        style: TextStyle,
        links: &[(std::ops::Range<usize>, Action)],
        first_line_inset: f32,
    ) -> WrappedLines {
        let key = TextWrapKey {
            first_line_inset: first_line_inset.to_bits(),
            text: text.into(),
            font_size: font_size.to_bits(),
            width: available_width.to_bits(),
            max_lines,
            style,
            links: links.iter().map(|(range, _)| range.clone()).collect(),
        };
        if let Some((lines, used)) = self.wrapped_text.get_mut(&key) {
            *used = true;
            return lines.clone();
        }
        let lines = Self::wrap_lines(text, font_size, available_width, max_lines, style, links, first_line_inset);
        self.wrapped_text.insert(key, (lines.clone(), true));
        lines
    }

    fn wrap_lines(
        text: &str,
        font_size: f32,
        available_width: f32,
        max_lines: Option<u32>,
        style: TextStyle,
        links: &[(std::ops::Range<usize>, Action)],
        first_line_inset: f32,
    ) -> WrappedLines {
        let max_lines = max_lines.filter(|_| sets!("maxLines") || uses!("row") || uses!("toggle") || uses!("image-zoom")
            || has!("ui-messages") || has!("ui-playing") || has!("video")).map_or(usize::MAX, |value| value as usize);
        if max_lines == 0 {
            return Vec::new().into();
        }
        // Short labels that fit need no line-break candidates or truncation.
        if text.len() <= 64 && links.is_empty() && !text.contains('\n') {
            let display = text.trim_end();
            let width = styled_text_width(display, font_size, style);
            if width <= (available_width - first_line_inset).max(0.0) {
                let lines = WrappedLines::Single(WrappedLine {
                    text: display.into(), width, wrapped: false,
                });
                return lines;
            }
        }
        let mut links = links.iter().map(|(range, _)| range).collect::<Vec<_>>();
        links.sort_unstable_by_key(|range| range.start);
        let mut links = links.into_iter().peekable();
        let mut lines = Vec::new();
        let mut paragraph_offset = 0;
        for paragraph in text.split('\n') {
            let offset = paragraph_offset;
            let paragraph_end = offset + paragraph.len();
            paragraph_offset = paragraph_end + 1;
            let rtl = fonts::has_rtl(paragraph);
            let mut protected = Vec::new();
            while let Some(range) = links.next_if(|range| range.start <= paragraph_end) {
                if range.end <= paragraph_end
                    && styled_text_width(&text[range.clone()], font_size, style) <= available_width
                {
                    protected.push(range.start - offset..range.end - offset);
                }
            }
            let mut breakpoints = text_breakpoints(paragraph, protected).peekable();
            let mut start = 0;
            loop {
                let line_width = (available_width - if lines.is_empty() { first_line_inset } else { 0.0 }).max(0.0);
                let mut best = None;
                let mut measured_end = start;
                let mut measure = fonts::TextWidth::new(font_size, style);
                while breakpoints.next_if(|&end| end <= start).is_some() {}
                while let Some(&end) = breakpoints.peek() {
                    let display_end = trim_whitespace_end(paragraph, start, end);
                    let width = if rtl {
                        styled_text_width(&paragraph[start..display_end], font_size, style)
                    } else { measure.push(&paragraph[measured_end..display_end]) };
                    measured_end = display_end;
                    // Keep the first rejected breakpoint for the next line.
                    if width <= line_width {
                        best = Some((end, display_end, width));
                        breakpoints.next();
                    } else {
                        break;
                    }
                }

                let (end, display_end, width) = best.unwrap_or_else(|| {
                    let (end, width) = Self::forced_text_break(paragraph, start, font_size, line_width, style, rtl);
                    (end, end, width)
                });
                let mut line = WrappedLine {
                    text: paragraph[start..display_end].into(),
                    width,
                    wrapped: end < paragraph.len(),
                };
                start = skip_whitespace_start(paragraph, end);
                if lines.len() + 1 == max_lines && (start < paragraph.len() || paragraph_end < text.len()) {
                    line.text = Self::ellipsize_forced(&line.text, font_size, line_width, style).into();
                    line.width = styled_text_width(&line.text, font_size, style);
                    line.wrapped = false;
                    lines.push(line);
                    return lines.into();
                }
                lines.push(line);
                if start == paragraph.len() {
                    break;
                }
            }
        }
        lines.into()
    }

    fn forced_text_break(
        text: &str,
        start: usize,
        font_size: f32,
        available_width: f32,
        style: TextStyle,
        rtl: bool,
    ) -> (usize, f32) {
        let mut best = (start, 0.0);
        let mut measure = fonts::TextWidth::new(font_size, style);
        for (offset, grapheme) in fonts::text_grapheme_indices(&text[start..]) {
            let end = start + offset + grapheme.len();
            let width = if rtl {
                styled_text_width(&text[start..end], font_size, style)
            } else { measure.push(grapheme) };
            if best.0 > start && width > available_width {
                break;
            }
            best = (end, width);
        }
        best
    }

    /// The height of each line: `em` times the size when set, otherwise Ink's default. Glyphs
    /// sit in the middle, so the extra space is split evenly above and below them.
    fn line_height(&self, size: f32, em: Option<f32>) -> f32 {
        em.filter(|_| sets!("lineHeight")).map_or_else(|| self.text_line_height(size), |em| self.scaled(size * em))
    }

    fn text_line_height(&self, size: f32) -> f32 {
        self.scaled(if size == DEFAULT_TEXT_SIZE {
            BUTTON_HEIGHT
        } else {
            size * 1.25
        })
    }

    fn text_width(&self, text: &str, font_size: f32) -> f32 {
        text_width(text, font_size)
    }

    #[cfg(feature = "text-input")]
    fn text_cursor_for_offset(&self, text: &str, font_size: f32, offset: f32) -> usize {
        let mut previous = None;
        let mut width = 0.0;
        for (index, grapheme) in fonts::text_grapheme_indices(text) {
            let start = width;
            if is_emoji_grapheme(grapheme) {
                width += font_size;
                previous = None;
            } else {
                for character in grapheme.chars() {
                    let (font_index, font) = font_for_character(character, FontWeight::Regular);
                    let glyph = font.glyph_id(character);
                    if let Some((previous_index, previous_glyph)) = previous {
                        if previous_index == font_index {
                            width += font.kern(previous_glyph, glyph, font_size);
                        }
                    }
                    width += font.h_advance(glyph, font_size);
                    previous = Some((font_index, glyph));
                }
            }
            if offset < (start + width) / 2.0 {
                return index;
            }
        }
        text.len()
    }

    fn ellipsize(&self, text: &str, font_size: f32, available_width: f32) -> String {
        if self.text_width(text, font_size) <= available_width {
            return text.to_owned();
        }
        Self::ellipsize_forced(text, font_size, available_width, TextStyle::default())
    }

    /// The longest grapheme prefix that fits with "…" appended, measured as rendering measures
    /// the whole line. Empty when even the ellipsis does not fit.
    fn ellipsize_forced(text: &str, font_size: f32, available_width: f32, style: TextStyle) -> String {
        let mut line = text.to_owned();
        line.push('…');
        while styled_text_width(&line, font_size, style) > available_width {
            let prefix = &line[..line.len() - '…'.len_utf8()];
            let Some((index, _)) = fonts::text_grapheme_indices(prefix).last() else {
                return String::new();
            };
            line.replace_range(index..prefix.len(), "");
        }
        line
    }

    fn scaled(&self, value: f32) -> f32 {
        value * self.viewport.scale
    }

    fn scaled_font(&self, value: f32) -> f32 {
        (self.scaled(value) * primary_raster_scale())
            .round()
            .clamp(1.0, u16::MAX as f32)
    }

    fn control_line_height(&self) -> f32 {
        self.scaled(CONTROL_LINE_HEIGHT).ceil().max(1.0)
    }

    fn press_target(&self, action: &Action) -> PressTarget {
        let (node, role) = match action {
            Action::CanvasRange { id } => (NodeIdentity(*id), PressRole::CanvasRange),
            Action::Event(event) => (NodeIdentity(event.source), PressRole::Event(event.name)),
            Action::Seek { id, .. } => (NodeIdentity(*id), PressRole::Seek),
            Action::FocusTextInput { .. } => (self.layout_owner, PressRole::Focus),
            Action::ClearInput { .. } => (self.layout_owner, PressRole::Clear),
            Action::Back => (self.layout_owner, PressRole::Back),
        };
        PressTarget { node, role }
    }

    /// What a mouse over this point would press, for hosts with a cursor: 0 nothing, 1 a control,
    /// 2 a text field.
    pub fn cursor_at(&self, x: f32, y: f32) -> u8 {
        #[cfg(feature = "text-input")]
        if self.text_input_at(x, y).is_some() {
            return 2;
        }
        match self.hit_region_at(x, y) {
            Some(HitRegion { action: Action::FocusTextInput { .. }, .. }) => 2,
            Some(region) if region.taps => 1,
            _ => 0,
        }
    }

    fn hit_region_at(&self, x: f32, y: f32) -> Option<&HitRegion> {
        self.hit_regions.iter().rev().find(|region| {
            if region.scrolling && !self.scene.scroll_clip.is_some_and(|clip| clip.contains(x, y)) {
                return false;
            }
            let local_y = if region.scrolling { y + self.scroll_offset - self.scroll_origin } else { y };
            region.rect.contains(x, local_y)
        })
    }

    fn push_hit_region(&mut self, rect: Rect, action: Action) {
        self.push_press_region(rect, action, None);
    }

    fn push_press_region(&mut self, rect: Rect, action: Action, long_action: Option<Action>) {
        let rect = rect.intersection(self.clip);
        if rect.width > 0.0 && rect.height > 0.0 {
            let target = self.press_target(&action);
            self.hit_regions.push(HitRegion {
                rect,
                action,
                long_action,
                #[cfg(feature = "ui-canvas")]
                drag_group: None,
                #[cfg(feature = "ui-canvas")]
                drag_action: None,
                #[cfg(feature = "ui-canvas")]
                drag_start: None,
                #[cfg(feature = "ui-canvas")]
                drag_end: None,
                double_action: None,
                scrolling: self.scrolling,
                preserve_input: false,
                haptic: true,
                long_haptic: true,
                taps: true,
                target,
            });
        }
    }
}

#[cfg(feature = "text-input")]
fn text_cursor_boundary(text: &str, cursor: usize) -> usize {
    let cursor = cursor.min(text.len());
    if cursor == text.len() {
        return cursor;
    }
    fonts::text_grapheme_indices(text)
        .map(|(index, _)| index)
        .take_while(|index| *index <= cursor)
        .last()
        .unwrap_or_default()
}

pub fn is_emoji_grapheme(grapheme: &str) -> bool {
    // The selector that asks for text presentation.
    if grapheme.is_ascii() || grapheme.contains('\u{FE0E}') {
        return false;
    }

    let mut has_emoji = false;
    let mut has_emoji_presentation = false;
    let mut has_sequence_marker = false;
    let mut regional_indicators = 0;
    for character in grapheme.chars() {
        let (emoji, presentation) = unicode::emoji(character);
        has_emoji |= emoji;
        has_emoji_presentation |= presentation;
        // The emoji presentation selector and the zero width joiner.
        has_sequence_marker |= matches!(character, '\u{FE0F}' | '\u{200D}');
        regional_indicators += usize::from(matches!(character, '\u{1F1E6}'..='\u{1F1FF}'));
    }

    has_emoji_presentation || (has_emoji && (has_sequence_marker || regional_indicators >= 2))
}

#[derive(Clone, Copy, Debug, Default)]
struct MeasuredSize {
    width: f32,
    height: f32,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct TextWrapKey {
    first_line_inset: u32,
    text: SmolStr,
    font_size: u32,
    width: u32,
    max_lines: Option<u32>,
    style: TextStyle,
    links: Vec<std::ops::Range<usize>>,
}

#[derive(Clone)]
struct WrappedLine {
    text: SmolStr,
    width: f32,
    wrapped: bool,
}

#[derive(Clone)]
enum WrappedLines {
    Single(WrappedLine),
    Multiple(Arc<[WrappedLine]>),
}

impl std::ops::Deref for WrappedLines {
    type Target = [WrappedLine];

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Single(line) => std::slice::from_ref(line),
            Self::Multiple(lines) => lines,
        }
    }
}

impl From<Vec<WrappedLine>> for WrappedLines {
    fn from(mut lines: Vec<WrappedLine>) -> Self {
        if lines.len() == 1 {
            Self::Single(lines.pop().unwrap())
        } else {
            Self::Multiple(lines.into())
        }
    }
}

fn text_breakpoints(
    paragraph: &str,
    protected: Vec<std::ops::Range<usize>>,
) -> impl Iterator<Item = usize> + '_ {
    let mut boundaries = protected.iter().flat_map(|range| [range.start, range.end]).collect::<Vec<_>>();
    boundaries.sort_unstable();
    boundaries.dedup();
    let mut boundaries = boundaries.into_iter().peekable();
    let mut protected = protected.into_iter().peekable();
    let mut protected_end = 0;
    let mut natural = unicode::line_breaks(paragraph).peekable();
    std::iter::from_fn(move || loop {
        let Some(&index) = natural.peek() else {
            return boundaries.next();
        };
        // A link boundary stays available even if it falls inside another link.
        if let Some(boundary) = boundaries.next_if(|&boundary| boundary <= index) {
            if boundary == index {
                natural.next();
            }
            return Some(boundary);
        }
        natural.next();
        while let Some(range) = protected.next_if(|range| range.start < index) {
            protected_end = protected_end.max(range.end);
        }
        if index >= protected_end {
            return Some(index);
        }
    })
}

fn trim_whitespace_end(text: &str, start: usize, end: usize) -> usize {
    text[start..end]
        .char_indices()
        .rev()
        .find(|(_, character)| !character.is_whitespace())
        .map_or(start, |(index, character)| {
            start + index + character.len_utf8()
        })
}

fn skip_whitespace_start(text: &str, start: usize) -> usize {
    text[start..]
        .char_indices()
        .find(|(_, character)| !character.is_whitespace())
        .map_or(text.len(), |(index, _)| start + index)
}

fn invert_colour(colour: Colour) -> Colour {
    Colour {
        red: 1.0 - colour.red,
        green: 1.0 - colour.green,
        blue: 1.0 - colour.blue,
        ..colour
    }
}

fn tone_colour(tone: Tone) -> Colour {
    match tone {
        Tone::Primary => Colour::WHITE,
        Tone::Muted => Colour::MUTED,
    }
}

/// An anti-aliased right-pointing triangle, `size` tall and 0.8 × `size` wide, with a one-pixel margin.
fn play_triangle(size: u16) -> Mask {
    let side = f32::from(size);
    let (width, height) = ((side * 0.8).ceil() as u16 + 2, size + 2);
    let mut pixels = vec![0_u8; usize::from(width) * usize::from(height)];
    const SAMPLES: usize = 4;
    for row in 0..usize::from(height) {
        for column in 0..usize::from(width) {
            let mut covered = 0;
            for sample in 0..SAMPLES * SAMPLES {
                let x = column as f32 + (sample % SAMPLES) as f32 / SAMPLES as f32 + 0.125 - 1.0;
                let y = row as f32 + (sample / SAMPLES) as f32 / SAMPLES as f32 + 0.125 - 1.0;
                let half = side / 2.0 * (1.0 - x / (side * 0.8));
                if x >= 0.0 && (y - side / 2.0).abs() <= half { covered += 1; }
            }
            pixels[row * usize::from(width) + column] = (covered * 255 / (SAMPLES * SAMPLES)) as u8;
        }
    }
    Mask::owned(0x706c_6179_0000 | u64::from(size), width, height, pixels)
}

fn remote_image_key(support: ImageSupport, module: &str, url: &str, rect: Rect, fit: ImageFit, looping: bool, rotates: bool) -> RemoteImageKey {
    // Editing uses one bounded, orientation-independent decode. Fit and
    // quarter turns only change the draw, never the source or texture ID.
    let editing_size = (rect.width.max(rect.height).ceil().max(1.0) as u32 * 2).min(2048);
    RemoteImageKey {
        support,
        looping,
        module: module.to_owned(),
        url: url.to_owned(),
        width: if rotates { editing_size } else { rect.width.ceil().max(1.0) as u32 },
        height: if rotates { editing_size } else if module == "barcode" { rect.width.ceil().max(1.0) as u32 } else { rect.height.ceil().max(1.0) as u32 },
        fit: if rotates { ImageFit::Contain } else { fit },
    }
}

fn image_id(key: &RemoteImageKey) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    hasher.finish()
}

/// The node whose kind decides how it is sized: gesture handlers wrap a node in a Pressable,
/// which must not change its layout.
fn laid_out(node: &Node) -> &Node {
    match &*node.kind {
        NodeKind::Pressable { children, .. } if children.len() == 1 => laid_out(&children[0]),
        _ => node,
    }
}

fn stretchable(node: &Node) -> bool {
    match &*laid_out(node).kind {
        NodeKind::Stack { .. }
        | NodeKind::RowTitle { .. }
        | NodeKind::Row { .. }
        | NodeKind::Text { .. }
        | NodeKind::Button { .. }
        | NodeKind::Field { .. }
        | NodeKind::Toggle { .. } => true,
        #[cfg(feature = "ui-lists")]
        NodeKind::MediaGridRow { .. }
        | NodeKind::MediaCell { .. } => true,
        #[cfg(feature = "ui-messages")]
        NodeKind::ConversationComposer { .. }
        | NodeKind::Message { .. }
        | NodeKind::MessageQuote { .. } => true,
        #[cfg(feature = "ui-playing")]
        NodeKind::PlayingTransport { .. } => true,
        #[cfg(feature = "text-input")]
        NodeKind::TextInput { .. } => true,
        #[cfg(feature = "camera")]
        NodeKind::CameraPreview { .. } => true,
        #[cfg(feature = "video")]
        NodeKind::VideoView { .. } => true,
        #[cfg(feature = "maps")]
        NodeKind::MapView { .. } => true,
        _ => false,
    }
}

fn full_bleed_image(node: &Node) -> bool {
    match &*node.kind {
        NodeKind::Image { bleed: true, .. } => true,
        _ => false,
    }
}

fn constrain_image_transform(
    zoom: ImageZoomState,
    mut transform: ImageTransform,
) -> ImageTransform {
    transform.scale = transform.scale.clamp(1.0, IMAGE_MAX_SCALE);
    let content = Rect {
        x: zoom.content.x * transform.scale + transform.translation_x,
        y: zoom.content.y * transform.scale + transform.translation_y,
        width: zoom.content.width * transform.scale,
        height: zoom.content.height * transform.scale,
    };
    transform.translation_x += constrained_axis(
        content.x,
        content.width,
        zoom.viewport.x,
        zoom.viewport.width,
    );
    transform.translation_y += constrained_axis(
        content.y,
        content.height,
        zoom.viewport.y,
        zoom.viewport.height,
    );
    transform
}

fn constrained_axis(content_start: f32, content_size: f32, view_start: f32, view_size: f32) -> f32 {
    if content_size <= view_size {
        view_start + (view_size - content_size) / 2.0 - content_start
    } else if content_start > view_start {
        view_start - content_start
    } else {
        let content_end = content_start + content_size;
        let view_end = view_start + view_size;
        (view_end - content_end).max(0.0)
    }
}

fn fills_remaining_screen(node: &Node) -> bool {
    match &*node.kind {
        #[cfg(any(feature = "ui-playing", feature = "video"))]
        NodeKind::PlayingLayout { .. } => true,
        #[cfg(feature = "camera")]
        NodeKind::CameraPreview { .. } => true,
        #[cfg(feature = "video")]
        NodeKind::VideoView { .. } => true,
        #[cfg(feature = "maps")]
        NodeKind::MapView { .. } => true,
        NodeKind::Image {
                bleed: true,
                zoomable: true,
                ..
            }
        | NodeKind::Image {
                bleed: true,
                swipe: Some(_),
                ..
            } => true,
        _ => false,
    }
}

fn cross_position(origin: f32, available: f32, size: f32, align: Alignment) -> f32 {
    match align {
        Alignment::Start | Alignment::Stretch => origin,
        Alignment::Centre => origin + (available - size).max(0.0) / 2.0,
        Alignment::End => origin + (available - size).max(0.0),
    }
}

fn distribution(
    origin: f32,
    available: f32,
    content: f32,
    gap: f32,
    count: usize,
    justify: Justification,
) -> (f32, f32) {
    let remaining = (available - content).max(0.0);
    match justify {
        Justification::Start => (origin, gap),
        Justification::Centre => (origin + remaining / 2.0, gap),
        Justification::End => (origin + remaining, gap),
        Justification::SpaceBetween if count > 1 => (origin, gap + remaining / (count - 1) as f32),
        Justification::SpaceBetween => (origin, gap),
    }
}

#[cfg(feature = "perf")]
fn elapsed_ns(started: Instant) -> u64 {
    started.elapsed().as_nanos() as u64
}
