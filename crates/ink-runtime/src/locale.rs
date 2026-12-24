//! What sorting and formatting both need to know of locales. Android and macOS answer from ICU.

/// Answers a question about a language tag: for 0 its canonical form, or the default locale if it is
/// empty, and for 1 the tag itself if there is data for it.
pub(crate) fn ask(question: u32, tag: &str) -> Option<String> {
    match question {
        0 if tag.is_empty() => Some(default()),
        0 => icu::canonical(tag),
        _ => icu::is_available(tag).then(|| tag.into()),
    }
}

/// That of the device, without the user's settings in it. Hosts use one, so that what they do repeats.
pub(crate) fn default() -> String {
    let device = if cfg!(target_os = "android") { icu::default_locale() } else { None };
    device
        .and_then(|tag| tag.split("-u-").next().map(str::to_owned))
        .filter(|tag| tag != "und")
        .unwrap_or_else(|| "en-US".into())
}

#[cfg(any(target_os = "android", target_os = "macos"))]
pub(crate) mod icu {
    use std::ffi::{CStr, CString, c_char};

    // In libicu.so since API 31; apps need API 34.
    #[cfg_attr(target_os = "android", link(name = "icu"))]
    #[cfg_attr(target_os = "macos", link(name = "icucore"))]
    unsafe extern "C" {
        fn uloc_addLikelySubtags(locale: *const c_char, to: *mut c_char, room: i32, error: &mut i32) -> i32;
        #[cfg_attr(target_os = "macos", link_name = "ualoc_canonicalForm")]
        fn uloc_canonicalize(locale: *const c_char, to: *mut c_char, room: i32, error: &mut i32) -> i32;
        fn uloc_countAvailable() -> i32;
        fn uloc_forLanguageTag(
            tag: *const c_char, to: *mut c_char, room: i32, parsed: *mut i32, error: &mut i32,
        ) -> i32;
        fn uloc_getAvailable(index: i32) -> *const c_char;
        fn uloc_getDefault() -> *const c_char;
        fn uloc_toLanguageTag(locale: *const c_char, to: *mut c_char, room: i32, strict: i8, error: &mut i32) -> i32;
    }

    /// The text that a function of ICU writes, unless it fails.
    pub(crate) fn written(write: impl FnOnce(*mut c_char, i32, &mut i32) -> i32) -> Option<CString> {
        let mut text = [0_u8; 256];
        let mut error = 0;
        // One byte stays 0, to end the text.
        write(text.as_mut_ptr().cast(), 255, &mut error);
        (error <= 0).then(|| CStr::from_bytes_until_nul(&text).unwrap_or_default().to_owned())
    }

    /// ICU's own name for the locale of a tag.
    pub(crate) fn locale(tag: &str) -> Option<CString> {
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

    /// Only macOS replaces a code that has been retired, such as `cmn` by `zh`: Android's function for that is not public.
    pub(super) fn canonical(tag: &str) -> Option<String> {
        let locale = locale(tag)?;
        language_tag(&written(|to, room, error| unsafe { uloc_canonicalize(locale.as_ptr(), to, room, error) })?)
    }

    pub(super) fn is_available(tag: &str) -> bool {
        let Some(locale) = locale(tag) else { return false };
        // ICU lists `zh_Hant_TW` and not `zh_TW`, which means the same.
        let full = written(|to, room, error| unsafe { uloc_addLikelySubtags(locale.as_ptr(), to, room, error) });
        (0..unsafe { uloc_countAvailable() })
            .map(|index| unsafe { CStr::from_ptr(uloc_getAvailable(index)) })
            .any(|known| known == &*locale || Some(known) == full.as_deref())
    }
}

#[cfg(not(any(target_os = "android", target_os = "macos")))]
mod icu {
    pub(super) fn default_locale() -> Option<String> {
        None
    }

    pub(super) fn canonical(tag: &str) -> Option<String> {
        let mut words = tag.split('-').enumerate();
        let mut is_extension = false;
        let words = words.by_ref().map(|(index, word)| {
            is_extension |= word.len() == 1;
            let lower = word.to_ascii_lowercase();
            match word.len() {
                _ if index == 0 || is_extension => lower,
                2 => lower.to_ascii_uppercase(),
                4 if !lower.starts_with(|first: char| first.is_ascii_digit()) => lower[..1].to_ascii_uppercase() + &lower[1..],
                _ => lower,
            }
        });
        Some(words.collect::<Vec<_>>().join("-"))
    }

    pub(super) fn is_available(tag: &str) -> bool {
        matches!(tag, "en" | "en-US")
    }
}
