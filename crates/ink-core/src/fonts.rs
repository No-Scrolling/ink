use std::sync::OnceLock;
#[cfg(all(target_arch = "wasm32", not(feature = "design-fonts")))]
use std::sync::atomic::{AtomicBool, Ordering};

use ab_glyph::{Font, FontArc, GlyphId, PxScale, ScaleFont};
use unicode_segmentation::UnicodeSegmentation;

use crate::is_emoji_grapheme;

#[cfg(any(target_os = "android", test))]
mod android;

pub fn text_graphemes(text: &str) -> impl Iterator<Item = &str> {
    enum Graphemes<'a> {
        Ascii(&'a str),
        Unicode(unicode_segmentation::Graphemes<'a>),
    }

    impl<'a> Iterator for Graphemes<'a> {
        type Item = &'a str;

        fn next(&mut self) -> Option<Self::Item> {
            match self {
                Self::Ascii(text) => {
                    if text.is_empty() { return None; }
                    // CRLF is the only multi-byte grapheme entirely within ASCII.
                    let length = if text.starts_with("\r\n") { 2 } else { 1 };
                    let (grapheme, rest) = text.split_at(length);
                    *text = rest;
                    Some(grapheme)
                }
                Self::Unicode(text) => text.next(),
            }
        }
    }

    if text.is_ascii() { Graphemes::Ascii(text) } else { Graphemes::Unicode(text.graphemes(true)) }
}

pub fn font_for_character(character: char) -> (usize, &'static FontArc) {
    let (index, font, _) = glyph_for_character(character);
    (index, font)
}

fn glyph_for_character(character: char) -> (usize, &'static FontArc, GlyphId) {
    static PRIMARY: OnceLock<FontArc> = OnceLock::new();
    let primary = PRIMARY.get_or_init(|| {
        FontArc::try_from_slice(crate::primary_font_bytes()).expect("Public Sans is valid")
    });
    let glyph = if character.is_ascii() {
        static ASCII: OnceLock<[GlyphId; 128]> = OnceLock::new();
        ASCII.get_or_init(|| std::array::from_fn(|code| primary.glyph_id(code as u8 as char)))[character as usize]
    } else {
        primary.glyph_id(character)
    };
    if glyph.0 != 0 {
        return (0, primary, glyph);
    }
    #[cfg(all(target_arch = "wasm32", not(feature = "design-fonts")))]
    if !character.is_control() && FALLBACK_FONTS.get().is_none() {
        FALLBACK_NEEDED.store(true, Ordering::Relaxed);
    }
    #[cfg(target_os = "android")]
    {
        static FONTS: OnceLock<android::SystemFonts> = OnceLock::new();
        if let Some(resolved) = FONTS.get_or_init(android::SystemFonts::load).resolve(character) {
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
    (0, primary, glyph)
}

#[cfg(all(target_arch = "wasm32", feature = "external-primary-font"))]
static PRIMARY_FONT: OnceLock<Vec<u8>> = OnceLock::new();

#[cfg(all(target_arch = "wasm32", feature = "external-primary-font"))]
pub fn primary_font_bytes() -> &'static [u8] {
    PRIMARY_FONT.get().expect("Public Sans must be installed before starting the engine")
}

#[cfg(all(target_arch = "wasm32", feature = "external-primary-font"))]
pub fn install_primary_font(bytes: Vec<u8>) -> anyhow::Result<()> {
    ab_glyph::FontRef::try_from_slice(&bytes)?;
    let _ = PRIMARY_FONT.set(bytes);
    Ok(())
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
    FALLBACK_FONTS.get().into_iter().flatten().enumerate().map(|(index, font)| (index + 1, font))
}

#[cfg(all(not(target_os = "android"), feature = "design-fonts"))]
fn system_fonts() -> impl Iterator<Item = (usize, &'static FontArc)> {
    static FONTS: OnceLock<[FontArc; 2]> = OnceLock::new();
    FONTS.get_or_init(|| [
        FontArc::try_from_slice(include_bytes!("../../../assets/fonts/NotoSansSymbols-Regular-Subsetted.ttf")).expect("bundled Noto Sans Symbols is valid"),
        FontArc::try_from_slice(include_bytes!("../../../assets/fonts/NotoSansSymbols-Regular-Subsetted2.ttf")).expect("bundled Noto Sans Symbols is valid"),
    ]).iter().enumerate().map(|(index, font)| (index + 1, font))
}

pub fn text_width(text: &str, size: f32) -> f32 {
    text_width_with_numbers(text, size, false)
}

pub fn tabular_digit_width(size: f32) -> f32 {
    static WIDTH: OnceLock<f32> = OnceLock::new();
    size * WIDTH.get_or_init(|| {
        let (_, font) = font_for_character('0');
        let scaled = font.as_scaled(PxScale::from(1.0));
        ('0'..='9').map(|digit| scaled.h_advance(scaled.glyph_id(digit))).fold(0.0, f32::max)
    })
}

pub fn text_width_with_numbers(text: &str, size: f32, tabular_numbers: bool) -> f32 {
    visual_text_width_with_numbers(&visual_text(text), size, tabular_numbers)
}

pub fn visual_text_width_with_numbers(text: &str, size: f32, tabular_numbers: bool) -> f32 {
    TextWidth::new(size, tabular_numbers).push(text)
}

pub(crate) fn has_rtl(text: &str) -> bool {
    !text.is_ascii() && text.chars().any(|character| matches!(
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
    tabular_width: Option<f32>,
    previous: Option<(usize, ab_glyph::GlyphId)>,
    width: f32,
}

impl TextWidth {
    pub fn new(size: f32, tabular_numbers: bool) -> Self {
        Self {
            size,
            tabular_width: tabular_numbers.then(|| tabular_digit_width(size)),
            previous: None,
            width: 0.0,
        }
    }

    pub fn push(&mut self, text: &str) -> f32 {
        if text.is_ascii() {
            for character in text.bytes() {
                self.push_character(character as char);
            }
        } else {
            for grapheme in text_graphemes(text) {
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
        let (index, font, glyph) = glyph_for_character(character);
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
