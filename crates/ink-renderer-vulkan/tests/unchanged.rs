#![cfg(all(feature = "offscreen", not(target_arch = "wasm32")))]

//! A renderer leaves out frames which would look like the one on the screen. Every step here
//! compares what it shows with a renderer that has never drawn, whose frame cannot be stale.

use std::sync::Arc;

use ink_core::{
    AssetBytes, Colour, FontWeight, ImageData, ImageFit, ImageRun, ImageTransform, Line, Mask, MaskArt,
    MaskRun, Quad, Rect, RemoteImage, Scene, ScrollBar, TextAlign, TextRun, TextStyle,
};
use ink_renderer_vulkan::{RenderOutcome, Renderer};

const WIDTH: u32 = 300;
const HEIGHT: u32 = 240;

fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Rect { x, y, width, height }
}

/// Render as Android does: glyphs that the system draws are filled with a colour of their own.
fn render(renderer: &mut Renderer, scene: &Scene) -> bool {
    loop {
        match renderer.render(scene).unwrap() {
            RenderOutcome::Presented => return true,
            RenderOutcome::Unchanged => return false,
            RenderOutcome::NeedsSystemGlyph(request) => {
                let red = if request.grapheme == "😀" { 255 } else { 0 };
                let side = usize::from(request.pixel_size);
                renderer.install_system_glyph(request.id, Some(&[red, 255 - red, 0, 255].repeat(side * side))).unwrap();
            }
            outcome => panic!("unexpected outcome {outcome:?}"),
        }
    }
}

struct Screen {
    renderer: Renderer,
    scene: Scene,
    pixels: Vec<u8>,
}

impl Screen {
    fn new(scene: Scene) -> Self {
        let mut renderer = Renderer::offscreen(scene.width, scene.height).unwrap();
        assert!(render(&mut renderer, &scene), "the first frame must be drawn");
        let pixels = renderer.pixels().unwrap();
        Self { renderer, scene, pixels }
    }

    /// Render an update that must change the picture.
    fn change(&mut self, what: &str, change: impl FnOnce(&mut Scene)) {
        change(&mut self.scene);
        self.scene.revision += 1;
        self.changed(what);
    }

    fn changed(&mut self, what: &str) {
        assert!(render(&mut self.renderer, &self.scene), "{what} was not drawn");
        let pixels = self.renderer.pixels().unwrap();
        assert!(pixels != self.pixels, "{what} must change the picture for this test to mean anything");
        self.pixels = pixels;
        self.check(what);
    }

    /// Render an update that must leave the picture alone, without drawing it.
    fn keep(&mut self, what: &str, change: impl FnOnce(&mut Scene)) {
        change(&mut self.scene);
        self.scene.revision += 1;
        assert!(!render(&mut self.renderer, &self.scene), "{what} was drawn again");
        self.check(what);
    }

    fn check(&mut self, what: &str) {
        let mut fresh = Renderer::offscreen(self.scene.width, self.scene.height).unwrap();
        assert!(render(&mut fresh, &self.scene));
        assert!(self.renderer.pixels().unwrap() == fresh.pixels().unwrap(), "the screen is stale after {what}");
    }
}

fn text(value: &str, y: f32, scrolling: bool) -> TextRun {
    TextRun {
        text: value.into(),
        rect: rect(20.0, y, 260.0, 40.0),
        clip: rect(0.0, 0.0, WIDTH as f32, HEIGHT as f32),
        font_size: 30.0,
        colour: Colour::WHITE,
        align: TextAlign::Start,
        scrolling,
        style: TextStyle::default(),
    }
}

fn quad(x: f32, y: f32, scrolling: bool) -> Quad {
    Quad { rect: rect(x, y, 30.0, 10.0), clip: rect(0.0, 0.0, WIDTH as f32, HEIGHT as f32), colour: Colour::WHITE, scrolling }
}

fn image(id: u64, generation: u64, shade: u8) -> ImageRun {
    let area = rect(230.0, 10.0, 40.0, 40.0);
    ImageRun {
        avatar: None,
        image: ImageData::Remote(RemoteImage {
            support: (), id, generation, width: 8, height: 8, pixels: [shade, shade, shade, 255].repeat(64).into(),
        }),
        zoom_id: None,
        rect: area,
        clip: area,
        fit: ImageFit::Contain,
        scrolling: false,
        transform: ImageTransform::default(),
    }
}

fn mask(id: u64, side: u32) -> MaskRun {
    let area = rect(230.0, 60.0, 40.0, 40.0);
    let pixels: Arc<[u8]> = (0..side * side).map(|index| if index % side < side / 2 { 255 } else { 0 }).collect();
    MaskRun {
        mask: Mask { id, art: MaskArt::Pixels { width: side as u16, height: side as u16, pixels: AssetBytes::Owned(pixels) } },
        rect: area,
        clip: area,
        colour: Colour::WHITE,
        scrolling: false,
    }
}

fn line(from: [f32; 2], to: [f32; 2]) -> Line {
    Line { from, to, width: 3.0, clip: rect(0.0, 0.0, WIDTH as f32, HEIGHT as f32), colour: Colour::WHITE, scrolling: false }
}

/// Something of each kind, some of it scrolling.
fn scene() -> Scene {
    Scene {
        revision: 1,
        width: WIDTH,
        height: HEIGHT,
        quads: vec![quad(20.0, 5.0, false), quad(20.0, 200.0, true)],
        lines: vec![line([10.0, 225.0], [280.0, 225.0])],
        text: vec![text("Title", 15.0, false), text("Row", 100.0, true)],
        masks: vec![mask(1, 40)],
        images: vec![image(1, 1, 90)],
        scroll_max: 100.0,
        scroll_clip: Some(rect(0.0, 60.0, WIDTH as f32, 150.0)),
        ..Scene::default()
    }
}

#[test]
fn an_update_which_changes_nothing_visible_keeps_the_frame() {
    let mut screen = Screen::new(scene());
    screen.keep("a revision", |_| {});
    screen.keep("text outside its clip", |scene| {
        let mut hidden = text("Hidden", 100.0, false);
        hidden.clip = rect(0.0, 0.0, 0.0, 0.0);
        scene.text.push(hidden);
    });
    screen.keep("a scrollbar that has faded", |scene| {
        scene.scroll_bar = Some(ScrollBar { track: rect(290.0, 60.0, 4.0, 150.0), thumb_width: 4.0 });
    });
    screen.change("a change after kept frames", |scene| scene.text[1].text = "Now".into());
    screen.keep("a revision after it", |_| {});
}

#[test]
fn every_part_of_a_scene_is_drawn_when_it_changes() {
    let mut screen = Screen::new(scene());
    screen.change("a moved quad", |scene| scene.quads[0].rect.x += 1.0);
    screen.change("a quad's colour", |scene| scene.quads[0].colour.alpha = 0.5);
    screen.change("a quad's clip", |scene| scene.quads[0].clip.width = 30.0);
    screen.change("a removed quad", |scene| { scene.quads.remove(0); });
    screen.change("text", |scene| scene.text[0].text = "Other".into());
    screen.change("the weight of text", |scene| scene.text[0].style.weight = FontWeight::Light);
    screen.change("removed text", |scene| { scene.text.pop(); });
    screen.change("a line", |scene| scene.lines[0].to[1] = 180.0);
    screen.change("a mask of the same size", |scene| scene.masks[0] = mask(2, 20));
    screen.change("a removed mask", |scene| scene.masks.clear());
    screen.change("another image in the same place", |scene| scene.images[0] = image(2, 1, 200));
    screen.change("a zoomed image", |scene| scene.images[0].transform.scale = 0.9);
    screen.change("a removed image", |scene| scene.images.clear());
    screen.change("the colour scheme", |scene| scene.light = true);
}

#[test]
fn what_scrolls_together_with_its_clip_and_bar_is_drawn() {
    let mut screen = Screen::new(scene());
    screen.scene.scroll_offset = 0.25;
    // Scrolling keeps the revision, as only the offset of the scene changes.
    screen.changed("a quarter of a pixel of scrolling");
    screen.scene.scroll_offset = 20.0;
    screen.changed("scrolling");
    screen.keep("a revision while scrolled", |_| {});
    screen.change("the scrolled area", |scene| scene.scroll_clip = Some(rect(0.0, 90.0, WIDTH as f32, 80.0)));
    screen.change("a layer that no longer scrolls", |scene| scene.text[1].scrolling = false);
    screen.scene.scroll_bar = Some(ScrollBar { track: rect(290.0, 60.0, 4.0, 150.0), thumb_width: 4.0 });
    screen.scene.scroll_bar_alpha = 1.0;
    screen.changed("a scrollbar");
    screen.scene.scroll_bar_alpha = 0.5;
    screen.changed("a fading scrollbar");
    screen.scene.scroll_bar_alpha = 0.0;
    screen.changed("a scrollbar that is gone");
}

#[test]
fn new_pixels_behind_the_same_image_are_drawn() {
    let mut screen = Screen::new(scene());
    // Frames of an animation raise only the image revision.
    screen.scene.images[0] = image(1, 2, 180);
    screen.scene.image_revision += 1;
    screen.changed("an animation's next frame");
    screen.change("an image that finished loading", |scene| scene.images[0] = image(1, 3, 20));
}

#[test]
fn an_image_uploaded_ahead_of_time_is_drawn_when_it_takes_the_place_of_another() {
    let mut screen = Screen::new(scene());
    screen.scene.preloaded_images = vec![image(2, 1, 200).image];
    screen.scene.revision += 1;
    render(&mut screen.renderer, &screen.scene);
    screen.keep("a preloaded image", |_| {});
    screen.change("showing the preloaded image", |scene| scene.images[0] = image(2, 1, 200));
}

#[test]
fn an_emoji_which_takes_the_place_of_another_is_drawn() {
    // At this size a page holds one emoji, so both have the same position on their page. When
    // the first goes, its page goes too, and the second page takes over its number.
    let emoji = |value: &str, clip: Rect| TextRun {
        rect: rect(10.0, 10.0, 220.0, 220.0), clip, font_size: 200.0, ..text(value, 0.0, false)
    };
    let everywhere = rect(0.0, 0.0, WIDTH as f32, HEIGHT as f32);
    let nowhere = rect(0.0, 0.0, 0.0, 0.0);
    let mut screen = Screen::new(Scene {
        text: vec![emoji("😀", everywhere), emoji("🐸", nowhere)],
        ..Scene { revision: 1, width: WIDTH, height: HEIGHT, ..Scene::default() }
    });
    screen.change("the second emoji", |scene| scene.text = vec![emoji("🐸", everywhere)]);
}

#[test]
fn a_system_glyph_which_arrives_after_its_text_is_drawn() {
    let mut screen = Screen::new(scene());
    screen.scene.text[0].text = "😀".into();
    screen.scene.revision += 1;
    assert!(matches!(screen.renderer.render(&screen.scene).unwrap(), RenderOutcome::NeedsSystemGlyph(_)));
    screen.changed("a system glyph");
}

#[test]
fn text_streamed_through_one_page_is_drawn_every_time() {
    // Three letters of this size do not fit in the atlas together.
    let mut screen = Screen::new(Scene {
        text: ["W", "M", "H"].iter().enumerate().map(|(index, letter)| TextRun {
            rect: rect(-500.0, index as f32 * 80.0 - 1500.0, 4000.0, 4000.0),
            clip: rect(0.0, index as f32 * 80.0, WIDTH as f32, 80.0),
            font_size: 4000.0,
            ..text(letter, 0.0, false)
        }).collect(),
        ..Scene { revision: 1, width: WIDTH, height: HEIGHT, ..Scene::default() }
    });
    screen.scene.revision += 1;
    assert!(render(&mut screen.renderer, &screen.scene), "a streamed page cannot be compared");
    screen.check("streaming");
    screen.change("ordinary text after streaming", |scene| scene.text = vec![text("Small", 15.0, false)]);
    screen.keep("a revision after it", |_| {});
}

#[test]
fn a_new_size_or_a_lost_frame_is_drawn_although_the_scene_is_the_same() {
    let mut screen = Screen::new(scene());
    // The window can be resized to and fro between two frames, which empties it.
    screen.renderer.resize(WIDTH, HEIGHT / 2);
    screen.renderer.resize(WIDTH, HEIGHT);
    assert!(render(&mut screen.renderer, &screen.scene), "a resized window is empty");
    screen.check("resizing");
    screen.keep("a revision", |_| {});
    screen.renderer.invalidate();
    assert!(render(&mut screen.renderer, &screen.scene), "the window asked for a new frame");
    screen.check("a redraw");
    screen.change("a scene of another size", |scene| scene.height = HEIGHT / 2);
}
