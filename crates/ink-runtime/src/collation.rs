//! Puts text in the order that the readers of a language expect. Android and macOS have ICU, so no
//! app carries its data. Hosts without it compare code points.
use std::{cell::RefCell, cmp::Ordering};

/// Text as an engine holds it.
#[derive(Clone, Copy)]
pub(crate) enum Text<'a> {
    Latin1(&'a [u8]),
    Wide(&'a [u16]),
}

impl Text<'_> {
    /// Gives `read` the text as UTF-16, copying what is short to the stack.
    fn wide<T>(self, read: impl FnOnce(&[u16]) -> T) -> T {
        match self {
            Text::Wide(units) => read(units),
            Text::Latin1(bytes) => {
                let mut short = [0; 128];
                if let Some(units) = short.get_mut(..bytes.len()) {
                    for (unit, &byte) in units.iter_mut().zip(bytes) {
                        *unit = byte.into();
                    }
                    read(units)
                } else {
                    read(&bytes.iter().map(|&byte| byte.into()).collect::<Vec<_>>())
                }
            }
        }
    }
}

thread_local! {
    /// The collators that a runtime has opened, which has a thread of its own. Not in the runtime, so
    /// that apps which sort nothing carry no code to close them. The first is the default locale's.
    static OPENED: RefCell<Vec<(String, Option<icu::Collator>)>> = const { RefCell::new(Vec::new()) };
}

/// The number of the collator for a language tag, whose `-u-` part holds its options.
pub(crate) fn open(tag: &str) -> u32 {
    OPENED.with_borrow_mut(|opened| {
        open_default(opened);
        let known = opened.iter().position(|(known, _)| known == tag);
        known.unwrap_or_else(|| {
            opened.push((tag.into(), icu::Collator::open(tag)));
            opened.len() - 1
        }) as u32
    })
}

/// Compares with a collator that `open` returned, or with 0 for the default locale's.
pub(crate) fn compare(number: u32, a: Text<'_>, b: Text<'_>) -> Ordering {
    OPENED.with_borrow_mut(|opened| {
        open_default(opened);
        match opened.get(number as usize) {
            Some((_, Some(collator))) => collator.compare(a, b),
            _ => a.wide(|a| b.wide(|b| points(a).cmp(points(b)))),
        }
    })
}

fn open_default(opened: &mut Vec<(String, Option<icu::Collator>)>) {
    if opened.is_empty() {
        let tag = format!("{}-u-kk", default_locale());
        let collator = icu::Collator::open(&tag);
        opened.push((tag, collator));
    }
}

fn points(units: &[u16]) -> impl Iterator<Item = u32> {
    char::decode_utf16(units.iter().copied())
        .map(|point| point.map_or_else(|lone| lone.unpaired_surrogate().into(), u32::from))
}

/// Answers a question about locales. `None` means there is no such locale.
pub(crate) fn ask(question: u32, tag: &str) -> Option<String> {
    match question {
        0 if tag.is_empty() => Some(default_locale()),
        0 => icu::canonical(tag),
        _ => icu::describe(tag),
    }
}

/// That of the device, without the user's settings in it. Hosts use one, so that what they do repeats.
fn default_locale() -> String {
    let device = if cfg!(target_os = "android") { icu::default_locale() } else { None };
    device
        .and_then(|tag| tag.split("-u-").next().map(str::to_owned))
        .filter(|tag| tag != "und")
        .unwrap_or_else(|| "en-US".into())
}

#[cfg(any(target_os = "android", target_os = "macos"))]
mod icu {
    use super::{Ordering, Text};
    use std::ffi::{CStr, CString, c_char, c_void};

    // In libicu.so since API 31; apps need API 34.
    #[cfg_attr(target_os = "android", link(name = "icu"))]
    #[cfg_attr(target_os = "macos", link(name = "icucore"))]
    unsafe extern "C" {
        fn ucol_open(locale: *const c_char, error: &mut i32) -> *mut c_void;
        fn ucol_close(collator: *mut c_void);
        fn ucol_strcoll(collator: *const c_void, a: *const u16, a_length: i32, b: *const u16, b_length: i32) -> i32;
        fn ucol_getAttribute(collator: *const c_void, attribute: i32, error: &mut i32) -> i32;
        fn ucol_getFunctionalEquivalent(
            to: *mut c_char, room: i32, keyword: *const c_char, locale: *const c_char, available: *mut i8, error: &mut i32,
        ) -> i32;
        fn ucol_getKeywordValuesForLocale(
            keyword: *const c_char, locale: *const c_char, common: i8, error: &mut i32,
        ) -> *mut c_void;
        fn uenum_next(list: *mut c_void, length: *mut i32, error: &mut i32) -> *const c_char;
        fn uenum_close(list: *mut c_void);
        fn uloc_addLikelySubtags(locale: *const c_char, to: *mut c_char, room: i32, error: &mut i32) -> i32;
        fn uloc_canonicalize(locale: *const c_char, to: *mut c_char, room: i32, error: &mut i32) -> i32;
        fn uloc_countAvailable() -> i32;
        fn uloc_forLanguageTag(
            tag: *const c_char, to: *mut c_char, room: i32, parsed: *mut i32, error: &mut i32,
        ) -> i32;
        fn uloc_getAvailable(index: i32) -> *const c_char;
        fn uloc_getDefault() -> *const c_char;
        fn uloc_toLanguageTag(locale: *const c_char, to: *mut c_char, room: i32, strict: i8, error: &mut i32) -> i32;
        fn uloc_toUnicodeLocaleType(keyword: *const c_char, value: *const c_char) -> *const c_char;
    }

    // From `unicode/ucol.h`.
    const ALTERNATE_HANDLING: i32 = 1;
    const CASE_FIRST: i32 = 2;
    const CASE_LEVEL: i32 = 3;
    const STRENGTH: i32 = 5;
    const NUMERIC: i32 = 7;
    const TERTIARY: i32 = 2;
    const OFF: i32 = 16;
    const ON: i32 = 17;
    const SHIFTED: i32 = 20;
    const LOWER_FIRST: i32 = 24;
    const UPPER_FIRST: i32 = 25;

    /// The text that a function of ICU writes, unless it fails.
    fn written(write: impl FnOnce(*mut c_char, i32, &mut i32) -> i32) -> Option<CString> {
        let mut text = [0_u8; 256];
        let mut error = 0;
        // One byte stays 0, to end the text.
        write(text.as_mut_ptr().cast(), 255, &mut error);
        (error <= 0).then(|| CStr::from_bytes_until_nul(&text).unwrap_or_default().to_owned())
    }

    fn locale(tag: &str) -> Option<CString> {
        let tag = CString::new(tag).ok()?;
        written(|to, room, error| unsafe {
            uloc_forLanguageTag(tag.as_ptr(), to, room, std::ptr::null_mut(), error)
        })
    }

    fn language_tag(locale: &CStr) -> Option<String> {
        written(|to, room, error| unsafe { uloc_toLanguageTag(locale.as_ptr(), to, room, 1, error) })?.into_string().ok()
    }

    pub(super) fn default_locale() -> Option<String> {
        language_tag(unsafe { CStr::from_ptr(uloc_getDefault()) })
    }

    pub(super) fn canonical(tag: &str) -> Option<String> {
        let locale = locale(tag)?;
        language_tag(&written(|to, room, error| unsafe { uloc_canonicalize(locale.as_ptr(), to, room, error) })?)
    }

    /// Which case the locale puts first, whether it ignores punctuation, and its other orders.
    pub(super) fn describe(tag: &str) -> Option<String> {
        let locale = locale(tag)?;
        // ICU lists `zh_Hant_TW` and not `zh_TW`, which means the same.
        let full = written(|to, room, error| unsafe { uloc_addLikelySubtags(locale.as_ptr(), to, room, error) })?;
        (0..unsafe { uloc_countAvailable() })
            .map(|index| unsafe { CStr::from_ptr(uloc_getAvailable(index)) })
            .find(|&known| known == &*locale || known == &*full)?;
        let collator = Collator::open(tag)?;
        let case = match collator.attribute(CASE_FIRST) {
            UPPER_FIRST => "upper",
            LOWER_FIRST => "lower",
            _ => "false",
        };
        let mut description = format!("{case} {}", collator.attribute(ALTERNATE_HANDLING) == SHIFTED);
        let mut error = 0;
        let types = unsafe { ucol_getKeywordValuesForLocale(c"collation".as_ptr(), locale.as_ptr(), 1, &mut error) };
        while error <= 0 {
            let name = unsafe { uenum_next(types, std::ptr::null_mut(), &mut error) };
            if name.is_null() {
                break;
            }
            let name = unsafe { uloc_toUnicodeLocaleType(c"collation".as_ptr(), name) };
            if !name.is_null() {
                description.push(' ');
                description.push_str(&unsafe { CStr::from_ptr(name) }.to_string_lossy());
            }
        }
        unsafe { uenum_close(types) };
        Some(description)
    }

    pub(super) struct Collator {
        icu: *mut c_void,
        /// Whether `compare_ascii` gives the same answers, and if so whether case counts.
        pub(super) ascii: Option<bool>,
    }

    impl Collator {
        pub(super) fn open(tag: &str) -> Option<Self> {
            let locale = locale(tag)?;
            let mut error = 0;
            let icu = unsafe { ucol_open(locale.as_ptr(), &mut error) };
            if icu.is_null() {
                return None;
            }
            let mut collator = Self { icu, ascii: None };
            let rules = written(|to, room, error| unsafe {
                let mut available = 0;
                ucol_getFunctionalEquivalent(to, room, c"collation".as_ptr(), locale.as_ptr(), &mut available, error)
            });
            let strength = collator.attribute(STRENGTH);
            if rules.as_deref() == Some(c"root")
                && strength <= TERTIARY
                && [CASE_FIRST, NUMERIC].map(|attribute| collator.attribute(attribute)) == [OFF; 2]
                && collator.attribute(ALTERNATE_HANDLING) != SHIFTED
            {
                collator.ascii = Some(strength == TERTIARY || collator.attribute(CASE_LEVEL) == ON);
            }
            Some(collator)
        }

        fn attribute(&self, attribute: i32) -> i32 {
            unsafe { ucol_getAttribute(self.icu, attribute, &mut 0) }
        }

        pub(super) fn compare(&self, a: Text<'_>, b: Text<'_>) -> Ordering {
            let quick = self.ascii.and_then(|cased| match (a, b) {
                (Text::Latin1(a), Text::Latin1(b)) => compare_ascii(a, b, cased),
                (Text::Latin1(a), Text::Wide(b)) => compare_ascii(a, b, cased),
                (Text::Wide(a), Text::Latin1(b)) => compare_ascii(a, b, cased),
                (Text::Wide(a), Text::Wide(b)) => compare_ascii(a, b, cased),
            });
            quick.unwrap_or_else(|| self.compare_all(a, b))
        }

        pub(super) fn compare_all(&self, a: Text<'_>, b: Text<'_>) -> Ordering {
            a.wide(|a| {
                b.wide(|b| unsafe {
                    ucol_strcoll(self.icu, a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32)
                })
            })
            .cmp(&0)
        }
    }

    /// The ASCII characters which ICU's root order does not ignore, from first to last. Letters of both
    /// cases share a place.
    const ORDER: &[u8] = b"\t\n\x0b\x0c\r _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789abcdefghijklmnopqrstuvwxyz";

    const PLACES: [u8; 128] = {
        let mut places = [0; 128];
        let mut at = 0;
        while at < ORDER.len() {
            places[ORDER[at] as usize] = at as u8 + 1;
            places[ORDER[at].to_ascii_uppercase() as usize] = at as u8 + 1;
            at += 1;
        }
        places
    };

    /// Compares text whose first difference is among ASCII characters in the root order, as most of an
    /// app's names are, or returns `None`. `cased` says whether case breaks a tie.
    pub(super) fn compare_ascii<A: Copy + Into<u16>, B: Copy + Into<u16>>(a: &[A], b: &[B], cased: bool) -> Option<Ordering> {
        // 0 is a character which needs ICU.
        let place = |unit: u16| PLACES.get(usize::from(unit)).copied().unwrap_or(0);
        // What follows a character can change its place, as an accent does, but nothing in ASCII does.
        let settled = |next: Option<u16>| next.is_none_or(|unit| unit < 128);
        let unit_of_a = |at: usize| a.get(at).map(|&unit| unit.into());
        let unit_of_b = |at: usize| b.get(at).map(|&unit| unit.into());
        let mut tie = Ordering::Equal;
        for (at, (&x, &y)) in a.iter().zip(b).enumerate() {
            let (x, y) = (x.into(), y.into());
            let (first, second) = (place(x), place(y));
            if first == 0 || second == 0 {
                return None;
            }
            if first != second {
                return (settled(unit_of_a(at + 1)) && settled(unit_of_b(at + 1))).then(|| first.cmp(&second));
            }
            // Small letters come first, and have the higher codes.
            if cased && tie.is_eq() {
                tie = y.cmp(&x);
            }
        }
        let shared = a.len().min(b.len());
        match unit_of_a(shared).or(unit_of_b(shared)) {
            None => Some(tie),
            Some(unit) => (place(unit) != 0).then(|| a.len().cmp(&b.len())),
        }
    }

    impl Drop for Collator {
        fn drop(&mut self) {
            unsafe { ucol_close(self.icu) }
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "macos")))]
mod icu {
    use super::{Ordering, Text};

    pub(super) fn default_locale() -> Option<String> {
        None
    }

    pub(super) fn canonical(tag: &str) -> Option<String> {
        Some(tag.into())
    }

    /// The one locale there is.
    pub(super) fn describe(tag: &str) -> Option<String> {
        (tag == "en-US").then(|| "false false".into())
    }

    pub(super) enum Collator {}

    impl Collator {
        pub(super) fn open(_tag: &str) -> Option<Self> {
            None
        }

        pub(super) fn compare(&self, _a: Text<'_>, _b: Text<'_>) -> Ordering {
            match *self {}
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
#[path = "../../../test/unit/runtime-collation.rs"]
mod tests;
