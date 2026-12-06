#![cfg(all(feature = "offscreen", not(target_arch = "wasm32")))]

use ink_core::{Colour, Line, Rect, Scene};
use ink_renderer_vulkan::{RenderOutcome, Renderer};

#[test]
fn fixed_and_scrolling_lines_keep_draw_order_and_clipping() {
    const WIDTH: u32 = 160;
    const HEIGHT: u32 = 140;
    let line = |from, to, colour, scrolling| Line {
        from,
        to,
        colour,
        scrolling,
        width: 6.0,
        clip: Rect {
            x: 0.0,
            y: 0.0,
            width: WIDTH as f32,
            height: HEIGHT as f32,
        },
    };
    let scene = Scene {
        revision: 1,
        width: WIDTH,
        height: HEIGHT,
        scroll_offset: 20.0,
        scroll_clip: Some(Rect {
            x: 64.0,
            y: 60.0,
            width: 64.0,
            height: 64.0,
        }),
        lines: vec![
            line([20.0, 100.0], [155.0, 100.0], Colour::WHITE, true),
            line(
                [20.0, 80.0],
                [155.0, 80.0],
                Colour::rgb(1.0, 0.0, 0.0),
                false,
            ),
            line(
                [100.0, 100.0],
                [150.0, 100.0],
                Colour::rgb(0.0, 1.0, 0.0),
                true,
            ),
            line(
                [40.0, 80.0],
                [85.0, 80.0],
                Colour::rgb(0.0, 0.0, 1.0),
                false,
            ),
        ],
        ..Scene::default()
    };
    let mut renderer = Renderer::offscreen(WIDTH, HEIGHT).unwrap();
    assert!(matches!(
        renderer.render(&scene).unwrap(),
        RenderOutcome::Presented
    ));
    let pixels = renderer.pixels().unwrap();

    for (x, y, rgba) in [
        (30, 80, [255, 0, 0, 255]),
        (50, 80, [0, 0, 255, 255]),
        (75, 80, [255, 255, 255, 255]),
        (110, 80, [0, 255, 0, 255]),
        (145, 80, [255, 0, 0, 255]),
        (110, 100, [0, 0, 0, 255]),
    ] {
        let offset = (y * WIDTH as usize + x) * 4;
        assert_eq!(&pixels[offset..offset + 4], &rgba, "pixel ({x}, {y})");
    }
}
