use std::sync::OnceLock;

use crate::{LP3_REFERENCE_SCALE, Mask, MaskArt};

const TOGGLE_CIRCLE_SIZE: f32 = 9.8;
const TOGGLE_CIRCLE_BORDER: f32 = 2.5;
const TOGGLE_MASK_PADDING: u32 = 1;
const TOGGLE_SAMPLES: u32 = 4;
/// Larger icons stretch. The phone's screen is 1,080 pixels wide.
const MAX_ICON_PIXELS: f32 = 1080.0;
const BOUNDS_PIXELS: f32 = 256.0;

impl Mask {
    pub(crate) fn icon(shape: crate::IconShape) -> Self {
        // An edited SVG keeps its name, so what is drawn identifies the icon.
        Self { id: hash(shape.as_bytes()), art: MaskArt::Icon(shape) }
    }

    /// The pixels to draw across `width` pixels of the screen.
    pub fn size(&self, width: f32) -> (u16, u16) {
        match &self.art {
            MaskArt::Pixels { width, height, .. } => (*width, *height),
            MaskArt::Icon(_) => {
                let side = width.round().clamp(1.0, MAX_ICON_PIXELS) as u16;
                (side, side)
            }
        }
    }

    pub fn pixels(&self, width: f32) -> std::borrow::Cow<'_, [u8]> {
        match &self.art {
            MaskArt::Pixels { pixels, .. } => pixels.as_ref().into(),
            MaskArt::Icon(shape) => shape.draw(self.size(width).0).into(),
        }
    }

    pub(crate) fn solid() -> Self {
        Self::new(hash(b"ink_solid"), 1, 1, &[255])
    }

    /// The part of an icon's square that its artwork fills, as fractions of the square.
    pub(crate) fn content_bounds(&self) -> Option<crate::Rect> {
        let (width, height) = self.size(BOUNDS_PIXELS);
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        for (y, row) in self.pixels(BOUNDS_PIXELS).chunks_exact(width.into()).enumerate() {
            let Some(first) = row.iter().position(|&alpha| alpha != 0) else { continue };
            let after = row.iter().rposition(|&alpha| alpha != 0).unwrap_or(first) + 1;
            left = left.min(first as u16);
            top = top.min(y as u16);
            right = right.max(after as u16);
            bottom = y as u16 + 1;
        }
        (right > left && bottom > top).then(|| crate::Rect {
            x: f32::from(left) / f32::from(width),
            y: f32::from(top) / f32::from(height),
            width: f32::from(right - left) / f32::from(width),
            height: f32::from(bottom - top) / f32::from(height),
        })
    }

    pub fn toggle_circle(filled: bool) -> Self {
        static OFF: OnceLock<Mask> = OnceLock::new();
        static ON: OnceLock<Mask> = OnceLock::new();
        let mask = if filled { &ON } else { &OFF };
        mask.get_or_init(|| raster_toggle(filled)).clone()
    }
}

fn raster_toggle(filled: bool) -> Mask {
    let circle_dimension = (TOGGLE_CIRCLE_SIZE * LP3_REFERENCE_SCALE).round() as u32;
    let dimension = circle_dimension + TOGGLE_MASK_PADDING * 2;
    let outer_radius = circle_dimension as f32 / 2.0;
    let inner_radius = outer_radius - TOGGLE_CIRCLE_BORDER * LP3_REFERENCE_SCALE;
    let centre = dimension as f32 / 2.0;
    let mut pixels = vec![0; (dimension * dimension) as usize];

    for y in 0..dimension {
        for x in 0..dimension {
            let mut covered = 0;
            for sample_y in 0..TOGGLE_SAMPLES {
                for sample_x in 0..TOGGLE_SAMPLES {
                    let sample_x = x as f32 + (sample_x as f32 + 0.5) / TOGGLE_SAMPLES as f32;
                    let sample_y = y as f32 + (sample_y as f32 + 0.5) / TOGGLE_SAMPLES as f32;
                    let distance =
                        ((sample_x - centre).powi(2) + (sample_y - centre).powi(2)).sqrt();
                    if distance <= outer_radius && (filled || distance >= inner_radius) {
                        covered += 1;
                    }
                }
            }
            pixels[(y * dimension + x) as usize] =
                (covered * 255 / (TOGGLE_SAMPLES * TOGGLE_SAMPLES)) as u8;
        }
    }

    Mask::owned(
        hash(if filled { "ink_toggle_on" } else { "ink_toggle_off" }.as_bytes()),
        dimension as u16,
        dimension as u16,
        pixels,
    )
}

fn hash(bytes: &[u8]) -> u64 {
    let mut value = 0xcbf29ce484222325_u64;
    for byte in bytes {
        value ^= u64::from(*byte);
        value = value.wrapping_mul(0x100000001b3);
    }
    value
}
