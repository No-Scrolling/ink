#![cfg(all(feature = "offscreen", feature = "text-input", not(target_arch = "wasm32")))]

use ink_core::{Colour, Quad, Rect, Scene};
use ink_renderer_vulkan::{EditorImage, RenderOutcome, Renderer};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 40;
const LEFT: u32 = 20;
const TOP: u32 = 10;

fn pixels(renderer: &mut Renderer, image: Option<&EditorImage>, scene: &Scene) -> Vec<u8> {
    renderer.set_editor(image, scene).unwrap();
    assert!(matches!(renderer.render(scene).unwrap(), RenderOutcome::Presented));
    renderer.pixels().unwrap()
}

fn at(pixels: &[u8], x: u32, y: u32) -> [u8; 3] {
    let offset = ((y * WIDTH + x) * 4) as usize;
    [pixels[offset], pixels[offset + 1], pixels[offset + 2]]
}

/// Every coverage of `ink`, one per column, premultiplied as Android's canvas writes them.
fn coverages(generation: u64, ink: [u8; 3]) -> EditorImage {
    let row: Vec<u8> = (0..=255_u32).flat_map(|coverage| {
        let channel = |value: u8| ((u32::from(value) * coverage + 127) / 255) as u8;
        [channel(ink[0]), channel(ink[1]), channel(ink[2]), coverage as u8]
    }).collect();
    EditorImage { generation, x: LEFT as i32, y: TOP as i32, width: 256, height: 3, pixels: row.repeat(3) }
}

#[test]
fn a_text_editor_looks_as_it_does_in_a_window_that_android_blends() {
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    let mut generation = 0;
    for (revision, (light, fill, behind)) in [
        (false, None, [0, 0, 0]),
        (true, None, [255, 255, 255]),
        (false, Some(Colour { red: 0.65140563, green: 0.09084171, blue: 0.0, alpha: 1.0 }), [211, 85, 0]),
    ].into_iter().enumerate() {
        let mut scene = Scene { revision: revision as u64 + 1, width: WIDTH, height: HEIGHT, light, ..Scene::default() };
        if let Some(colour) = fill {
            let rect = Rect { x: 0.0, y: 0.0, width: WIDTH as f32, height: HEIGHT as f32 };
            scene.quads.push(Quad { rect, clip: rect, colour, scrolling: false });
        }
        for ink in [[255, 255, 255], [0, 0, 0], [137, 137, 137], [230, 40, 60]] {
            generation += 1;
            let image = coverages(generation, ink);
            let shown = pixels(&mut renderer, Some(&image), &scene);
            for coverage in 0..=255_u32 {
                let pixel = &image.pixels[coverage as usize * 4..][..4];
                // The compositor adds the window's premultiplied colour to what is left of the layer below.
                let expected: [u8; 3] = std::array::from_fn(|channel| {
                    (f32::from(pixel[channel]) + behind[channel] as f32 * (255 - coverage) as f32 / 255.0).round().min(255.0) as u8
                });
                let actual = at(&shown, LEFT + coverage, TOP + 1);
                assert!(actual.iter().zip(expected).all(|(actual, expected)| actual.abs_diff(expected) <= 1),
                    "ink {ink:?} over {behind:?} at coverage {coverage}: {actual:?} instead of {expected:?}");
            }
            assert_eq!(at(&shown, LEFT + 255, TOP - 1), behind);
            assert_eq!(at(&shown, LEFT + 256, TOP), behind);
        }
        let closed = pixels(&mut renderer, None, &scene);
        assert_eq!(at(&closed, LEFT + 255, TOP + 1), behind);
    }
}

#[test]
fn a_text_editor_draws_a_frame_when_it_changes_and_none_while_it_rests() {
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    let scene = Scene { revision: 1, width: WIDTH, height: HEIGHT, ..Scene::default() };
    let mut show = |image: Option<&EditorImage>| {
        renderer.set_editor(image, &scene).unwrap();
        let outcome = renderer.render(&scene).unwrap();
        (matches!(outcome, RenderOutcome::Presented), at(&renderer.pixels().unwrap(), LEFT + 255, TOP + 1))
    };
    let caret = coverages(1, [255, 255, 255]);
    let mut blink = coverages(2, [255, 255, 255]);
    blink.pixels.fill(0);
    assert_eq!(show(Some(&caret)), (true, [255, 255, 255]));
    assert_eq!(show(Some(&caret)), (false, [255, 255, 255]));
    assert_eq!(show(Some(&blink)), (true, [0, 0, 0]));
    assert_eq!(show(Some(&blink)), (false, [0, 0, 0]));
    assert_eq!(show(Some(&coverages(3, [255, 255, 255]))), (true, [255, 255, 255]));
    assert_eq!(show(None), (true, [0, 0, 0]));
    assert_eq!(show(None), (false, [0, 0, 0]));
}
