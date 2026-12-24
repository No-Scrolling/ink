use super::{Text, compare, icu::{Collator, compare_ascii}};
use std::cmp::Ordering;

/// The options of `Intl.Collator` for which the ASCII comparison answers.
const STRENGTHS: [&str; 4] = ["ks-level1", "ks-level2", "ks-level1-kc", "ks-level3"];

fn agrees(collator: &Collator, a: &str, b: &str) {
    let [x, y] = [a, b].map(|text| text.encode_utf16().collect::<Vec<_>>());
    let (x, y) = (Text::Wide(&x), Text::Wide(&y));
    assert_eq!(collator.compare(x, y), collator.compare_all(x, y), "{a:?} and {b:?}");
}

#[test]
fn ascii_comparisons_give_the_order_of_icu() {
    for locale in ["en-US", "en-GB", "de", "fr"] {
        for strength in STRENGTHS {
            let collator = Collator::open(&format!("{locale}-u-kk-{strength}")).unwrap();
            assert!(collator.ascii.is_some(), "{locale} {strength}");
            for x in 0..128_u8 {
                for y in 0..128_u8 {
                    let [x, y] = [x, y].map(char::from);
                    agrees(&collator, &format!("{x}"), &format!("{y}"));
                    agrees(&collator, &format!("a{x}"), &format!("A{y}"));
                    agrees(&collator, &format!("a{x}z"), &format!("a{y}b"));
                    agrees(&collator, &format!("a{x}"), &format!("a{x}{y}"));
                    agrees(&collator, &format!("{x}\u{301}"), &format!("{y}"));
                    agrees(&collator, &format!("{x}\u{e9}"), &format!("{y}\u{4e00}"));
                }
            }
            // Text of a few characters, so that much of it is nearly the same.
            let mut state = 1_u32;
            let mut next = |count: usize| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (state >> 16) as usize % count
            };
            let characters = ['a', 'A', 'b', 'B', ' ', '-', '1', '\0', '\t', '\u{301}', '\u{e9}', '\u{df}'];
            for _ in 0..50_000 {
                let mut text = || (0..next(6)).map(|_| characters[next(characters.len())]).collect::<String>();
                agrees(&collator, &text(), &text());
            }
        }
    }
}

#[test]
fn names_in_ascii_do_not_need_icu() {
    assert_eq!(compare_ascii(b"adam", b"Zoe", true), Some(Ordering::Less));
    assert_eq!(compare_ascii(b"Zoe", b"zoe", true), Some(Ordering::Greater));
    assert_eq!(compare_ascii(b"Zoe", b"zoe", false), Some(Ordering::Equal));
    assert_eq!(compare_ascii(b"Zoe", b"Zo\xeb", true), None);
}

#[test]
fn other_orders_are_left_to_icu() {
    for tag in ["sv", "da", "en-US-u-kn", "en-US-u-ka-shifted", "en-US-u-kf-upper", "de-u-co-phonebk", "en-US-u-co-search"] {
        assert!(Collator::open(tag).unwrap().ascii.is_none(), "{tag}");
    }
}

#[test]
fn latin1_and_utf16_text_compare_alike() {
    let long = "a".repeat(300);
    for (a, b, order) in [
        (format!("{long}\u{e9}"), format!("{long}z"), Ordering::Less),
        (format!("{long}\u{e9}"), format!("{long}e"), Ordering::Greater),
        ("\u{c9}dith".into(), "Zoe".into(), Ordering::Less),
        (String::new(), "\u{e9}".into(), Ordering::Less),
        ("\u{e9}".into(), "\u{e9}".into(), Ordering::Equal),
    ] {
        let wide = [&a, &b].map(|text| text.encode_utf16().collect::<Vec<_>>());
        let narrow = wide.each_ref().map(|units| units.iter().map(|&unit| unit as u8).collect::<Vec<_>>());
        for x in [Text::Wide(&wide[0]), Text::Latin1(&narrow[0])] {
            for y in [Text::Wide(&wide[1]), Text::Latin1(&narrow[1])] {
                assert_eq!(compare(0, x, y), order);
                assert_eq!(compare(0, y, x), order.reverse());
            }
        }
    }
}
