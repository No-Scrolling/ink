#![cfg(all(feature = "offscreen", feature = "perf", not(target_arch = "wasm32")))]

use std::sync::Arc;

use ink_core::{AssetBytes, Colour, Mask, MaskRun, Rect, Scene, TextAlign, TextRun};
use ink_renderer_vulkan::{RenderOutcome, Renderer};

const WIDTH: u32 = 1080;
const HEIGHT: u32 = 1240;
const ATLAS_CAP: usize = 16 * 1024 * 1024;

fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn scene(revision: u64) -> Scene {
    Scene {
        revision,
        width: WIDTH,
        height: HEIGHT,
        ..Scene::default()
    }
}

fn render(renderer: &mut Renderer, scene: &Scene) -> (u64, Vec<u8>) {
    assert!(matches!(
        renderer.render(scene).unwrap(),
        RenderOutcome::Presented
    ));
    assert!(renderer.memory_metrics().font_texture_bytes <= ATLAS_CAP);
    let misses = renderer.take_perf_metrics().cache_misses;
    (misses, renderer.pixels().unwrap())
}

fn pixel(pixels: &[u8], x: usize, y: usize) -> &[u8] {
    let offset = (y * WIDTH as usize + x) * 4;
    &pixels[offset..offset + 4]
}

fn page_mask(id: u64, pixels: &Arc<[u8]>) -> MaskRun {
    let rect = rect(id as f32 * 100.0, 1000.0, 90.0, 90.0);
    MaskRun {
        mask: Mask {
            id,
            width: 2046,
            height: 2046,
            pixels: AssetBytes::Owned(pixels.clone()),
            crop: None,
        },
        rect,
        clip: rect,
        colour: Colour::WHITE,
        scrolling: false,
    }
}

#[test]
fn recycling_a_cold_page_keeps_recent_text_and_masks() {
    let opaque = Arc::from(vec![255; 2046 * 2046]);
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    let mut initial = scene(0);
    initial.text.push(TextRun {
        text: "Málaga".into(),
        rect: rect(12.0, 12.0, 600.0, 100.0),
        clip: rect(12.0, 12.0, 600.0, 100.0),
        font_size: 64.0,
        colour: Colour::WHITE,
        align: TextAlign::Start,
        scrolling: false,
        style: ink_core::TextStyle::default(),
    });
    let (_, small) = render(&mut renderer, &initial);
    assert!(renderer.memory_metrics().font_texture_bytes <= 256 * 1024);
    initial.revision += 1;
    initial.masks = (1..=3).map(|id| page_mask(id, &opaque)).collect();
    let (_, expanded) = render(&mut renderer, &initial);
    let text_end = 120 * WIDTH as usize * 4;
    assert!(small[..text_end] == expanded[..text_end]);
    assert_eq!(renderer.memory_metrics().font_texture_bytes, ATLAS_CAP);

    let mut recent = scene(2);
    recent.text = initial.text.clone();
    recent.masks.push(initial.masks[1].clone());
    recent.masks.push(initial.masks[2].clone());
    assert_eq!(render(&mut renderer, &recent).0, 0);

    let mut next = scene(3);
    next.text = initial.text.clone();
    next.masks.push(recent.masks[0].clone());
    next.masks.push(page_mask(4, &opaque));
    let (misses, pixels) = render(&mut renderer, &next);
    assert_eq!(misses, 1, "only the new mask needs an upload");
    let mut fresh = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    assert!(pixels == render(&mut fresh, &next).1);

    let cold = Scene {
        revision: 4,
        masks: vec![initial.masks[0].clone()],
        ..next.clone()
    };
    let (misses, pixels) = render(&mut renderer, &cold);
    assert_eq!(
        misses, 1,
        "the least recently used page must have been recycled"
    );
    assert!(pixels == render(&mut fresh, &cold).1);
}

#[test]
fn draws_every_visible_mask_when_one_frame_exceeds_the_cap() {
    let opaque = Arc::from(vec![255; 2046 * 2046]);
    let clear = Arc::from(vec![0; 2046 * 2046]);
    let mut overfull = scene(1);
    for id in 1..=8 {
        let mut run = page_mask(id, if id % 2 == 0 { &opaque } else { &clear });
        run.scrolling = id % 3 == 0;
        overfull.masks.push(run);
    }
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    for _ in 0..2 {
        let (_, pixels) = render(&mut renderer, &overfull);
        for id in 1..=8 {
            let expected = if id % 2 == 0 { 255 } else { 0 };
            assert_eq!(
                pixel(&pixels, id * 100 + 45, 1045),
                &[expected, expected, expected, 255],
                "mask {id}"
            );
        }
    }

    // The scratch page must be cleared before it returns to resident use.
    let mut after = scene(2);
    after.masks.push(page_mask(9, &clear));
    let (_, pixels) = render(&mut renderer, &after);
    assert_eq!(pixel(&pixels, 945, 1045), &[0, 0, 0, 255]);
}

#[test]
fn oversized_glyphs_match_independent_frames_when_streamed() {
    let mut overfull = scene(1);
    let row_height = 360;
    for (index, text) in ["W", "M", "H"].into_iter().enumerate() {
        let y = (index * row_height) as f32;
        overfull.text.push(TextRun {
            text: text.into(),
            rect: rect(-500.0, y - 1500.0, 4000.0, 4000.0),
            clip: rect(0.0, y, WIDTH as f32, row_height as f32),
            font_size: 4000.0,
            colour: Colour::WHITE,
            align: TextAlign::Start,
            scrolling: index == 1,
            style: ink_core::TextStyle::default(),
        });
    }
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    let (_, pixels) = render(&mut renderer, &overfull);
    assert_eq!(renderer.memory_metrics().font_texture_bytes, ATLAS_CAP);
    for (index, run) in overfull.text.into_iter().enumerate() {
        let mut fresh = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
        let mut single = scene(1);
        single.text.push(run);
        let (_, reference) = render(&mut fresh, &single);
        let start = index * row_height * WIDTH as usize * 4;
        let end = start + row_height * WIDTH as usize * 4;
        assert!(
            reference[start..end]
                .chunks_exact(4)
                .filter(|pixel| pixel[0] > 128)
                .count()
                > 1000,
            "reference glyph {index} must be visible"
        );
        assert!(
            pixels[start..end] == reference[start..end],
            "streamed glyph {index} must match its fresh reference"
        );
    }
}

#[test]
fn revisiting_a_prepared_frame_reuploads_its_recycled_page() {
    let opaque = Arc::from(vec![255; 2046 * 2046]);
    let clear = Arc::from(vec![0; 2046 * 2046]);
    let mut first = scene(1);
    first.masks = (1..=4).map(|id| page_mask(id, &opaque)).collect();
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    let (_, reference) = render(&mut renderer, &first);

    let mut second = scene(2);
    second.masks.extend_from_slice(&first.masks[1..]);
    second.masks.push(page_mask(5, &clear));
    assert_eq!(render(&mut renderer, &second).0, 1);

    first.revision = 3;
    let (misses, pixels) = render(&mut renderer, &first);
    assert_eq!(misses, 1, "the previous frame referenced the recycled page");
    assert!(
        pixels == reference,
        "the previous frame must recover its white mask"
    );
}

fn weighted_run(weight: ink_core::FontWeight) -> TextRun {
    TextRun {
        text: "0".into(),
        rect: rect(12.0, 12.0, 300.0, 300.0),
        clip: rect(12.0, 12.0, 300.0, 300.0),
        font_size: 280.0,
        colour: Colour::WHITE,
        align: TextAlign::Start,
        scrolling: false,
        style: ink_core::TextStyle {
            weight,
            ..Default::default()
        },
    }
}

#[test]
fn updating_distant_labels_preserves_intervening_text_without_reuploading_it() {
    let mut frame = scene(1);
    for i in 0..24 {
        let rect = rect(12.0, 12.0 + i as f32 * 48.0, 1040.0, 48.0);
        frame.text.push(TextRun {
            rect,
            clip: rect,
            font_size: 32.0,
            text: if i == 0 || i == 23 {
                "11".into()
            } else {
                "123456789012345678901234567890".into()
            },
            scrolling: i == 1,
            ..weighted_run(ink_core::FontWeight::Regular)
        });
    }
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    let (_, first) = render(&mut renderer, &frame);
    frame.revision += 1;
    frame.text[0].text = "22".into();
    frame.text[23].text = "33".into();
    let (_, expected) = render(&mut Renderer::offscreen(WIDTH, HEIGHT).unwrap(), &frame);
    let top = 60 * WIDTH as usize * 4;
    let bottom = 1116 * WIDTH as usize * 4;
    assert!(first[..top] != expected[..top]);
    assert!(first[bottom..] != expected[bottom..]);
    assert!(first[top..bottom] == expected[top..bottom]);
    assert!(matches!(
        renderer.render(&frame).unwrap(),
        RenderOutcome::Presented
    ));
    assert!(renderer.pixels().unwrap() == expected);
    let bytes = renderer.take_perf_metrics().uploaded_bytes;
    assert!(bytes < 1024, "two two-digit updates uploaded {bytes} bytes");

    // A longer second edit moves subsequent instances and requires a new draw plan.
    frame.revision += 1;
    frame.text[0].text = "44".into();
    frame.text[23].text = "555".into();
    let (_, expected) = render(&mut Renderer::offscreen(WIDTH, HEIGHT).unwrap(), &frame);
    assert!(render(&mut renderer, &frame).1 == expected);
}

fn inked(pixels: &[u8]) -> usize {
    (0..300)
        .flat_map(|y| (0..300).map(move |x| (x + 12, y + 12)))
        .filter(|&(x, y)| pixel(pixels, x, y)[0] > 127)
        .count()
}

#[test]
fn each_weight_draws_its_own_glyphs_from_a_shared_atlas() {
    use ink_core::FontWeight::{Light, Regular};
    let frame = |revision, weight| Scene {
        text: vec![weighted_run(weight)],
        ..scene(revision)
    };
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    let (_, regular) = render(&mut renderer, &frame(1, Regular));
    let (misses, light) = render(&mut renderer, &frame(2, Light));
    assert_eq!(misses, 1, "the light glyph is not the cached regular glyph");
    // A light stroke covers less of the same digit.
    assert!(inked(&light) < inked(&regular) * 95 / 100);
    let mut fresh = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    assert!(light == render(&mut fresh, &frame(1, Light)).1);
}

fn inked_columns(pixels: &[u8]) -> (usize, usize) {
    let columns: Vec<usize> = (12..612)
        .filter(|&x| (12..312).any(|y| pixel(pixels, x, y)[0] > 127))
        .collect();
    (columns[0], *columns.last().unwrap())
}

#[test]
fn letter_spacing_surrounds_each_grapheme() {
    let frame = |letter_spacing| {
        let mut run = weighted_run(ink_core::FontWeight::Regular);
        run.text = "11".into();
        run.rect.width = 600.0;
        run.clip.width = 600.0;
        run.style.letter_spacing = letter_spacing;
        Scene {
            text: vec![run],
            ..scene(1)
        }
    };
    let (_, plain) = render(&mut Renderer::offscreen(WIDTH, HEIGHT).unwrap(), &frame(0.0));
    let (_, spaced) = render(&mut Renderer::offscreen(WIDTH, HEIGHT).unwrap(), &frame(0.1));
    // 280 px of Public Sans height is 238.3 px per em, so 0.1 em is 23.83 px: half before the
    // first digit, and a whole space between the digits.
    let (plain_start, plain_end) = inked_columns(&plain);
    let (spaced_start, spaced_end) = inked_columns(&spaced);
    assert!((spaced_start as f32 - plain_start as f32 - 11.9).abs() <= 1.0);
    assert!((spaced_end as f32 - plain_end as f32 - 35.7).abs() <= 1.0);
}

#[test]
fn a_moving_clock_redraws_only_the_old_and_new_digits() {
    let mut frame = scene(1);
    for i in 0..12 {
        let rect = rect(48., i as f32 * 96. + 22., 960., 72.);
        frame.text.push(TextRun {
            rect,
            clip: rect,
            font_size: 48.,
            text: "12:34".into(),
            scrolling: i % 2 == 0,
            ..weighted_run(ink_core::FontWeight::Regular)
        });
    }
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    let (_, mut previous) = render(&mut renderer, &frame);
    let full = u64::from(WIDTH) * u64::from(HEIGHT);
    for (x, label) in [(48., "12:35"), (94.5, "16:28"), (49., "10:00"), (48., "12:34")] {
        frame.revision += 1;
        frame.text[6].rect.x = x;
        frame.text[6].text = label.into();
        let (_, expected) = render(&mut Renderer::offscreen(WIDTH, HEIGHT).unwrap(), &frame);
        assert!(previous != expected);
        assert!(matches!(renderer.render(&frame).unwrap(), RenderOutcome::Presented));
        let area = renderer.take_perf_metrics().render_area_pixels;
        assert!(area > 0 && area < full / 40);
        assert!(renderer.pixels().unwrap() == expected, "incorrect pixels at {label}");
        previous = expected;
    }
    // The same edit with a different clear colour invalidates the whole image.
    frame.light = true;
    frame.revision += 1;
    frame.text[6].text = "12:36".into();
    let (_, expected) = render(&mut Renderer::offscreen(WIDTH, HEIGHT).unwrap(), &frame);
    assert!(matches!(renderer.render(&frame).unwrap(), RenderOutcome::Presented));
    assert_eq!(renderer.take_perf_metrics().render_area_pixels, full);
    assert!(renderer.pixels().unwrap() == expected);
}

#[test]
fn scrolling_retains_fixed_pixels_and_erases_the_fading_thumb() {
    let mut frame = scene(1);
    let clip = rect(0., 140.5, 1080., 898.);
    frame.scroll_clip = Some(clip);
    frame.scroll_max = 2000.;
    frame.scroll_bar = Some(ink_core::ScrollBar {
        track: rect(1051., 150., 2., 876.),
        thumb_width: 13.,
    });
    frame.quads.push(ink_core::Quad {
        rect: rect(0., 15., 1080., 54.), clip: rect(0., 0., 1080., 1240.),
        colour: Colour::WHITE, scrolling: false,
    });
    for y in [160., 340., 710., 1090.] {
        let area = rect(42., y, 1038., 72.);
        frame.text.push(TextRun {
            rect: area, clip: area, font_size: 48., text: "A fractional scroll".into(),
            scrolling: true, ..weighted_run(ink_core::FontWeight::Regular)
        });
        frame.quads.push(ink_core::Quad {
            rect: rect(980., y, 100., 45.), clip: area, colour: Colour::WHITE, scrolling: true,
        });
    }
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    let (_, mut previous) = render(&mut renderer, &frame);
    for (offset, alpha) in [(230.25, 1.), (68.75, 1.), (68.75, 0.4), (68.75, 0.)] {
        let moving = frame.scroll_offset != offset;
        frame.scroll_offset = offset;
        frame.scroll_bar_alpha = alpha;
        let (_, expected) = render(&mut Renderer::offscreen(WIDTH, HEIGHT).unwrap(), &frame);
        assert!(previous != expected);
        assert!(matches!(renderer.render(&frame).unwrap(), RenderOutcome::Presented));
        let area = renderer.take_perf_metrics().render_area_pixels;
        assert!(renderer.pixels().unwrap() == expected, "stale pixels at {offset}, opacity {alpha}");
        assert!(area > 0 && area <= if moving { 1080 * 900 } else { 20 * 900 }, "redrew {area} pixels");
        previous = expected;
    }
}

#[test]
fn scrolling_retains_the_title_and_submits_only_visible_artwork() {
    let mut frame = scene(1);
    frame.scroll_clip = Some(rect(0., 200., 1080., 800.));
    frame.scroll_max = 1800.;
    let header = rect(40., 40., 960., 80.);
    frame.text.push(TextRun {
        rect: header, clip: header, text: "Gallery".into(),
        scrolling: false, ..weighted_run(ink_core::FontWeight::Regular)
    });
    for (i, y) in [230., 590., 1020., 1670.].into_iter().enumerate() {
        let area = rect(35., y, 200., 200.);
        frame.images.push(ink_core::ImageRun {
            image: ink_core::ImageData::Remote(ink_core::RemoteImage {
                id: i as u64 + 1, generation: 1, width: 1, height: 1,
                pixels: Arc::from([255, 80 * i as u8, 10, 255]),
            }),
            rect: area, clip: area, fit: ink_core::ImageFit::Cover,
            avatar: None, zoom_id: None, transform: Default::default(), scrolling: true,
        });
    }
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    let (_, initial) = render(&mut renderer, &frame);
    // Each position has two visible photos, including one cropped at the edge.
    for offset in [250.25, 680.5, 250.25] {
        frame.scroll_offset = offset;
        let (_, expected) = render(&mut Renderer::offscreen(WIDTH, HEIGHT).unwrap(), &frame);
        assert!(expected != initial);
        assert!(matches!(renderer.render(&frame).unwrap(), RenderOutcome::Presented));
        assert!(renderer.pixels().unwrap() == expected, "incorrect gallery at {offset}");
        let perf = renderer.take_perf_metrics();
        assert_eq!(perf.draw_calls, 2);
        assert_eq!(perf.instances, 2);
    }
}

#[test]
fn spaced_cover_uploads_share_staging_then_release_it_during_quiet_frames() {
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    let mut frame = scene(1);
    let area = rect(0., 0., 512., 512.);
    for id in 1..=5 {
        let height = if id == 4 { 1024 } else { 512 };
        frame.image_revision += 1;
        frame.images = vec![ink_core::ImageRun {
            image: ink_core::ImageData::Remote(ink_core::RemoteImage {
                id, generation: 1, width: 512, height,
                pixels: Arc::from([20 * id as u8, 60, 30, 255].repeat(512 * height as usize)),
            }),
            rect: area, clip: area, fit: ink_core::ImageFit::Cover,
            avatar: None, zoom_id: None, transform: Default::default(), scrolling: false,
        }];
        assert!(matches!(renderer.render(&frame).unwrap(), RenderOutcome::Presented));
        let metrics = renderer.take_perf_metrics();
        assert_eq!(pixel(&renderer.pixels().unwrap(), 250, 250), &[20 * id as u8, 60, 30, 255]);
        if id == 1 {
            assert_eq!(renderer.memory_metrics().retained_staging_buffer_capacity_bytes, 0);
        } else if id == 3 || id == 5 {
            assert_eq!(metrics.staging_allocations, 0);
        }
        let quiet_frames = if id < 5 { 18 } else { 40 };
        for _ in 0..quiet_frames {
            renderer.render(&frame).unwrap();
        }
    }
    assert_eq!(renderer.memory_metrics().retained_staging_buffer_capacity_bytes, 0);
}

#[test]
fn replacing_and_removing_a_cover_redraws_its_old_and_new_pixels() {
    let mut frame = scene(1);
    let area = rect(25.5, 250., 100., 100.);
    frame.scroll_clip = Some(rect(0., 120., 1080., 900.));
    frame.scroll_offset = 105.25;
    frame.scroll_max = 600.;
    frame.scroll_bar = Some(ink_core::ScrollBar {
        track: rect(1051., 150., 2., 840.),
        thumb_width: 13.,
    });
    let cover = ink_core::ImageRun {
        image: ink_core::ImageData::Remote(ink_core::RemoteImage {
            id: 1, generation: 1, width: 1, height: 1, pixels: Arc::from([255, 0, 0, 255]),
        }),
        rect: area, clip: rect(0., 0., 1080., 1240.), fit: ink_core::ImageFit::Cover,
        avatar: None, zoom_id: None, transform: Default::default(), scrolling: true,
    };
    frame.images.push(cover.clone());
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    let (_, mut last) = render(&mut renderer, &frame);
    for step in 0..5 {
        frame.image_revision += 1;
        match step {
            0 => frame.images[0].image = ink_core::ImageData::Remote(ink_core::RemoteImage {
                id: 1, generation: 2, width: 1, height: 1, pixels: Arc::from([0, 255, 0, 255]),
            }),
            1 => {
                frame.revision += 1;
                frame.images[0].rect.x += 50.;
            }
            2 => frame.images.clear(),
            3 => {
                frame.scroll_offset += 14.75;
                frame.scroll_bar_alpha = 1.;
                frame.images.push(cover.clone());
            }
            _ => {
                frame.scroll_bar_alpha = 0.;
                frame.images.clear();
            }
        }
        let (_, expected) = render(&mut Renderer::offscreen(WIDTH, HEIGHT).unwrap(), &frame);
        assert!(expected != last);
        assert!(matches!(renderer.render(&frame).unwrap(), RenderOutcome::Presented));
        assert!(renderer.pixels().unwrap() == expected, "stale artwork at step {step}");
        let limit = if step < 3 { 20_000 } else { u64::from(WIDTH) * u64::from(HEIGHT) };
        assert!((1..limit).contains(&renderer.take_perf_metrics().render_area_pixels));
        last = expected;
    }
}
