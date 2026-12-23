//! Ink's reader must answer as ab_glyph, which it replaced, does: the same faces, metrics,
//! glyphs, advances, kerning, curves and pixels. Set `INK_FONT_DIRS` to a colon-separated list
//! of directories to compare their fonts as well as the repository's.
//!
//! Ink draws the outlines a font stores, but ab_glyph applies a variable font's default instance
//! to them, so those are not compared.

use std::path::PathBuf;

use ab_glyph::{Font as _, FontRef, OutlineCurve, VariableFont as _};
use ink_font::{Curve, Font, GlyphId};

fn repository() -> Vec<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    vec![root.join("assets/fonts"), root.join("crates/ink-core/tests/fixtures/fonts")]
}

fn fonts(mut directories: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut fonts = Vec::new();
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(&directory).unwrap_or_else(|error| panic!("{directory:?}: {error}")) {
            let path = entry.unwrap().path();
            let extension = path.extension().and_then(|name| name.to_str()).map(str::to_ascii_lowercase);
            if path.is_dir() {
                directories.push(path);
            } else if matches!(extension.as_deref(), Some("ttf" | "otf" | "ttc" | "otc" | "dfont")) {
                fonts.push(path);
            }
        }
    }
    fonts.sort();
    fonts
}

fn curve(curve: &OutlineCurve) -> Curve {
    match *curve {
        OutlineCurve::Line(a, b) => Curve::Line(a, b),
        OutlineCurve::Quad(a, b, c) => Curve::Quad(a, b, c),
        OutlineCurve::Cubic(a, b, c, d) => Curve::Cubic(a, b, c, d),
    }
}

/// Every glyph's curves and, at some sizes, pixels.
fn glyph(name: &str, ours: &Font, theirs: &FontRef, id: u16, sizes: &[f32]) {
    let (our_id, their_id) = (GlyphId(id), ab_glyph::GlyphId(id));
    assert_eq!(ours.h_advance_unscaled(our_id), theirs.h_advance_unscaled(their_id), "{name} advance of {id}");
    let (ours_outline, theirs_outline) = (ours.outline(our_id), theirs.outline(their_id));
    assert_eq!(ours_outline.is_some(), theirs_outline.is_some(), "{name} outline of {id}");
    let (Some(a), Some(b)) = (ours_outline, theirs_outline) else { return };
    assert!(a.curves.iter().copied().eq(b.curves.iter().map(curve)), "{name} curves of {id}");
    let [x_min, y_min, x_max, y_max] = a.bounds.map(f32::from);
    assert_eq!(
        [x_min, y_max, x_max, y_min],
        [b.bounds.min.x, b.bounds.min.y, b.bounds.max.x, b.bounds.max.y],
        "{name} bounds of {id}",
    );
    for &size in sizes {
        let raster = ours.raster(our_id, size).unwrap();
        let outlined = theirs.outline_glyph(their_id.with_scale(size)).unwrap();
        let bounds = outlined.px_bounds();
        assert_eq!(
            (raster.left, raster.top, raster.width, raster.height),
            (bounds.min.x, bounds.min.y, bounds.width() as u32, bounds.height() as u32),
            "{name} box of {id} at {size}",
        );
        // A damaged glyph's box can be too large to draw.
        if u64::from(raster.width) * u64::from(raster.height) > 1 << 20 { continue; }
        let mut drawn = Vec::new();
        raster.draw(|x, y, coverage| drawn.push((x, y, coverage.to_bits())));
        let mut pixels = drawn.iter();
        outlined.draw(|x, y, coverage| assert_eq!(pixels.next(), Some(&(x, y, coverage.to_bits())), "{name} pixels of {id} at {size}"));
        assert!(pixels.next().is_none());
    }
}

fn face(name: &str, ours: &Font, theirs: &FontRef) {
    assert_eq!(Some(ours.units_per_em()), theirs.units_per_em(), "{name}");
    assert_eq!(ours.ascent_unscaled(), theirs.ascent_unscaled(), "{name} ascent");
    assert_eq!(ours.descent_unscaled(), theirs.descent_unscaled(), "{name} descent");
    assert_eq!(ours.line_gap_unscaled(), theirs.line_gap_unscaled(), "{name} line gap");

    let mut mapped = Vec::new();
    for character in '\0'..=char::MAX {
        let id = ours.glyph_id(character).0;
        assert_eq!(id, theirs.glyph_id(character).0, "{name} glyph for {character:?}");
        if id != 0 && (character < '\u{250}' || mapped.len() % 97 == 0) { mapped.push(id); }
    }

    // Latin's pairs, then a spread over the rest.
    mapped.truncate(400);
    let count = theirs.glyph_count().max(1) as u64;
    let mut seed = 1u64;
    let mut random = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((seed >> 33) % count) as u16
    };
    let pairs = mapped.iter().flat_map(|&first| mapped.iter().map(move |&second| (first, second)));
    for (first, second) in pairs.chain((0..100_000).map(|_| (random(), random()))) {
        assert_eq!(
            ours.kern_unscaled(GlyphId(first), GlyphId(second)),
            theirs.kern_unscaled(ab_glyph::GlyphId(first), ab_glyph::GlyphId(second)),
            "{name} kerning of {first} and {second}",
        );
    }

    if !theirs.variations().is_empty() {
        for id in 0..theirs.glyph_count() as u16 {
            assert_eq!(ours.h_advance_unscaled(GlyphId(id)), theirs.h_advance_unscaled(ab_glyph::GlyphId(id)), "{name} advance of {id}");
        }
        return;
    }
    let glyphs = theirs.glyph_count() as u16;
    for id in 0..glyphs {
        let sizes: &[f32] = if id < 400 { &[9.0, 24.0, 61.3, 200.0] } else if id % 16 == 0 { &[24.0, 61.3] } else { &[24.0] };
        glyph(name, ours, theirs, id, sizes);
    }
    for id in [glyphs, glyphs.saturating_add(1), u16::MAX] {
        glyph(name, ours, theirs, id, &[24.0]);
    }
}

#[test]
fn every_face_answers_as_ab_glyph_does() {
    let mut directories = repository();
    if let Ok(more) = std::env::var("INK_FONT_DIRS") {
        directories.extend(more.split(':').map(PathBuf::from));
    }
    let mut faces = 0;
    for path in fonts(directories) {
        let data = std::fs::read(&path).unwrap();
        for index in 0.. {
            let name = format!("{} {index}", path.display());
            let theirs = FontRef::try_from_slice_and_index(&data, index);
            let ours = Font::parse(&data, index);
            assert_eq!(ours.is_some(), theirs.is_ok(), "{name}: accepted");
            let (Some(ours), Ok(theirs)) = (ours, theirs) else { break };
            face(&name, &ours, &theirs);
            faces += 1;
        }
    }
    eprintln!("compared {faces} faces");
    assert!(faces >= 8, "only {faces} faces");
}

#[test]
fn damaged_fonts_give_nothing_rather_than_panic() {
    let mut seed = 7u64;
    for path in fonts(repository()) {
        let data = std::fs::read(&path).unwrap();
        if data.len() > 200_000 { continue; }
        for round in 0..400 {
            let mut damaged = data.clone();
            for _ in 0..1 + round % 24 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let at = (seed >> 32) as usize % damaged.len().min(if round % 2 == 0 { 2000 } else { usize::MAX });
                damaged[at] = (seed >> 11) as u8;
            }
            if round % 7 == 0 { damaged.truncate(damaged.len() * (round % 11) / 11); }
            let Some(font) = Font::parse(&damaged, 0) else { continue };
            for character in ['A', 'g', '0', '\u{e05}', '\u{2665}', '\u{4e00}', '\u{1f600}'] {
                let id = font.glyph_id(character);
                font.kern_unscaled(id, id);
                font.h_advance_unscaled(id);
            }
            for id in 0..300 {
                let Some(raster) = font.raster(GlyphId(id), 24.0) else { continue };
                if u64::from(raster.width) * u64::from(raster.height) <= 1 << 16 { raster.draw(|_, _, _| {}); }
            }
        }
    }
}
