use super::*;

#[test]
fn fifteen_second_seek_icons_keep_the_original_ring_and_have_new_numerals() {
    for (fifteen, ten) in [("replay_15", "replay_10"), ("forward_15", "forward_10")] {
        let icon = material(fifteen, true).unwrap().draw(143);
        let original = material(ten, true).unwrap().draw(143);
        assert!(icon.contains(&255));
        // The numerals sit below the upper ring and arrow. A missing glyph or
        // accidental use of the general filled font changes this region.
        let upper_ring = 40 * 143;
        assert_eq!(icon[..upper_ring], original[..upper_ring]);
        assert_ne!(icon, original);
    }
}

fn svg_icon(body: &str) -> Result<IconShape> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("ink-icon-{}-{number}.svg", std::process::id()));
    std::fs::write(&path, body)?;
    let icon = svg(&path);
    std::fs::remove_file(path)?;
    icon
}

/// Averages the opacity that resvg gives each pixel, sampled eight times across and down.
fn reference(body: &str, side: usize) -> Vec<u8> {
    const SAMPLES: usize = 8;
    let tree = usvg::Tree::from_str(body, &usvg::Options::default()).unwrap();
    let wide = side * SAMPLES;
    let mut pixels = resvg::tiny_skia::Pixmap::new(wide as u32, wide as u32).unwrap();
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = wide as f32 / width.max(height);
    let centre = Transform::from_translate((wide as f32 - width * scale) / 2.0, (wide as f32 - height * scale) / 2.0);
    resvg::render(&tree, centre.pre_scale(scale, scale), &mut pixels.as_mut());
    (0..side * side).map(|index| {
        let (left, top) = (index % side * SAMPLES, index / side * SAMPLES);
        let total: usize = (0..SAMPLES * SAMPLES)
            .map(|sample| usize::from(pixels.pixels()[(top + sample / SAMPLES) * wide + left + sample % SAMPLES].alpha()))
            .sum();
        (total / (SAMPLES * SAMPLES)) as u8
    }).collect()
}

#[test]
fn svg_icons_match_a_reference_renderer() {
    let cases = [
        ("a hole from the even-odd rule", r#"<path fill-rule="evenodd" d="M2 2h20v20H2zM6 6h12v12H6zM10 10h4v4h-4z"/>"#),
        ("a hole from winding", r#"<path d="M2 2h20v20H2zM7 7v10h10V7z"/>"#),
        ("curves and arcs", r#"<path d="M12 2C6 2 2 6 2 12s4 10 10 10 10-4 10-10S18 2 12 2z"/><path d="M4 23a8 8 0 0 1 16 0z"/>"#),
        ("round strokes", r#"<path fill="none" stroke="red" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" d="M4 4l8 14 8-14M4 21h16"/>"#),
        ("mitred and dashed strokes", r#"<path fill="none" stroke="black" stroke-width="3" d="M4 20L12 5l8 15"/><path stroke="black" stroke-dasharray="3 2" d="M2 22h20"/>"#),
        ("a stroke scaled by its group", r#"<g transform="translate(12 12) rotate(30) scale(2 1)"><circle r="4" fill="none" stroke="black"/></g>"#),
        ("transparent shapes that overlap", r#"<rect x="2" y="2" width="12" height="12" opacity=".5"/><rect x="9" y="9" width="12" height="12" fill-opacity=".3"/>"#),
        ("a transparent group", r#"<g opacity=".4"><rect x="2" y="2" width="12" height="12"/><rect x="9" y="9" width="12" height="12"/></g>"#),
        ("a clip that cuts", r##"<clipPath id="a"><circle cx="12" cy="12" r="8"/></clipPath><g clip-path="url(#a)"><rect width="12" height="24"/><rect x="14" width="4" height="24"/></g>"##),
        ("a clip around everything", r##"<clipPath id="a"><path d="M0 0h24v24H0z"/></clipPath><g clip-path="url(#a)"><path d="M4 4h9v9H4z"/></g><path d="M15 15h5v5h-5z"/>"##),
        ("a mask with a black cut", r##"<mask id="a"><path fill="#fff" d="M0 0h24v24H0z"/><path stroke="#000" stroke-width="4" d="M2 2l20 20"/></mask><path mask="url(#a)" d="M3 3h18v18H3z"/>"##),
        ("a mask by opacity", r##"<mask id="a" style="mask-type:alpha"><path fill="#111" d="M0 0h12v24H0z"/><path opacity=".5" d="M12 0h12v24H12z"/></mask><path mask="url(#a)" d="M3 3h18v18H3z"/>"##),
        ("shapes that leave every edge", r#"<circle cx="1" cy="12" r="6"/><circle cx="24" cy="4" r="5"/><path d="M-9 20L40 14V17L-9 23z"/><path d="M10-5h3v12h-3z"/>"#),
        ("a gradient between solid colours", r##"<linearGradient id="a"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient><path fill="url(#a)" d="M4 4h16v9H4z"/>"##),
        ("strokes painted first", r#"<path paint-order="stroke" fill-opacity=".5" stroke="black" stroke-width="4" d="M6 6h12v12H6z"/>"#),
    ];
    for (name, body) in cases {
        for view in ["0 0 24 24", "0 0 24 16"] {
            let body = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view}">{body}</svg>"#);
            let shape = svg_icon(&body).unwrap_or_else(|error| panic!("{name}: {error:#}"));
            for side in [36, 133] {
                let (icon, reference) = (shape.draw(side), reference(&body, side.into()));
                let differences = icon.iter().zip(&reference).map(|(icon, reference)| u32::from(icon.abs_diff(*reference)));
                let (largest, total) = (differences.clone().max().unwrap(), differences.sum::<u32>());
                assert!(largest <= 48 && total <= icon.len() as u32 * 3 / 2, "{name} in {view} at {side}: largest {largest}, total {total}");
            }
        }
    }
}

#[test]
fn svg_icons_that_one_colour_cannot_show_are_refused() {
    for (body, reason) in [
        (r##"<linearGradient id="a"><stop/><stop offset="1" stop-opacity="0"/></linearGradient><path fill="url(#a)" d="M4 4h16v9H4z"/>"##, "gradient that fades"),
        (r##"<filter id="a"><feGaussianBlur stdDeviation="2"/></filter><path filter="url(#a)" d="M4 4h16v9H4z"/>"##, "filter"),
        (r##"<image width="24" height="24" href="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="/>"##, "image"),
    ] {
        let error = svg_icon(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">{body}</svg>"#)).unwrap_err();
        assert!(format!("{error:#}").contains(reason), "{error:#}");
    }
}
