use std::{env, fs, path::PathBuf};
use unicode_linebreak::{BreakClass::*, break_property, linebreaks};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(ink_ascii_screen)");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android")
        || env::var_os("CARGO_FEATURE_ASCII_SCREEN").is_none()
        || env::var_os("CARGO_FEATURE_DYNAMIC_SCREEN").is_some()
    {
        return;
    }
    println!("cargo:rustc-cfg=ink_ascii_screen");

    // One representative per line-break class. Starting with a letter gives
    // state zero the same no-break behaviour as the start of a paragraph.
    let mut classes = Vec::new();
    let mut inputs = [0; 256];
    for c in ['A'].into_iter().chain((0..=127u8).map(char::from)).chain(['…']) {
        let class = break_property(c as u32);
        let id = classes.iter().position(|&(kind, _)| kind == class).unwrap_or_else(|| {
            classes.push((class, c));
            classes.len() - 1
        });
        inputs[c.encode_utf8(&mut [0; 4]).as_bytes()[0] as usize] = id;
    }
    // Ink inserts a UTF-8 ellipsis for truncation. Only its first byte
    // carries the class. Continuation bytes leave the state unchanged.
    inputs[128..192].fill(classes.len());

    // On this alphabet UAX #14 only needs the last base class and whether
    // spaces follow it. Let unicode-linebreak decide all break opportunities.
    let stride = classes.len() + 1;
    let mut rows = Vec::new();
    for (base, &(kind, c)) in classes.iter().enumerate() {
        for spaced in [false, true] {
            let mut prefix = c.to_string();
            if spaced { prefix.push(' '); }
            let offset = rows.len();
            for (next, &(class, ch)) in classes.iter().enumerate() {
                let text = format!("{prefix}{ch}");
                let allowed = linebreaks(&text).any(|(i, _)| i == prefix.len());
                let state = match class {
                    Space => 2 * base + 1,
                    CombiningMark if !spaced && !matches!(kind, Mandatory | CarriageReturn | LineFeed) => 2 * base,
                    _ => 2 * next,
                };
                rows.push((state * stride) | (usize::from(allowed) << 15));
            }
            rows.push(offset);
        }
    }
    let table = format!(
        "static INPUTS: [u8; 256] = {inputs:?};\nstatic BREAKS: [u16; {}] = {rows:?};\n",
        rows.len(),
    );
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("breaks.rs"), table).unwrap();
}
