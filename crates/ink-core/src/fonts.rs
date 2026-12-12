use std::sync::OnceLock;
#[cfg(all(target_arch = "wasm32", not(feature = "design-fonts")))]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(not(target_os = "android"))]
use ab_glyph::FontArc;
use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont};
use unicode_segmentation::UnicodeSegmentation;

use crate::is_emoji_grapheme;

#[cfg(any(target_os = "android", test))]
mod android;

/// A weight of the primary font family. Add a variant here, to [`FontWeight::ALL`] and to
/// [`bundled_font_bytes`] to support another weight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FontWeight {
    #[default]
    Regular,
    Light,
}

impl FontWeight {
    /// Primary faces in font-index order. The regular face is always font index zero.
    pub const ALL: [Self; 2] = [Self::Regular, Self::Light];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|weight| weight.name() == name)
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Regular => "regular",
            Self::Light => "light",
        }
    }

    /// The OpenType weight class matched against the system family's faces.
    pub const fn value(self) -> u16 {
        match self {
            Self::Regular => 400,
            Self::Light => 300,
        }
    }

    const fn slot(self) -> usize {
        self as usize
    }
}

/// Primary faces occupy font indices below this; fallback fonts follow.
pub(crate) const PRIMARY_FACES: usize = FontWeight::ALL.len();

/// How a run of text is set. Layout, measurement and rendering must use the same style.
#[derive(Clone, Copy, Debug, Default)]
pub struct TextStyle {
    pub weight: FontWeight,
    pub tabular_numbers: bool,
    /// Extra space added to every grapheme, in ems of the primary font. As on Android, half
    /// goes before the grapheme and half after it.
    pub letter_spacing: f32,
}

impl TextStyle {
    pub const fn tabular(tabular_numbers: bool) -> Self {
        Self { weight: FontWeight::Regular, tabular_numbers, letter_spacing: 0.0 }
    }

    /// The letter spacing in pixels for text laid out at `size` pixels of ascent-to-descent
    /// height, the scale glyphs are rasterised at.
    pub fn letter_spacing_pixels(self, size: f32) -> f32 {
        if self.letter_spacing == 0.0 { return 0.0; }
        self.letter_spacing * size / primary().height_per_em
    }
}

impl PartialEq for TextStyle {
    fn eq(&self, other: &Self) -> bool {
        self.weight == other.weight
            && self.tabular_numbers == other.tabular_numbers
            && self.letter_spacing.to_bits() == other.letter_spacing.to_bits()
    }
}

impl Eq for TextStyle {}

impl std::hash::Hash for TextStyle {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.weight.hash(state);
        self.tabular_numbers.hash(state);
        self.letter_spacing.to_bits().hash(state);
    }
}

// Public Sans's ascent-to-descent height is 1.175 em. This scale keeps its em close to the
// requested size and stays fixed so bundled-font layout and captures do not move.
const PUBLIC_SANS_RASTER_SCALE: f32 = 7.0 / 6.0;

// Only closed Android screens with literal ASCII text and numeric updates qualify.
pub(super) const ASCII_SCREEN: bool = cfg!(ink_ascii_screen);

#[cfg(not(ink_ascii_screen))]
pub(super) fn line_breaks(text: &str) -> impl Iterator<Item = usize> + '_ {
    unicode_linebreak::linebreaks(text).map(|(index, _)| index)
}

#[cfg(ink_ascii_screen)]
include!(concat!(env!("OUT_DIR"), "/breaks.rs"));

#[cfg(ink_ascii_screen)]
pub(super) fn line_breaks(text: &str) -> impl Iterator<Item = usize> + '_ {
    let mut offset = 0;
    text.bytes().enumerate().filter_map(move |(index, byte)| {
        // Each transition stores the next row offset and a break flag in bit 15.
        let entry = BREAKS[offset + INPUTS[byte as usize] as usize];
        offset = (entry & 0x7fff) as usize;
        (entry & 0x8000 != 0).then_some(index)
    }).chain((!text.is_empty()).then_some(text.len()))
}

#[cfg(not(all(target_arch = "wasm32", feature = "external-primary-font")))]
fn bundled_font_bytes(weight: FontWeight) -> Option<&'static [u8]> {
    if cfg!(all(target_os = "android", feature = "regular-screen")) && crate::COMPILED_SCREEN && weight != FontWeight::Regular {
        return None;
    }
    if ASCII_SCREEN {
        return Some(match weight {
            FontWeight::Regular => include_bytes!("../../../assets/fonts/PublicSans-Regular-ASCII.ttf"),
            FontWeight::Light => include_bytes!("../../../assets/fonts/PublicSans-Light-ASCII.ttf"),
        });
    }
    Some(match weight {
        FontWeight::Regular => include_bytes!("../../../assets/fonts/PublicSans-Regular.ttf"),
        FontWeight::Light => include_bytes!("../../../assets/fonts/PublicSans-Light.ttf"),
    })
}

#[cfg(all(target_arch = "wasm32", feature = "external-primary-font"))]
static BUNDLED_FONTS: [OnceLock<Vec<u8>>; PRIMARY_FACES] = [const { OnceLock::new() }; PRIMARY_FACES];

#[cfg(all(target_arch = "wasm32", feature = "external-primary-font"))]
fn bundled_font_bytes(weight: FontWeight) -> Option<&'static [u8]> {
    BUNDLED_FONTS[weight.slot()].get().map(Vec::as_slice)
}

/// Install a Public Sans weight before starting the engine. The regular weight is required;
/// text in a missing weight uses the regular face.
#[cfg(all(target_arch = "wasm32", feature = "external-primary-font"))]
pub fn install_primary_font(weight: FontWeight, bytes: Vec<u8>) -> anyhow::Result<()> {
    ab_glyph::FontRef::try_from_slice(&bytes)?;
    let _ = BUNDLED_FONTS[weight.slot()].set(bytes);
    Ok(())
}

// Closed ASCII screens only draw mapped or embedded faces. Keep the concrete
// parser so unused bitmap, SVG and character enumeration code can be stripped.
#[cfg(ink_ascii_screen)]
pub type FontFace = FontRef<'static>;
#[cfg(ink_ascii_screen)]
type StoredFace = Box<FontFace>;
#[cfg(not(ink_ascii_screen))]
pub type FontFace = ab_glyph::FontArc;
#[cfg(not(ink_ascii_screen))]
type StoredFace = FontFace;

fn open_face(bytes: &'static [u8], index: u32) -> Result<StoredFace, ab_glyph::InvalidFont> {
    FontRef::try_from_slice_and_index(bytes, index).map(Into::into)
}

enum PrimarySource {
    Bundled([OnceLock<StoredFace>; PRIMARY_FACES]),
    #[cfg(target_os = "android")]
    System(&'static android::SystemFamily),
}

struct Primary {
    source: PrimarySource,
    raster_scale: f32,
    /// The regular face's ascent-to-descent height in ems.
    height_per_em: f32,
}

fn primary() -> &'static Primary {
    static PRIMARY: OnceLock<Primary> = OnceLock::new();
    PRIMARY.get_or_init(|| {
        #[cfg(target_os = "android")]
        if let Some(family) = system_family() {
            let (_, regular) = family.face(FontWeight::Regular);
            let height_per_em = height_per_em(regular);
            return Primary { source: PrimarySource::System(family), raster_scale: height_per_em, height_per_em };
        }
        let regular = open_face(
            bundled_font_bytes(FontWeight::Regular).expect("Public Sans Regular must be installed before starting the engine"),
            0,
        ).expect("bundled Public Sans is valid");
        let height_per_em = height_per_em(&regular);
        let mut faces: [OnceLock<StoredFace>; PRIMARY_FACES] = Default::default();
        faces[FontWeight::Regular.slot()] = regular.into();
        Primary { source: PrimarySource::Bundled(faces), raster_scale: PUBLIC_SANS_RASTER_SCALE, height_per_em }
    })
}

fn height_per_em(font: &FontFace) -> f32 {
    font.height_unscaled() / font.units_per_em().unwrap_or(font.height_unscaled())
}

/// Android's default sans-serif family, when Ink can draw it. Otherwise Ink uses Public Sans.
#[cfg(target_os = "android")]
fn system_family() -> Option<&'static android::SystemFamily> {
    static FAMILY: OnceLock<Option<&'static android::SystemFamily>> = OnceLock::new();
    *FAMILY.get_or_init(android::SystemFamily::load)
}

/// The primary face for `weight` and its font index. A weight the family lacks uses the
/// nearest face it has.
pub fn primary_font(weight: FontWeight) -> (usize, &'static FontFace) {
    match &primary().source {
        PrimarySource::Bundled(faces) => {
            let weight = if bundled_font_bytes(weight).is_some() { weight } else { FontWeight::Regular };
            let font = faces[weight.slot()].get_or_init(|| {
                let bytes = bundled_font_bytes(weight).expect("Public Sans Regular must be installed before starting the engine");
                open_face(bytes, 0).expect("bundled Public Sans is valid")
            });
            (weight.slot(), font)
        }
        #[cfg(target_os = "android")]
        PrimarySource::System(family) => family.face(weight),
    }
}

/// The regular primary face's file contents and collection index, for platform text views.
pub fn primary_font_data() -> (&'static [u8], u32) {
    match &primary().source {
        PrimarySource::Bundled(_) => (
            bundled_font_bytes(FontWeight::Regular).expect("Public Sans Regular must be installed before starting the engine"),
            0,
        ),
        #[cfg(target_os = "android")]
        PrimarySource::System(family) => family.regular_data(),
    }
}

/// Converts a font size to the pixel scale glyphs are laid out and rasterised at. System fonts
/// use their own ascent-to-descent height, so one em equals the requested size.
pub fn primary_raster_scale() -> f32 {
    primary().raster_scale
}

pub fn text_graphemes(text: &str) -> impl Iterator<Item = &str> {
    graphemes(text, ASCII_SCREEN || text.is_ascii())
}

// Wrapping consumes only one end. Scanning the entire remaining paragraph for
// ASCII at each forced break would make long unbroken lines quadratic.
pub(super) fn wrapping_graphemes(text: &str) -> impl DoubleEndedIterator<Item = &str> {
    graphemes(text, ASCII_SCREEN)
}

fn graphemes(text: &str, simple: bool) -> impl DoubleEndedIterator<Item = &str> {
    enum Graphemes<'a> {
        Simple(&'a str),
        Unicode(unicode_segmentation::Graphemes<'a>),
    }

    impl<'a> Iterator for Graphemes<'a> {
        type Item = &'a str;

        fn next(&mut self) -> Option<Self::Item> {
            match self {
                Self::Simple(text) => {
                    if text.is_empty() { return None; }
                    // Closed ASCII screens can also contain a truncation ellipsis.
                    let length = if text.starts_with("\r\n") { 2 }
                        else if ASCII_SCREEN { text.chars().next()?.len_utf8() }
                        else { 1 };
                    let (grapheme, rest) = text.split_at(length);
                    *text = rest;
                    Some(grapheme)
                }
                Self::Unicode(text) => text.next(),
            }
        }
    }

    impl DoubleEndedIterator for Graphemes<'_> {
        fn next_back(&mut self) -> Option<Self::Item> {
            match self {
                Self::Simple(text) => {
                    let length = if text.ends_with("\r\n") { 2 } else { text.chars().next_back()?.len_utf8() };
                    let (rest, grapheme) = text.split_at(text.len() - length);
                    *text = rest;
                    Some(grapheme)
                }
                Self::Unicode(text) => text.next_back(),
            }
        }
    }

    if simple { Graphemes::Simple(text) } else { Graphemes::Unicode(text.graphemes(true)) }
}

pub fn font_for_character(character: char, weight: FontWeight) -> (usize, &'static FontFace) {
    let (index, font, _) = glyph_for_character(character, weight);
    (index, font)
}

fn glyph_for_character(character: char, weight: FontWeight) -> (usize, &'static FontFace, GlyphId) {
    let (index, primary) = primary_font(weight);
    let glyph = if character.is_ascii() {
        static ASCII: [OnceLock<[GlyphId; 128]>; PRIMARY_FACES] = [const { OnceLock::new() }; PRIMARY_FACES];
        ASCII[index].get_or_init(|| std::array::from_fn(|code| primary.glyph_id(code as u8 as char)))[character as usize]
    } else {
        primary.glyph_id(character)
    };
    if glyph.0 != 0 {
        return (index, primary, glyph);
    }
    #[cfg(all(target_arch = "wasm32", not(feature = "design-fonts")))]
    if !character.is_control() && FALLBACK_FONTS.get().is_none() {
        FALLBACK_NEEDED.store(true, Ordering::Relaxed);
    }
    #[cfg(target_os = "android")]
    {
        static FONTS: OnceLock<android::SystemFonts> = OnceLock::new();
        let fonts = FONTS.get_or_init(|| android::SystemFonts::load(system_family()));
        if let Some(resolved) = fonts.resolve(character) {
            return resolved;
        }
    }
    #[cfg(not(target_os = "android"))]
    for (index, font) in system_fonts() {
        let glyph = font.glyph_id(character);
        if glyph.0 != 0 {
            return (index, font, glyph);
        }
    }
    (index, primary, glyph)
}

#[cfg(all(not(target_os = "android"), not(feature = "design-fonts")))]
static FALLBACK_FONTS: OnceLock<Vec<FontArc>> = OnceLock::new();

#[cfg(all(target_arch = "wasm32", not(feature = "design-fonts")))]
static FALLBACK_NEEDED: AtomicBool = AtomicBool::new(false);

#[cfg(target_arch = "wasm32")]
pub fn fallback_fonts_needed() -> bool {
    #[cfg(not(feature = "design-fonts"))]
    { FALLBACK_NEEDED.load(Ordering::Relaxed) }
    #[cfg(feature = "design-fonts")]
    { false }
}

/// Supply fallback fonts at runtime, for hosts that download them separately from the engine
/// (browsers). Invalidate text layout when installing them after the engine starts.
#[cfg(all(not(target_os = "android"), not(feature = "design-fonts")))]
pub fn install_fallback_fonts(fonts: Vec<Vec<u8>>) -> anyhow::Result<()> {
    let fonts = fonts.into_iter().map(FontArc::try_from_vec).collect::<Result<_, _>>()?;
    let _ = FALLBACK_FONTS.set(fonts);
    #[cfg(target_arch = "wasm32")]
    FALLBACK_NEEDED.store(false, Ordering::Relaxed);
    Ok(())
}

#[cfg(all(not(target_os = "android"), not(feature = "design-fonts")))]
fn system_fonts() -> impl Iterator<Item = (usize, &'static FontArc)> {
    FALLBACK_FONTS.get().into_iter().flatten().enumerate().map(|(index, font)| (index + PRIMARY_FACES, font))
}

#[cfg(all(not(target_os = "android"), feature = "design-fonts"))]
fn system_fonts() -> impl Iterator<Item = (usize, &'static FontArc)> {
    static FONTS: OnceLock<[FontArc; 2]> = OnceLock::new();
    FONTS.get_or_init(|| [
        FontArc::try_from_slice(include_bytes!("../../../assets/fonts/NotoSansSymbols-Regular-Subsetted.ttf")).expect("bundled Noto Sans Symbols is valid"),
        FontArc::try_from_slice(include_bytes!("../../../assets/fonts/NotoSansSymbols-Regular-Subsetted2.ttf")).expect("bundled Noto Sans Symbols is valid"),
    ]).iter().enumerate().map(|(index, font)| (index + PRIMARY_FACES, font))
}

pub fn text_width(text: &str, size: f32) -> f32 {
    styled_text_width(text, size, TextStyle::default())
}

/// The advance of every ASCII digit when numbers are tabular: the widest digit of the weight.
pub fn tabular_digit_width(size: f32, weight: FontWeight) -> f32 {
    static WIDTHS: [OnceLock<f32>; PRIMARY_FACES] = [const { OnceLock::new() }; PRIMARY_FACES];
    let (index, font) = font_for_character('0', weight);
    size * WIDTHS[index.min(PRIMARY_FACES - 1)].get_or_init(|| {
        let scaled = font.as_scaled(PxScale::from(1.0));
        ('0'..='9').map(|digit| scaled.h_advance(scaled.glyph_id(digit))).fold(0.0, f32::max)
    })
}

pub fn styled_text_width(text: &str, size: f32, style: TextStyle) -> f32 {
    visual_styled_text_width(&visual_text(text), size, style)
}

pub fn visual_styled_text_width(text: &str, size: f32, style: TextStyle) -> f32 {
    TextWidth::new(size, style).push(text)
}

pub(crate) fn has_rtl(text: &str) -> bool {
    !ASCII_SCREEN && !text.is_ascii() && text.chars().any(|character| matches!(
        unicode_bidi::bidi_class(character), unicode_bidi::BidiClass::R | unicode_bidi::BidiClass::AL
    ))
}

pub fn visual_text(text: &str) -> std::borrow::Cow<'_, str> {
    if !has_rtl(text) { return std::borrow::Cow::Borrowed(text); }
    static SHAPER: OnceLock<arabic_reshaper::ArabicReshaper<'static>> = OnceLock::new();
    let shaper = SHAPER.get_or_init(|| {
        let mut shaper = arabic_reshaper::ArabicReshaper::new();
        shaper.configuration.insert("delete_harakat", false);
        shaper
    });
    let shaped = shaper.reshape(text);
    let bidi = unicode_bidi::BidiInfo::new(&shaped, None);
    let mut visual = String::with_capacity(shaped.len());
    for paragraph in &bidi.paragraphs {
        visual.push_str(&bidi.reorder_line(paragraph, paragraph.range.clone()));
    }
    std::borrow::Cow::Owned(visual)
}

pub(crate) struct TextWidth {
    size: f32,
    weight: FontWeight,
    spacing: f32,
    tabular_width: Option<f32>,
    previous: Option<(usize, ab_glyph::GlyphId)>,
    width: f32,
}

impl TextWidth {
    pub fn new(size: f32, style: TextStyle) -> Self {
        Self {
            size,
            weight: style.weight,
            spacing: style.letter_spacing_pixels(size),
            tabular_width: style.tabular_numbers.then(|| tabular_digit_width(size, style.weight)),
            previous: None,
            width: 0.0,
        }
    }

    pub fn push(&mut self, text: &str) -> f32 {
        if text.is_ascii() {
            for character in text.bytes() {
                self.push_character(character as char);
                self.width += self.spacing;
            }
        } else {
            for grapheme in text_graphemes(text) {
                self.width += self.spacing;
                if is_emoji_grapheme(grapheme) {
                    self.previous = None;
                    self.width += self.size;
                    continue;
                }
                for character in grapheme.chars() {
                    self.push_character(character);
                }
            }
        }
        self.width
    }

    fn push_character(&mut self, character: char) {
        if let Some(width) = self.tabular_width
            && character.is_ascii_digit()
        {
            self.width += width;
            self.previous = None;
            return;
        }
        let (index, font, glyph) = glyph_for_character(character, self.weight);
        let scaled = font.as_scaled(PxScale::from(self.size));
        if let Some((previous_index, previous_glyph)) = self.previous {
            if previous_index == index {
                self.width += scaled.kern(previous_glyph, glyph);
            }
        }
        self.width += scaled.h_advance(glyph);
        self.previous = Some((index, glyph));
    }
}
