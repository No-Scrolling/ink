//! Puts a line of mixed direction text into visual order, by UAX #9. Android has the algorithm
//! in ICU; other hosts carry `unicode-bidi`. Neither mirrors brackets nor drops controls.

/// The text with each of its paragraphs reordered, taking its direction from its first strong
/// character.
#[cfg(not(target_os = "android"))]
pub(crate) fn reorder(text: &str) -> String {
    let bidi = unicode_bidi::BidiInfo::new_with_data_source(&crate::unicode::Bidi, text, None);
    let mut visual = String::with_capacity(text.len());
    for paragraph in &bidi.paragraphs {
        visual.push_str(&bidi.reorder_line(paragraph, paragraph.range.clone()));
    }
    visual
}

#[cfg(target_os = "android")]
pub(crate) use icu::reorder;

#[cfg(target_os = "android")]
mod icu {
    use std::ptr::{null_mut, NonNull};

    /// `UBIDI_DEFAULT_LTR`.
    const DEFAULT_LTR: u8 = 0xfe;

    // In libicu.so since API 31; apps need API 34.
    #[link(name = "icu")]
    unsafe extern "C" {
        fn ubidi_open() -> *mut u8;
        fn ubidi_close(bidi: *mut u8);
        fn ubidi_setPara(bidi: *mut u8, text: *const u16, length: i32, level: u8, levels: *mut u8, error: *mut i32);
        fn ubidi_countRuns(bidi: *mut u8, error: *mut i32) -> i32;
        fn ubidi_getVisualRun(bidi: *mut u8, index: i32, start: *mut i32, length: *mut i32) -> i32;
    }

    struct Bidi(NonNull<u8>);

    impl Bidi {
        fn new() -> Self {
            Self(NonNull::new(unsafe { ubidi_open() }).expect("ICU allocates"))
        }
    }

    impl Drop for Bidi {
        fn drop(&mut self) {
            unsafe { ubidi_close(self.0.as_ptr()) }
        }
    }

    /// Whether the character ends a paragraph, which is bidirectional class B.
    fn separates(character: char) -> bool {
        matches!(character, '\n' | '\r' | '\u{1c}'..='\u{1e}' | '\u{85}' | '\u{2029}')
    }

    pub(crate) fn reorder(text: &str) -> String {
        let bidi = Bidi::new();
        let mut visual = String::with_capacity(text.len());
        let mut units = Vec::new();
        // One paragraph at a time: ICU joins a carriage return to the line feed after it.
        for paragraph in text.split_inclusive(separates) {
            units.clear();
            units.extend(paragraph.encode_utf16());
            // ICU skips every call once one has failed, which leaves no runs.
            let mut error = 0;
            // SAFETY: the units stay put until the runs are read, and every pointer is to a local.
            unsafe {
                ubidi_setPara(bidi.0.as_ptr(), units.as_ptr(), units.len() as i32, DEFAULT_LTR, null_mut(), &mut error);
                for run in 0..ubidi_countRuns(bidi.0.as_ptr(), &mut error) {
                    let (mut start, mut length) = (0, 0);
                    let right_to_left = ubidi_getVisualRun(bidi.0.as_ptr(), run, &mut start, &mut length) != 0;
                    let run = &units[start as usize..(start + length) as usize];
                    let characters = char::decode_utf16(run.iter().copied()).map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER));
                    let from = visual.len();
                    visual.extend(characters);
                    if right_to_left { reverse(&mut visual, from); }
                }
            }
            debug_assert_eq!(error, 0);
        }
        visual
    }

    /// Reverses the characters from `from` onwards.
    fn reverse(text: &mut String, from: usize) {
        let reversed: String = text[from..].chars().rev().collect();
        text.replace_range(from.., &reversed);
    }
}
