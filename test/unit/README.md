# Rust test review

The crate modules load the tests with `#[cfg(test)]` and `#[path]`, preserving private access without adding public test APIs.

| Cases | Contract and realistic failure |
| --- | --- |
| Seek icons (1) | Both 15-second filled icons rasterise with opaque pixels, retain the 10-second upper ring and arrow, and have distinct numerals and asset IDs. Catches missing codepoints, the wrong font and accidental reuse of the 10-second icon. |
| Binary transport (2) | Typed-array subranges retain their bytes after mutation, payloads are consumed once, replies survive transfer, and rejected requests cannot replace accepted bytes. Catches borrowing the original buffer, accepting duplicates and retaining rejected payloads. |
| Collation (4) | Ink's own comparison of ASCII gives the answers of the system's ICU for every pair of characters, for random text and for each option that uses it, and other orders do not use it. Latin-1 and UTF-16 text compare alike at any length. Catches a wrong place in the table, and an accent after a character that Ink takes for a different one. macOS only. |
| Native lists (4) | Sparse edits change the correct content/heights, scrolling bounds retained rows without JS window callbacks, keyed mutations preserve anchors/actions, and boundary requests deduplicate and release empty rows. Catches full-list mounting, stale content/heights, index-based routing and leaked row ownership. |
| Playing controls (2) | A native clock drives displayed time, speed, pause and seek without React commits; playback durations retain their units and reject invalid values. Catches a stale clock, ignored speed and treating long recordings as bounded layout dimensions. |

Binary checks now assert exact request envelopes and use an absolute wait deadline. Sparse list checks now verify rendered replacement text and every untouched row version; follow-end checks assert the event name. Expected byte sequences, labels, durations and event envelopes are literal examples, not copies of implementation algorithms.

Key-storage identity and bounded ownership checks intentionally protect allocation/windowing behaviour. The playing-clock case advances its retained start timestamp; it exercises the real engine but is not a playback-device or pixel test.

`core-unicode.rs` (3 cases) holds the one Unicode table and the grapheme and line break rules to `unicode-segmentation`, `unicode-linebreak`, `unicode-bidi` and `unicode-properties`: every code point, and 60,000 random texts. Catches a stale table after a crate update and a rule that splits, wraps or reorders text differently.
