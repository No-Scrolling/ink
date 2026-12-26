//! The phone's own fonts, as Android's text drawing chooses them.

use std::{ffi::{CStr, CString, c_char}, ptr::null_mut, sync::{OnceLock, RwLock}};

use ink_font::{Font, GlyphId};
use ink_protocol::hash_map::FxHashMap;

use super::{FontWeight, PRIMARY_FACES};

#[link(name = "android")]
unsafe extern "C" {
    fn AFontMatcher_create() -> *mut u8;
    fn AFontMatcher_destroy(matcher: *mut u8);
    fn AFontMatcher_setStyle(matcher: *mut u8, weight: u16, italic: bool);
    fn AFontMatcher_match(matcher: *const u8, family: *const c_char, text: *const u16, length: u32, run: *mut u32) -> *mut u8;
    fn AFont_close(font: *mut u8);
    fn AFont_getFontFilePath(font: *const u8) -> *const c_char;
    fn AFont_getCollectionIndex(font: *const u8) -> usize;
    fn AFont_getAxisCount(font: *const u8) -> usize;
}

/// Asks for a character's plain form, which has an outline to rasterise.
const TEXT_STYLE: u16 = 0xfe0e;

/// The static Roboto that Android 14 and later ship for renderers without variable font support.
const FALLBACK: &CStr = c"/system/fonts/RobotoStatic-Regular.ttf";

/// A face in a font file.
#[derive(PartialEq)]
struct Face {
    path: CString,
    index: u32,
    variable: bool,
}

impl Face {
    /// The face that Android draws the character with in its default sans-serif family.
    fn of(character: char, weight: FontWeight) -> Self {
        let mut text = [TEXT_STYLE; 3];
        let length = character.encode_utf16(&mut text).len() + 1;
        // SAFETY: matching always finds a font, whose path lives as long as it does.
        unsafe {
            let matcher = AFontMatcher_create();
            AFontMatcher_setStyle(matcher, weight.value(), false);
            let font = AFontMatcher_match(matcher, c"sans-serif".as_ptr(), text.as_ptr(), length as u32, null_mut());
            AFontMatcher_destroy(matcher);
            let face = Self {
                path: CStr::from_ptr(AFont_getFontFilePath(font)).to_owned(),
                index: AFont_getCollectionIndex(font) as u32,
                variable: AFont_getAxisCount(font) != 0,
            };
            AFont_close(font);
            face
        }
    }

    /// The face this one is a copy of, if its glyphs are squeezed into the height of Latin text.
    /// TextView draws with the full height for apps targeting API 35+, but Android 14's font
    /// matcher takes a request for that as one for the copies.
    fn full_height(&self) -> Option<Self> {
        let path = self.path.to_bytes();
        let mark = path.windows(3).position(|part| part == b"UI-")?;
        [&path[mark + 2..], b"-VF.ttf"].into_iter()
            .filter_map(|end| CString::new([&path[..mark], end].concat()).ok())
            .find(|path| unsafe { libc::access(path.as_ptr(), libc::R_OK) } == 0)
            .map(|path| Self { path, ..*self })
    }

    /// Maps the file for good. The OS pages in only what is used.
    fn open(&self) -> Option<(&'static [u8], Font<'static>)> {
        // SAFETY: system fonts are read-only, and the mapping stays.
        let data = unsafe {
            let file = libc::open(self.path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC);
            let length = libc::lseek(file, 0, libc::SEEK_END) as usize;
            let data = libc::mmap(null_mut(), length, libc::PROT_READ, libc::MAP_PRIVATE, file, 0);
            libc::close(file);
            if data == libc::MAP_FAILED { return None; }
            std::slice::from_raw_parts(data.cast(), length)
        };
        Some((data, Font::parse(data, self.index)?))
    }
}

/// Android's default sans-serif family, or a single fallback face when Ink cannot draw that.
///
/// Ink draws static faces only. It draws a variable font at its default instance, so it
/// cannot honour the weights that axes select; such families are left out.
pub(super) struct SystemFamily {
    regular: Face,
    data: &'static [u8],
    font: Font<'static>,
    /// Faces of the other weights, by slot. The regular slot stays empty.
    lighter: [OnceLock<Option<Font<'static>>>; PRIMARY_FACES],
}

impl SystemFamily {
    pub(super) fn load() -> Self {
        [Face::of('a', FontWeight::Regular), Face { path: FALLBACK.to_owned(), index: 0, variable: false }].into_iter()
            .filter(|face| !face.variable)
            .find_map(|regular| regular.open().map(|(data, font)| Self { regular, data, font, lighter: Default::default() }))
            .expect("no usable system font")
    }

    /// The face for `weight` and its font index. A weight without a face of its own that opens
    /// uses the regular face, which keeps the family's metrics.
    pub(super) fn face(&'static self, weight: FontWeight) -> (usize, &'static Font<'static>) {
        if weight == FontWeight::Regular { return (0, &self.font); }
        self.lighter[weight.slot()].get_or_init(|| {
            let lighter = Face::of('a', weight);
            if self.regular.path.as_c_str() == FALLBACK || lighter.variable || lighter == self.regular { return None; }
            Some(lighter.open()?.1)
        }).as_ref().map_or((0, &self.font), |font| (weight.slot(), font))
    }

    pub(super) fn regular(&self) -> &Font<'static> {
        &self.font
    }

    pub(super) fn regular_data(&self) -> (&'static [u8], u32) {
        (self.data, self.regular.index)
    }
}

type Resolved = Option<(usize, &'static Font<'static>, GlyphId)>;

/// The fonts used for characters which the primary faces lack.
#[derive(Default)]
struct Fallbacks {
    // A file which does not open keeps its place, so that no font changes index.
    fonts: Vec<(Face, Option<&'static Font<'static>>)>,
    characters: FxHashMap<char, Resolved>,
}

/// The fallback font that draws the character, with its font index and glyph.
pub(super) fn fallback(character: char) -> Resolved {
    static FALLBACKS: RwLock<Option<Fallbacks>> = RwLock::new(None);
    if let Some(known) = FALLBACKS.read().unwrap().as_ref().and_then(|fallbacks| fallbacks.characters.get(&character)) {
        return *known;
    }
    let mut fallbacks = FALLBACKS.write().unwrap();
    let Fallbacks { fonts, characters } = fallbacks.get_or_insert_default();
    // Joiners, direction marks and the like show nothing, as a zero-width space does.
    const NOTHING: char = '\u{200b}';
    let shown = match character {
        '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' => NOTHING,
        _ => character,
    };
    let mut draw = |face: Face| {
        let index = fonts.iter().position(|(known, _)| *known == face).unwrap_or_else(|| {
            let font = face.open().map(|(_, font)| &*Box::leak(Box::new(font)));
            fonts.push((face, font));
            fonts.len() - 1
        });
        let font = fonts[index].1?;
        let glyph = font.glyph_id(shown);
        let drawable = shown.is_whitespace() || shown == NOTHING || font.outline(glyph).is_some();
        // Primary faces own the lowest indices.
        (glyph.0 != 0 && drawable).then_some((index + PRIMARY_FACES, font, glyph))
    };
    let face = Face::of(shown, FontWeight::Regular);
    let resolved = face.full_height().and_then(&mut draw).or_else(|| draw(face));
    characters.insert(character, resolved);
    resolved
}
