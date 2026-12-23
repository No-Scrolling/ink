//! UTS #46 as the URL Standard asks for it: non-strict and nontransitional. `url.rs` checks
//! forbidden domain code points itself. Android has the algorithm and its tables in ICU; other
//! hosts carry `idna`.
use std::borrow::Cow;

pub(crate) fn to_ascii(domain: &str) -> Option<Cow<'_, str>> {
    // Without an encoded label, mapping ASCII only lowers its case and no check can fail.
    let encoded = |label: &str| label.as_bytes().get(..4).is_some_and(|start| start.eq_ignore_ascii_case(b"xn--"));
    if domain.is_ascii() && !domain.split('.').any(encoded) {
        return Some(if domain.bytes().any(|byte| byte.is_ascii_uppercase()) {
            domain.to_ascii_lowercase().into()
        } else {
            domain.into()
        });
    }
    unicode(domain)
}

#[cfg(not(target_os = "android"))]
fn unicode(domain: &str) -> Option<Cow<'_, str>> {
    use idna::uts46::{AsciiDenyList, DnsLength, Hyphens, Uts46};

    // Uts46 always checks bidi and joiners.
    Uts46::new()
        .to_ascii(domain.as_bytes(), AsciiDenyList::EMPTY, Hyphens::Allow, DnsLength::Ignore)
        .ok()
}

#[cfg(target_os = "android")]
static UNICODE: std::sync::OnceLock<fn(&str) -> Option<String>> = std::sync::OnceLock::new();

/// Takes the platform's mapping for domains which need it. Only the Android library can reach Java.
#[cfg(target_os = "android")]
pub fn set_idna(to_ascii: fn(&str) -> Option<String>) {
    let _ = UNICODE.set(to_ascii);
}

#[cfg(target_os = "android")]
fn unicode(domain: &str) -> Option<Cow<'_, str>> {
    UNICODE.get()?(domain).map(Cow::Owned)
}
