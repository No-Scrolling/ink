use crate::gpu;
use ink_core::{Colour, Rect, Scene};

/// The focused text field as Android's own text editor drew it, for a host whose window Ink fills.
pub struct EditorImage {
    /// Changes with the pixels or their size.
    pub generation: u64,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Premultiplied sRGB, as Android draws.
    pub pixels: Vec<u8>,
}

impl EditorImage {
    pub(crate) fn rect(&self) -> Rect {
        Rect { x: self.x as f32, y: self.y as f32, width: self.width as f32, height: self.height as f32 }
    }

    pub(crate) fn look(&self, scene: &Scene) -> Look {
        Look { generation: self.generation, backdrop: backdrop(scene, self.rect()), page: [scene.width, scene.height] }
    }
}

/// What decides how the editor is drawn: while it stays the same, so does the frame.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Look {
    generation: u64,
    backdrop: [u8; 3],
    page: [u32; 2],
}

pub(crate) struct EditorTexture {
    texture: gpu::Texture,
    pub bind_group: gpu::BindGroup,
    size: [u32; 2],
    pub look: Look,
}

impl EditorTexture {
    /// The texture of `image`, reusing `previous` where its size allows.
    pub fn prepare(previous: Option<Self>, device: &gpu::Device, image: &EditorImage, look: Look) -> Self {
        let size = [image.width, image.height];
        let editor = match previous {
            Some(previous) if previous.size == size => Self { look, ..previous },
            _ => {
                let texture = device.texture(size[0], size[1], false);
                Self { bind_group: texture.bind_group(), texture, size, look }
            }
        };
        device.write_texture(&editor.texture, [0, 0], size, &blended_in_linear(&image.pixels, look.backdrop));
        editor
    }
}

fn to_linear(value: f32) -> f32 {
    if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(value: f32) -> f32 {
    if value <= 0.0031308 { value * 12.92 } else { 1.055 * value.powf(1.0 / 2.4) - 0.055 }
}

/// The plain colour behind `rect`: the last fill that covers it, or the page's own.
fn backdrop(scene: &Scene, rect: Rect) -> [u8; 3] {
    let covers = |outer: Rect| outer.x <= rect.x && outer.y <= rect.y
        && outer.x + outer.width >= rect.x + rect.width && outer.y + outer.height >= rect.y + rect.height;
    let page = if scene.light { Colour::WHITE } else { Colour::BLACK };
    let colour = scene.quads.iter().rev()
        .find(|quad| !quad.scrolling && quad.colour.alpha >= 1.0 && covers(quad.rect) && covers(quad.clip))
        .map_or(page, |quad| quad.colour);
    [colour.red, colour.green, colour.blue].map(|value| (to_srgb(value) * 255.0).round() as u8)
}

/// Android blends sRGB values and Ink blends light, which gives the edges of letters another weight.
/// This returns straight-alpha pixels that look over `backdrop` in Ink as `pixels` do in Android.
fn blended_in_linear(pixels: &[u8], backdrop: [u8; 3]) -> Vec<u8> {
    let mut output = vec![0; pixels.len()];
    let behind = backdrop.map(|value| to_linear(f32::from(value) / 255.0));
    // Nearly all pixels are empty or share the few levels of a letter's edge.
    let mut known = [([0_u8; 4], [0_u8; 4]); 256];
    for (pixel, output) in pixels.chunks_exact(4).zip(output.chunks_exact_mut(4)) {
        let pixel = [pixel[0], pixel[1], pixel[2], pixel[3]];
        if pixel[3] == 0 { continue; }
        let entry = &mut known[usize::from(pixel[3])];
        if entry.0 != pixel {
            *entry = (pixel, convert(pixel, backdrop, behind));
        }
        output.copy_from_slice(&entry.1);
    }
    output
}

fn convert(pixel: [u8; 4], backdrop: [u8; 3], behind: [f32; 3]) -> [u8; 4] {
    let coverage = f32::from(pixel[3]) / 255.0;
    let wanted: [f32; 3] = std::array::from_fn(|index| {
        to_linear((f32::from(pixel[index]) / 255.0 + f32::from(backdrop[index]) / 255.0 * (1.0 - coverage)).min(1.0))
    });
    // The least alpha with which some colour gives every channel its wanted light.
    let alpha = wanted.iter().zip(behind).fold(coverage, |alpha, (wanted, behind)| {
        let room = if *wanted > behind { 1.0 - behind } else { behind };
        if room > 0.0 { alpha.max((wanted - behind).abs() / room) } else { alpha }
    });
    let alpha = (alpha * 255.0 - 0.001).ceil().clamp(1.0, 255.0);
    let colour = |index: usize| {
        let light = behind[index] + (wanted[index] - behind[index]) * 255.0 / alpha;
        (to_srgb(light.clamp(0.0, 1.0)) * 255.0).round() as u8
    };
    [colour(0), colour(1), colour(2), alpha as u8]
}
