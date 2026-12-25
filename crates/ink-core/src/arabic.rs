//! Joins Arabic letters into their presentation forms, as `arabic_reshaper` 0.4.2 does when it
//! keeps harakat. A release would carry about 9 KB for that crate, which reads its options from
//! a text file and holds some 300 ligatures to use five.
const ISOLATED: usize = 0;
const INITIAL: usize = 1;
const MEDIAL: usize = 2;
const FINAL: usize = 3;
/// A character that does not join, or a ligature.
const UNSHAPED: usize = 4;
const ZWJ: char = '\u{200D}';

/// The harakat, which sit on a letter without breaking its joins. The bounds are the crate's.
const HARAKAT: [std::ops::Range<char>; 8] = [
    '\u{0610}'..'\u{061a}',
    '\u{064b}'..'\u{065f}',
    '\u{06d6}'..'\u{06dc}',
    '\u{06df}'..'\u{06e8}',
    '\u{06ea}'..'\u{06ed}',
    '\u{08d4}'..'\u{08e1}',
    '\u{08d4}'..'\u{08ed}',
    '\u{08e3}'..'\u{08ff}',
];

/// The words and pairs drawn as one glyph, with their isolated and final forms.
const LIGATURES: [(&str, [u16; 2]); 5] = [
    // Allah, which has no final form.
    ("\u{0627}\u{0644}\u{0644}\u{0647}", [0xFDF2, 0]),
    // Lam with alef, then with hamza above, hamza below and madda.
    ("\u{0644}\u{0627}", [0xFEFB, 0xFEFC]),
    ("\u{0644}\u{0623}", [0xFEF7, 0xFEF8]),
    ("\u{0644}\u{0625}", [0xFEF9, 0xFEFA]),
    ("\u{0644}\u{0622}", [0xFEF5, 0xFEF6]),
];

/// Each letter that joins, then its isolated, initial, medial and final forms; zero for none.
const LETTERS: [[u16; 5]; 78] = [
    [0x0621, 0xFE80, 0, 0, 0],
    [0x0622, 0xFE81, 0, 0, 0xFE82],
    [0x0623, 0xFE83, 0, 0, 0xFE84],
    [0x0624, 0xFE85, 0, 0, 0xFE86],
    [0x0625, 0xFE87, 0, 0, 0xFE88],
    [0x0626, 0xFE89, 0xFE8B, 0xFE8C, 0xFE8A],
    [0x0627, 0xFE8D, 0, 0, 0xFE8E],
    [0x0628, 0xFE8F, 0xFE91, 0xFE92, 0xFE90],
    [0x0629, 0xFE93, 0, 0, 0xFE94],
    [0x062A, 0xFE95, 0xFE97, 0xFE98, 0xFE96],
    [0x062B, 0xFE99, 0xFE9B, 0xFE9C, 0xFE9A],
    [0x062C, 0xFE9D, 0xFE9F, 0xFEA0, 0xFE9E],
    [0x062D, 0xFEA1, 0xFEA3, 0xFEA4, 0xFEA2],
    [0x062E, 0xFEA5, 0xFEA7, 0xFEA8, 0xFEA6],
    [0x062F, 0xFEA9, 0, 0, 0xFEAA],
    [0x0630, 0xFEAB, 0, 0, 0xFEAC],
    [0x0631, 0xFEAD, 0, 0, 0xFEAE],
    [0x0632, 0xFEAF, 0, 0, 0xFEB0],
    [0x0633, 0xFEB1, 0xFEB3, 0xFEB4, 0xFEB2],
    [0x0634, 0xFEB5, 0xFEB7, 0xFEB8, 0xFEB6],
    [0x0635, 0xFEB9, 0xFEBB, 0xFEBC, 0xFEBA],
    [0x0636, 0xFEBD, 0xFEBF, 0xFEC0, 0xFEBE],
    [0x0637, 0xFEC1, 0xFEC3, 0xFEC4, 0xFEC2],
    [0x0638, 0xFEC5, 0xFEC7, 0xFEC8, 0xFEC6],
    [0x0639, 0xFEC9, 0xFECB, 0xFECC, 0xFECA],
    [0x063A, 0xFECD, 0xFECF, 0xFED0, 0xFECE],
    [0x0640, 0x0640, 0x0640, 0x0640, 0x0640],
    [0x0641, 0xFED1, 0xFED3, 0xFED4, 0xFED2],
    [0x0642, 0xFED5, 0xFED7, 0xFED8, 0xFED6],
    [0x0643, 0xFED9, 0xFEDB, 0xFEDC, 0xFEDA],
    [0x0644, 0xFEDD, 0xFEDF, 0xFEE0, 0xFEDE],
    [0x0645, 0xFEE1, 0xFEE3, 0xFEE4, 0xFEE2],
    [0x0646, 0xFEE5, 0xFEE7, 0xFEE8, 0xFEE6],
    [0x0647, 0xFEE9, 0xFEEB, 0xFEEC, 0xFEEA],
    [0x0648, 0xFEED, 0, 0, 0xFEEE],
    [0x0649, 0xFEEF, 0xFBE8, 0xFBE9, 0xFEF0],
    [0x064A, 0xFEF1, 0xFEF3, 0xFEF4, 0xFEF2],
    [0x0671, 0xFB50, 0, 0, 0xFB51],
    [0x0677, 0xFBDD, 0, 0, 0],
    [0x0679, 0xFB66, 0xFB68, 0xFB69, 0xFB67],
    [0x067A, 0xFB5E, 0xFB60, 0xFB61, 0xFB5F],
    [0x067B, 0xFB52, 0xFB54, 0xFB55, 0xFB53],
    [0x067E, 0xFB56, 0xFB58, 0xFB59, 0xFB57],
    [0x067F, 0xFB62, 0xFB64, 0xFB65, 0xFB63],
    [0x0680, 0xFB5A, 0xFB5C, 0xFB5D, 0xFB5B],
    [0x0683, 0xFB76, 0xFB78, 0xFB79, 0xFB77],
    [0x0684, 0xFB72, 0xFB74, 0xFB75, 0xFB73],
    [0x0686, 0xFB7A, 0xFB7C, 0xFB7D, 0xFB7B],
    [0x0687, 0xFB7E, 0xFB80, 0xFB81, 0xFB7F],
    [0x0688, 0xFB88, 0, 0, 0xFB89],
    [0x068C, 0xFB84, 0, 0, 0xFB85],
    [0x068D, 0xFB82, 0, 0, 0xFB83],
    [0x068E, 0xFB86, 0, 0, 0xFB87],
    [0x0691, 0xFB8C, 0, 0, 0xFB8D],
    [0x0698, 0xFB8A, 0, 0, 0xFB8B],
    [0x06A4, 0xFB6A, 0xFB6C, 0xFB6D, 0xFB6B],
    [0x06A6, 0xFB6E, 0xFB70, 0xFB71, 0xFB6F],
    [0x06A9, 0xFB8E, 0xFB90, 0xFB91, 0xFB8F],
    [0x06AD, 0xFBD3, 0xFBD5, 0xFBD6, 0xFBD4],
    [0x06AF, 0xFB92, 0xFB94, 0xFB95, 0xFB93],
    [0x06B1, 0xFB9A, 0xFB9C, 0xFB9D, 0xFB9B],
    [0x06B3, 0xFB96, 0xFB98, 0xFB99, 0xFB97],
    [0x06BA, 0xFB9E, 0, 0, 0xFB9F],
    [0x06BB, 0xFBA0, 0xFBA2, 0xFBA3, 0xFBA1],
    [0x06BE, 0xFBAA, 0xFBAC, 0xFBAD, 0xFBAB],
    [0x06C0, 0xFBA4, 0, 0, 0xFBA5],
    [0x06C1, 0xFBA6, 0xFBA8, 0xFBA9, 0xFBA7],
    [0x06C5, 0xFBE0, 0, 0, 0xFBE1],
    [0x06C6, 0xFBD9, 0, 0, 0xFBDA],
    [0x06C7, 0xFBD7, 0, 0, 0xFBD8],
    [0x06C8, 0xFBDB, 0, 0, 0xFBDC],
    [0x06C9, 0xFBE2, 0, 0, 0xFBE3],
    [0x06CB, 0xFBDE, 0, 0, 0xFBDF],
    [0x06CC, 0xFBFC, 0xFBFE, 0xFBFF, 0xFBFD],
    [0x06D0, 0xFBE4, 0xFBE6, 0xFBE7, 0xFBE5],
    [0x06D2, 0xFBAE, 0, 0, 0xFBAF],
    [0x06D3, 0xFBB0, 0, 0, 0xFBB1],
    [0x200D, 0x200D, 0x200D, 0x200D, 0x200D],
];

fn forms(letter: char) -> Option<&'static [u16; 5]> {
    LETTERS.iter().find(|row| u32::from(row[0]) == u32::from(letter))
}

fn has(letter: char, form: usize) -> bool {
    forms(letter).is_some_and(|row| row[form + 1] != 0)
}

pub(crate) fn reshape(text: &str) -> String {
    let harakat = |letter: &char| HARAKAT.iter().any(|range| range.contains(letter));
    // The letters with their forms, and each haraka with the position of its letter.
    let mut letters: Vec<(Option<char>, usize)> = Vec::new();
    let mut marks: Vec<(isize, char)> = Vec::new();
    for letter in text.chars() {
        if harakat(&letter) {
            marks.push((letters.len() as isize - 1, letter));
        } else if forms(letter).is_none() {
            letters.push((Some(letter), UNSHAPED));
        } else {
            let mut form = ISOLATED;
            if let Some((Some(previous), previous_form)) = letters.last_mut()
                && *previous_form != UNSHAPED
                && (has(letter, MEDIAL) || has(letter, FINAL))
                && (has(*previous, INITIAL) || has(*previous, MEDIAL))
                && (*previous_form != FINAL || has(*previous, MEDIAL))
            {
                *previous_form = if *previous_form == ISOLATED { INITIAL } else { MEDIAL };
                form = FINAL;
            }
            letters.push((Some(letter), form));
        }
        if let Some(before) = letters.len().checked_sub(2)
            && letters[before].0 == Some(ZWJ)
        {
            letters.remove(before);
        }
    }
    if letters.last().is_some_and(|last| last.0 == Some(ZWJ)) {
        letters.pop();
    }

    // Only the first place each ligature occurs is joined.
    let joined: String = text.chars().filter(|letter| !harakat(letter)).collect();
    for (pattern, [isolated, end]) in LIGATURES {
        let Some(at) = joined.find(pattern) else { continue };
        let first = joined[..at].chars().count();
        let last = first + pattern.chars().count() - 1;
        // Removing a joiner can leave the text longer than the letters.
        if last >= letters.len() {
            continue;
        }
        let starts = matches!(letters[first].1, ISOLATED | INITIAL);
        let ends = matches!(letters[last].1, ISOLATED | FINAL);
        let ligature = match (starts, ends) {
            (true, true) => isolated,
            (false, true) => end,
            _ => continue,
        };
        let Some(ligature) = char::from_u32(ligature.into()).filter(|ligature| *ligature != '\0') else { continue };
        letters[first] = (Some(ligature), UNSHAPED);
        letters[first + 1..=last].fill((None, UNSHAPED));
    }

    let mut shaped = String::with_capacity(text.len());
    let marks_at = |position: isize, shaped: &mut String| {
        shaped.extend(marks.iter().filter(|mark| mark.0 == position).map(|mark| mark.1));
    };
    marks_at(-1, &mut shaped);
    for (position, (letter, form)) in letters.into_iter().enumerate() {
        if let Some(letter) = letter {
            let presentation = forms(letter)
                .filter(|_| form != UNSHAPED)
                .and_then(|row| char::from_u32(row[form + 1].into()))
                .filter(|presentation| *presentation != '\0');
            shaped.push(presentation.unwrap_or(letter));
        }
        marks_at(position as isize, &mut shaped);
    }
    shaped
}

#[cfg(test)]
#[path = "../../../test/unit/core-arabic.rs"]
mod tests;
