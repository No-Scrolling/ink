use std::borrow::Cow;

use idna::uts46::{AsciiDenyList, DnsLength, Hyphens, Uts46};

pub(crate) fn to_ascii(domain: &str) -> Option<Cow<'_, str>> {
    // Match whatwg-url's non-strict, nontransitional tr46 options. Uts46 always
    // checks bidi and joiners; whatwg-url checks forbidden domain code points.
    Uts46::new()
        .to_ascii(domain.as_bytes(), AsciiDenyList::EMPTY, Hyphens::Allow, DnsLength::Ignore)
        .ok()
}
