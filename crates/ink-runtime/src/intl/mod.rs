//! Locale data and formatting for `native/modules`, which check and resolve what an app asks for.
//! `program/README.md` describes the operations. Android has them in Java and macOS in its ICU.
//! Elsewhere an app gets American English as the runtime writes it without any data.
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(test, not(any(target_os = "android", target_os = "macos"))))]
mod plain;

#[cfg(target_os = "macos")]
pub(crate) use macos::intl;
#[cfg(not(any(target_os = "android", target_os = "macos")))]
pub(crate) use plain::intl;

#[cfg(target_os = "android")]
pub type Intl = fn(u32, &str, &str) -> Option<String>;

#[cfg(target_os = "android")]
static PLATFORM: std::sync::OnceLock<Intl> = std::sync::OnceLock::new();

/// Takes the platform's operations. Only the Android library can reach Java.
#[cfg(target_os = "android")]
pub fn set_intl(intl: Intl) {
    let _ = PLATFORM.set(intl);
}

#[cfg(target_os = "android")]
pub(crate) fn intl(operation: u32, request: &str, value: &str) -> Option<String> {
    PLATFORM.get()?(operation, request, value)
}

/// What hosts use in place of a device's locale and time zone. The locale is always the same, so
/// that tests and design exports repeat.
#[cfg(not(target_os = "android"))]
fn defaults() -> String {
    format!("en-US\n{}", time_zone())
}

/// The zone that the C library gives local time in.
#[cfg(not(target_os = "android"))]
fn time_zone() -> String {
    if let Ok(zone) = std::env::var("TZ") {
        let zone = zone.trim_start_matches(':');
        return zone.split_once("zoneinfo/").map_or(zone, |(_, name)| name).to_owned();
    }
    std::fs::read_link("/etc/localtime")
        .ok()
        .and_then(|path| Some(path.to_str()?.split_once("zoneinfo/")?.1.to_owned()))
        .unwrap_or_default()
}

/// Text after the runs its parts make: a letter for the kind of each and its length in UTF-16.
/// Parts can be inside others, such as the separators of a whole number.
#[cfg(target_os = "macos")]
fn with_parts(text: &[u16], mut parts: Vec<(usize, usize, char)>, sources: &[(usize, usize, char)]) -> String {
    use std::fmt::Write;
    let mut letters = vec![('=', 'l'); text.len()];
    for &(start, end, source) in sources {
        letters[start..end].iter_mut().for_each(|each| each.0 = source);
    }
    parts.sort_by_key(|&(start, end, _)| std::cmp::Reverse(end - start));
    for (start, end, letter) in parts {
        letters[start..end].iter_mut().for_each(|each| each.1 = letter);
    }
    let mut out = String::new();
    for run in letters.chunk_by(|a, b| a == b) {
        let (source, letter) = run[0];
        if !sources.is_empty() {
            out.push(source);
        }
        let _ = write!(out, "{letter}{}", run.len());
    }
    out.push('\n');
    out.push_str(&String::from_utf16_lossy(text));
    out
}
