//! The Unicode properties Ink reads for each character, from one table in place of the tables of
//! four crates, and the rules two of them apply. `scripts/update_unicode_table.py` writes the
//! table from those crates' data, so the results are theirs. Android's ICU has the line break and
//! bidirectional classes, so its table leaves them out. ICU's Unicode is older than the crates' for
//! grapheme clusters and emoji, which therefore stay in the table.
use std::sync::OnceLock;

#[cfg(not(target_os = "android"))]
use unicode_bidi::{BidiClass, BidiDataSource};

#[cfg(not(target_os = "android"))]
const DATA: &[u8] = include_bytes!("unicode.bin");
#[cfg(target_os = "android")]
const DATA: &[u8] = include_bytes!("unicode-android.bin");
/// The bytes of the line break classes of Latin-1 that Android's table holds after the pairs.
const LATIN_1: usize = if cfg!(target_os = "android") { 256 } else { 0 };
/// How many properties a code point has in the table: the grapheme class and emoji flags, then
/// the line break and bidirectional classes.
const WIDTH: usize = if cfg!(target_os = "android") { 2 } else { 4 };
/// The states and classes of the line breaker's table of pairs.
const STATES: usize = 53;
const BREAK_CLASSES: usize = 44;
const PAIRS: usize = STATES * BREAK_CLASSES;
const BLOCK: usize = 128;
const BLOCKS: usize = 0x11_0000 / BLOCK;

struct Table<const N: usize> {
    index: Box<[u16; BLOCKS]>,
    blocks: Vec<u8>,
    classes: &'static [[u8; N]],
}

fn table() -> &'static Table<WIDTH> {
    static TABLE: OnceLock<Table<WIDTH>> = OnceLock::new();
    TABLE.get_or_init(|| Table::expand(&DATA[PAIRS + LATIN_1..]))
}

impl<const N: usize> Table<N> {
    /// Spreads the runs over blocks, sharing one block between all those a single class fills.
    fn expand(data: &'static [u8]) -> Self {
        let (classes, data) = data[1..].split_at((data[0] as usize + 1) * N);
        let classes = classes.as_chunks().0;
        let count = u16::from_le_bytes([data[0], data[1]]) as usize;
        let mut lengths = &data[2..];
        let mut lengths_read = Vec::with_capacity(count);
        for _ in 0..count {
            let mut length = 0;
            for shift in (0..).step_by(7) {
                let byte = lengths[0];
                lengths = &lengths[1..];
                length |= usize::from(byte & 127) << shift;
                if byte < 128 { break; }
            }
            lengths_read.push(length);
        }
        let mut runs = lengths_read.into_iter().zip(lengths.iter().copied());
        let mut index = Box::new([0; BLOCKS]);
        let mut blocks = Vec::new();
        let mut uniform = [None; 256];
        let (mut left, mut class) = (0, 0);
        for entry in index.iter_mut() {
            if left == 0 { (left, class) = runs.next().expect("the runs cover every code point"); }
            let next = (blocks.len() / BLOCK) as u16;
            if left >= BLOCK {
                *entry = *uniform[class as usize].get_or_insert_with(|| {
                    blocks.resize(blocks.len() + BLOCK, class);
                    next
                });
                left -= BLOCK;
                continue;
            }
            *entry = next;
            let end = blocks.len() + BLOCK;
            while blocks.len() < end {
                if left == 0 { (left, class) = runs.next().expect("the runs cover every code point"); }
                let filled = left.min(end - blocks.len());
                blocks.resize(blocks.len() + filled, class);
                left -= filled;
            }
        }
        blocks.shrink_to_fit();
        Self { index, blocks, classes }
    }

    fn properties(&self, character: char) -> [u8; N] {
        let code = character as usize;
        let block = usize::from(self.index[code / BLOCK]);
        self.classes[usize::from(self.blocks[block * BLOCK + code % BLOCK])]
    }
}

fn properties(character: char) -> [u8; WIDTH] {
    table().properties(character)
}

/// Android's ICU, in libicu.so since API 31; apps need API 34.
#[cfg(target_os = "android")]
mod icu {
    #[link(name = "icu")]
    unsafe extern "C" {
        pub safe fn u_getIntPropertyValue(code: i32, property: i32) -> i32;
        pub safe fn u_charDirection(code: i32) -> i32;
    }

    /// `UCHAR_LINE_BREAK`.
    pub const LINE_BREAK: i32 = 0x1008;
    /// The table of pairs' class for each of ICU's `ULineBreak`. The classes of Unicode 15.1 for
    /// Brahmic scripts take the ones their characters had before it.
    pub const BREAK_CLASSES: [u8; 48] = [
        42, 28, 29, 11, 12, 13, 0, 15, 16, 3, 1, 18, 8, 14, 36, 19, 23, 2, 20, 24, 21, 25, 26, 22,
        41, 5, 9, 27, 7, 4, 6, 33, 34, 37, 39, 38, 17, 30, 35, 40, 31, 32, 10, 29, 29, 29, 3, 3,
    ];
}

/// The line break class, numbered as `unicode-linebreak` does.
fn line_break(character: char) -> u8 {
    #[cfg(not(target_os = "android"))]
    {
        properties(character)[2]
    }
    #[cfg(target_os = "android")]
    {
        let code = character as usize;
        if code < LATIN_1 { return DATA[PAIRS + code]; }
        let class = icu::u_getIntPropertyValue(code as i32, icu::LINE_BREAK);
        // A class from a later Unicode is taken for a letter.
        icu::BREAK_CLASSES.get(class as usize).copied().unwrap_or(29)
    }
}

#[cfg(not(target_os = "android"))]
const BIDI_CLASSES: [BidiClass; 23] = {
    use BidiClass::*;
    [L, R, AL, EN, ES, ET, AN, CS, NSM, BN, B, S, WS, ON, LRE, LRO, RLE, RLO, PDF, LRI, RLI, FSI, PDI]
};

/// Whether the bidirectional class is R or AL, the second and third of `BIDI_CLASSES`.
#[cfg(not(target_os = "android"))]
pub(crate) fn is_rtl(character: char) -> bool {
    matches!(properties(character)[3], 1 | 2)
}

/// Whether the bidirectional class is R or AL, ICU's 1 and 13. No script before Hebrew has them.
#[cfg(target_os = "android")]
pub(crate) fn is_rtl(character: char) -> bool {
    character >= '\u{590}' && matches!(icu::u_charDirection(character as i32), 1 | 13)
}

#[cfg(not(target_os = "android"))]
pub(crate) fn bidi_class(character: char) -> BidiClass {
    BIDI_CLASSES[usize::from(properties(character)[3])]
}

/// The data `unicode-bidi` runs its algorithm on.
#[cfg(not(target_os = "android"))]
pub(crate) struct Bidi;

#[cfg(not(target_os = "android"))]
impl BidiDataSource for Bidi {
    fn bidi_class(&self, character: char) -> BidiClass {
        bidi_class(character)
    }
}

/// Whether the character has the `Emoji` property, and `Emoji_Presentation`.
pub(crate) fn emoji(character: char) -> (bool, bool) {
    let flags = properties(character)[1];
    (flags & 1 != 0, flags & 2 != 0)
}

/// The byte offsets at which a line may or must end, as `unicode-linebreak` finds them.
pub(crate) fn line_breaks(text: &str) -> impl Iterator<Item = usize> + '_ {
    const ALLOWED: u8 = 0x80;
    const MANDATORY: u8 = 0x40;
    const ZERO_WIDTH_JOINER: u8 = 10;
    const END: u8 = 43;
    let mut state = 44;
    let mut joined = false;
    text.char_indices()
        .map(|(index, character)| (index, line_break(character)))
        .chain([(text.len(), END)])
        .filter_map(move |(index, class)| {
            let pair = DATA[usize::from(state) * BREAK_CLASSES + usize::from(class)];
            // The pair table leaves out the zero width joiner, which only a mandatory break passes.
            let breaks = pair & ALLOWED != 0 && (!joined || pair & MANDATORY != 0);
            state = pair & !(ALLOWED | MANDATORY);
            joined = class == ZERO_WIDTH_JOINER;
            breaks.then_some(index)
        })
}

// Grapheme_Cluster_Break, with Extended_Pictographic and the Indic_Conjunct_Break consonants.
const ANY: u8 = 0;
const CR: u8 = 1;
const CONTROL: u8 = 2;
const EXTEND: u8 = 3;
const PICTOGRAPHIC: u8 = 4;
const CONSONANT: u8 = 5;
const HANGUL_L: u8 = 6;
const LF: u8 = 7;
const HANGUL_LV: u8 = 8;
const HANGUL_LVT: u8 = 9;
const PREPEND: u8 = 10;
const REGIONAL: u8 = 11;
const SPACING_MARK: u8 = 12;
const HANGUL_T: u8 = 13;
const HANGUL_V: u8 = 14;
const ZWJ: u8 = 15;
const LINKER: u8 = 0x10;
const CONJUNCT_EXTEND: u8 = 0x20;

/// What the rules that look further back than one character remember of a cluster.
#[derive(Default)]
struct Cluster {
    previous: u8,
    /// An Indic consonant, then whether a linker followed it (GB9c).
    consonant: bool,
    linked: bool,
    /// An emoji and its extends, then whether a joiner ends them (GB11).
    pictographic: bool,
    joined: bool,
    /// Whether an odd number of regional indicators end the cluster (GB12, GB13).
    odd_regional: bool,
}

impl Cluster {
    fn push(&mut self, grapheme: u8) {
        let class = grapheme & 0x0f;
        if grapheme & LINKER != 0 {
            self.linked = self.consonant;
        } else if grapheme & CONJUNCT_EXTEND == 0 {
            self.consonant = class == CONSONANT;
            self.linked = false;
        }
        self.joined = class == ZWJ && self.pictographic;
        self.pictographic = class == PICTOGRAPHIC || (class == EXTEND && self.pictographic);
        self.odd_regional = class == REGIONAL && !self.odd_regional;
        self.previous = class;
    }

    /// Whether the rules of UAX #29 keep the next character in this cluster.
    fn takes(&self, next: u8) -> bool {
        match (self.previous, next & 0x0f) {
            (CR, LF) => true,
            (CONTROL | CR | LF, _) | (_, CONTROL | CR | LF) => false,
            (HANGUL_L, HANGUL_L | HANGUL_V | HANGUL_LV | HANGUL_LVT)
            | (HANGUL_LV | HANGUL_V, HANGUL_V | HANGUL_T)
            | (HANGUL_LVT | HANGUL_T, HANGUL_T)
            | (_, EXTEND | ZWJ | SPACING_MARK)
            | (PREPEND, _) => true,
            (_, CONSONANT) => self.linked,
            (ZWJ, PICTOGRAPHIC) => self.joined,
            (REGIONAL, REGIONAL) => self.odd_regional,
            _ => false,
        }
    }
}

fn grapheme(character: char) -> u8 {
    match character {
        ' '..='~' => ANY,
        _ => properties(character)[0],
    }
}

/// The length in bytes of the extended grapheme cluster that starts the text.
pub(crate) fn grapheme_length(text: &str) -> usize {
    let mut characters = text.char_indices();
    let Some((_, first)) = characters.next() else { return 0 };
    let mut cluster = Cluster::default();
    cluster.push(grapheme(first));
    for (index, character) in characters {
        let next = grapheme(character);
        if !cluster.takes(next) { return index; }
        cluster.push(next);
    }
    text.len()
}

#[cfg(test)]
#[path = "../../../test/unit/core-unicode.rs"]
mod tests;
