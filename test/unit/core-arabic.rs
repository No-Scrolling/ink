use super::reshape;

/// `arabic_reshaper`, which Ink drew Arabic with before, is the expected result.
fn expected(text: &str) -> String {
    let mut reshaper = arabic_reshaper::ArabicReshaper::new();
    reshaper.configuration.insert("delete_harakat", false);
    reshaper.reshape(text)
}

#[test]
fn every_pair_of_arabic_characters_joins_as_before() {
    let characters: Vec<char> = ('\u{0600}'..='\u{06ff}')
        .chain(['\u{200d}', ' ', 'a', '\u{05d0}'])
        .collect();
    for &first in &characters {
        for &second in &characters {
            // A letter on both sides shows how the pair joins to its neighbours.
            let text: String = ['\u{0628}', first, second, '\u{0628}'].into_iter().collect();
            if !text.contains('\u{200d}') {
                assert_eq!(reshape(&text), expected(&text), "{text:?}");
            }
        }
    }
}

#[test]
fn words_ligatures_marks_and_joiners_are_shaped_as_before() {
    let pieces = [
        "\u{0627}", "\u{0644}", "\u{0647}", "\u{0623}", "\u{0625}", "\u{0622}", "\u{0628}", "\u{062f}",
        "\u{0640}", "\u{064e}", "\u{0651}", "\u{0670}", "\u{061a}", "\u{200d}", " ", "-", "1",
    ];
    let mut state = 0x2545_f491_u64;
    let mut compared = 0;
    for _ in 0..20_000 {
        let mut text = String::new();
        for _ in 0..1 + state % 12 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            text.push_str(pieces[(state % pieces.len() as u64) as usize]);
        }
        // The crate panics on some joiners, where there is nothing to compare with.
        let Ok(expected) = std::panic::catch_unwind(|| expected(&text)) else { continue };
        assert_eq!(reshape(&text), expected, "{text:?}");
        compared += 1;
    }
    assert!(compared > 15_000, "only {compared} texts compared");
}
