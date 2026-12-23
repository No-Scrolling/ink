//! The crates whose tables `unicode.bin` replaced are the expected results.
#[cfg(not(target_os = "android"))]
use unicode_bidi::BidiInfo;
use unicode_properties::emoji::{EmojiStatus, UnicodeEmoji};
use unicode_segmentation::UnicodeSegmentation;

use super::{emoji, grapheme_length, line_break, line_breaks};
#[cfg(not(target_os = "android"))]
use super::{Bidi, LATIN_1, PAIRS, Table, bidi_class, properties};

fn clusters(mut text: &str) -> Vec<&str> {
    let mut clusters = Vec::new();
    while !text.is_empty() {
        let (cluster, rest) = text.split_at(grapheme_length(text));
        clusters.push(cluster);
        text = rest;
    }
    clusters
}

fn expected_clusters(text: &str) -> Vec<&str> {
    text.graphemes(true).collect()
}

#[test]
fn every_code_point_has_the_classes_of_the_crates() {
    for character in '\0'..=char::MAX {
        #[cfg(not(target_os = "android"))]
        assert_eq!(bidi_class(character), unicode_bidi::bidi_class(character), "{character:?}");
        let expected = unicode_linebreak::break_property(character.into()) as u8;
        assert_eq!(line_break(character), expected, "{character:?}");
        // ICU gives some unassigned code points of right-to-left blocks their block's direction.
        #[cfg(target_os = "android")]
        if unassigned(character) {
            continue;
        }
        #[cfg(target_os = "android")]
        {
            use unicode_bidi::BidiClass::{AL, R};
            assert_eq!(super::is_rtl(character), matches!(unicode_bidi::bidi_class(character), R | AL), "{character:?}");
        }
        let presentation = matches!(
            character.emoji_status(),
            EmojiStatus::EmojiPresentation
                | EmojiStatus::EmojiPresentationAndModifierBase
                | EmojiStatus::EmojiPresentationAndEmojiComponent
                | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
        );
        assert_eq!(emoji(character), (character.is_emoji_char(), presentation), "{character:?}");
    }
}

#[cfg(target_os = "android")]
fn unassigned(character: char) -> bool {
    #[link(name = "icu")]
    unsafe extern "C" {
        safe fn u_charType(code: i32) -> i8;
    }
    u_charType(character as i32) == 0
}

#[cfg(not(target_os = "android"))]
#[test]
fn androids_table_agrees_with_the_whole_one() {
    let data: &[u8] = include_bytes!("../../crates/ink-core/src/unicode-android.bin");
    let android = Table::<2>::expand(&data[PAIRS + 256..]);
    assert_eq!(LATIN_1, 0);
    assert_eq!(&data[..PAIRS], &super::DATA[..PAIRS]);
    for character in '\0'..=char::MAX {
        assert_eq!(android.properties(character)[..], properties(character)[..2], "{character:?}");
    }
    for code in 0..=255u8 {
        assert_eq!(data[PAIRS + usize::from(code)], line_break(code.into()), "{code}");
    }
}

/// `unicode-segmentation` does not give out its classes, so each code point is put beside
/// characters whose boundaries with it tell the classes apart.
#[test]
fn every_code_point_clusters_as_before() {
    let around = [
        ("a", "a"), ("\r", "\n"), ("\u{600}", "\u{300}"), ("\u{1100}", "\u{1100}"),
        ("\u{ac00}", "\u{1161}"), ("\u{ac01}", "\u{11a8}"), ("\u{11a8}", "\u{ac00}"),
        ("\u{1161}", "\u{ac01}"), ("\u{1f600}\u{200d}", "\u{200d}\u{1f600}"),
        ("\u{1f1e6}", "\u{1f1e6}"), ("\u{915}\u{94d}", "\u{915}"), ("\u{915}", "\u{915}"),
        ("\u{1f600}", "\u{94d}\u{915}"),
    ];
    // Unoptimised, a million code points take a minute, so they are shared between threads.
    std::thread::scope(|threads| {
        for share in 0..8 {
            threads.spawn(move || {
                let mut text = String::new();
                for character in (share..=char::MAX as u32).step_by(8).filter_map(char::from_u32) {
                    text.clear();
                    for (before, after) in around {
                        for piece in [before, after] {
                            text.push_str(piece);
                            text.push(character);
                            text.push_str(piece);
                            text.push('\n');
                        }
                        text.push_str(before);
                        text.push(character);
                        text.push_str(after);
                        text.push('\n');
                    }
                    assert_eq!(clusters(&text), expected_clusters(&text), "{character:?}");
                }
            });
        }
    });
}

/// Characters that the rules treat differently, of the scripts and sequences they are about.
const PIECES: &str = "a Z é 0 7 . , : ; ! ? ( ) [ ] { } \" ' « » “ ” - – — / \\ % $ € # * + = _ … · \
\u{a0} \u{ad} \u{200b} \u{200c} \u{200d} \u{2060} \u{feff} \u{2028} \u{2029} \u{85} \u{b} \u{c} \
\t \n \r \u{0} \u{1c} \u{7f} \u{200e} \u{200f} \u{61c} \u{202a} \u{202b} \u{202c} \u{202d} \u{202e} \
\u{2066} \u{2067} \u{2068} \u{2069} \u{300} \u{301} \u{34f} \u{903} \u{93e} \u{94d} \u{9bc} \u{9be} \
\u{915} \u{937} \u{9a4} \u{a95} \u{acd} \u{d15} \u{d4d} \u{1039} \u{1000} \u{17d2} \u{e01} \u{e31} \
\u{e33} \u{600} \u{6dd} \u{d4e} \u{5d0} \u{5e9} \u{5b8} \u{5be} \u{627} \u{628} \u{644} \u{64e} \
\u{651} \u{660} \u{6f1} \u{66b} \u{60c} \u{710} \u{7c1} \u{fb1d} \u{fdf2} \u{fefb} \u{1100} \u{115f} \
\u{1160} \u{11a8} \u{ac00} \u{ac01} \u{d7b0} \u{3041} \u{30fc} \u{3001} \u{3002} \u{300c} \u{300d} \
\u{ff01} \u{ff08} \u{ff09} \u{4e00} \u{2e80} \u{20000} \u{a9} \u{203c} \u{231a} \u{2600} \u{2764} \
\u{261d} \u{1f3fb} \u{1f3fd} \u{1f468} \u{1f469} \u{1f600} \u{1f525} \u{1f3f3} \u{1f308} \u{fe0e} \
\u{fe0f} \u{20e3} \u{1f1e6} \u{1f1ec} \u{1f1e7} \u{e0061} \u{e007f} \u{2329} \u{232a} \u{2e3a} \
\u{2014} \u{2024} \u{fffc} \u{e000} \u{378} \u{10ffff}";

#[test]
fn mixed_texts_break_cluster_and_reorder_as_before() {
    let pieces: Vec<char> = PIECES.split(' ').flat_map(str::chars).chain([' ']).collect();
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut random = move |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % limit as u64) as usize
    };
    for _ in 0..60_000 {
        let text: String = (0..1 + random(24)).map(|_| match random(20) {
            0 => char::from_u32(random(0x11_0000) as u32).unwrap_or(' '),
            1..=3 => ' ',
            _ => pieces[random(pieces.len())],
        }).collect();

        let expected = expected_clusters(&text);
        assert_eq!(clusters(&text), expected, "{text:?}");
        // Cutting the last cluster off walks backwards in the crate.
        assert_eq!(clusters(&text).last(), text.graphemes(true).next_back().as_ref(), "{text:?}");

        let breaks: Vec<usize> = unicode_linebreak::linebreaks(&text).map(|(index, _)| index).collect();
        assert_eq!(line_breaks(&text).collect::<Vec<_>>(), breaks, "{text:?}");

        #[cfg(not(target_os = "android"))]
        {
            let ours = BidiInfo::new_with_data_source(&Bidi, &text, None);
            let theirs = BidiInfo::new(&text, None);
            assert_eq!(ours.levels, theirs.levels, "{text:?}");
            assert_eq!(ours.paragraphs.len(), theirs.paragraphs.len(), "{text:?}");
            for (paragraph, other) in ours.paragraphs.iter().zip(&theirs.paragraphs) {
                assert_eq!(
                    ours.reorder_line(paragraph, paragraph.range.clone()),
                    theirs.reorder_line(other, other.range.clone()),
                    "{text:?}"
                );
            }
        }
    }
}
