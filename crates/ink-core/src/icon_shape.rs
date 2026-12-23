use std::sync::Arc;

use ab_glyph_rasterizer::{Point, Rasterizer, point};
use ink_error::{Result, ensure};

// The first byte of each step. `EVEN_ODD` and `SHADED` are flags on a path.
const PATH: u8 = 0;
const EVEN_ODD: u8 = 1;
const SHADED: u8 = 2;
const LAYER: u8 = 4;
const CLIP: u8 = 5;
const MERGE: u8 = 6;

/// An icon's outlines, which stay sharp at any size.
///
/// The bytes hold the units along each side of the icon's square, then its steps. Each point is
/// the difference from the point before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconShape(Arc<[u8]>);

/// Paths paint onto the top layer of coverage, starting with the icon itself.
#[derive(Clone, Debug, PartialEq)]
pub enum IconStep {
    /// Moves what the path covers towards `value`, by `alpha`.
    Path { even_odd: bool, value: u8, alpha: u8, segments: Vec<IconSegment> },
    /// Starts an empty layer.
    Layer,
    /// Keeps only the parts of the layer below that the top layer covers, and removes the top layer.
    Clip,
    /// Paints the top layer onto the layer below, and removes it.
    Merge { alpha: u8 },
}

/// Contours close themselves. The last point of each segment is where the next one starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IconSegment {
    Move([i32; 2]),
    Line([i32; 2]),
    Quad([[i32; 2]; 2]),
    Cubic([[i32; 2]; 3]),
}

impl IconSegment {
    fn points(&self) -> &[[i32; 2]] {
        match self {
            Self::Move(point) | Self::Line(point) => std::slice::from_ref(point),
            Self::Quad(points) => points,
            Self::Cubic(points) => points,
        }
    }

    fn kind(&self) -> u8 {
        match self {
            Self::Move(_) => 1,
            Self::Line(_) => 2,
            Self::Quad(_) => 3,
            Self::Cubic(_) => 4,
        }
    }
}

impl IconShape {
    /// Coordinates run from 0 to `units`, left to right and top to bottom. Nothing may reach past
    /// the left or right edge.
    pub fn new(units: u16, steps: &[IconStep]) -> Result<Self> {
        ensure!(units > 0, "an icon needs a size");
        let mut bytes = Vec::new();
        write_number(&mut bytes, i32::from(units));
        for step in steps {
            match step {
                IconStep::Path { even_odd, value, alpha, segments } => {
                    let shaded = (*value, *alpha) != (255, 255);
                    bytes.push(PATH | if *even_odd { EVEN_ODD } else { 0 } | if shaded { SHADED } else { 0 });
                    if shaded { bytes.extend([*value, *alpha]); }
                    let mut from = [0; 2];
                    for segment in segments {
                        bytes.push(segment.kind());
                        for &to in segment.points() {
                            ensure!((0..=i32::from(units)).contains(&to[0]), "an icon reaches past its edge");
                            for axis in 0..2 { write_number(&mut bytes, to[axis] - from[axis]); }
                            from = to;
                        }
                    }
                    bytes.push(0);
                }
                IconStep::Layer => bytes.push(LAYER),
                IconStep::Clip => bytes.push(CLIP),
                IconStep::Merge { alpha } => bytes.extend([MERGE, *alpha]),
            }
        }
        Ok(Self(bytes.into()))
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Self {
        Self(bytes.into())
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Returns the icon's coverage in a square of `size` pixels.
    pub fn draw(&self, size: u16) -> Vec<u8> {
        let side = usize::from(size);
        let blank = || vec![0.0_f32; side * side];
        let mut input = Input(&self.0);
        let scale = f32::from(size) / input.number() as f32;
        let mut raster = Rasterizer::new(side, side);
        let mut layers = vec![blank()];
        while let Some(step) = input.byte() {
            match step {
                LAYER => layers.push(blank()),
                CLIP | MERGE => {
                    let alpha = if step == MERGE { unit(input.byte()) } else { 1.0 };
                    let Some(top) = layers.pop() else { break };
                    let Some(below) = layers.last_mut() else { break };
                    for (below, top) in below.iter_mut().zip(top) {
                        *below = if step == CLIP { *below * top } else { over(*below, 1.0, top * alpha) };
                    }
                }
                path => {
                    let (value, alpha) = if path & SHADED != 0 {
                        (unit(input.byte()), unit(input.byte()))
                    } else {
                        (1.0, 1.0)
                    };
                    raster.clear();
                    input.outline(&mut raster, scale);
                    let Some(layer) = layers.last_mut() else { break };
                    raster.for_each_pixel(|index, coverage| {
                        if coverage == 0.0 { return; }
                        let coverage = if path & EVEN_ODD != 0 {
                            1.0 - (coverage % 2.0 - 1.0).abs()
                        } else {
                            coverage.min(1.0)
                        };
                        layer[index] = over(layer[index], value, coverage * alpha);
                    });
                }
            }
        }
        layers.swap_remove(0).into_iter().map(|coverage| (coverage * 255.0).round() as u8).collect()
    }
}

fn over(below: f32, value: f32, alpha: f32) -> f32 {
    below + (value - below) * alpha
}

fn unit(byte: Option<u8>) -> f32 {
    f32::from(byte.unwrap_or_default()) / 255.0
}

/// Small numbers of either sign take one byte.
fn write_number(bytes: &mut Vec<u8>, number: i32) {
    let mut rest = ((number << 1) ^ (number >> 31)) as u32;
    while rest >= 0x80 {
        bytes.push(rest as u8 | 0x80);
        rest >>= 7;
    }
    bytes.push(rest as u8);
}

struct Input<'a>(&'a [u8]);

impl Input<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }

    fn number(&mut self) -> i32 {
        let (mut value, mut shift) = (0_u32, 0);
        while let Some(byte) = self.byte() {
            value |= u32::from(byte & 0x7f).wrapping_shl(shift);
            if byte < 0x80 { break; }
            shift += 7;
        }
        (value >> 1) as i32 ^ -((value & 1) as i32)
    }

    fn outline(&mut self, raster: &mut Rasterizer, scale: f32) {
        let mut position = [0_i32; 2];
        let mut next = |input: &mut Self| -> Point {
            for axis in &mut position { *axis = axis.wrapping_add(input.number()); }
            point(position[0] as f32 * scale, position[1] as f32 * scale)
        };
        let (mut start, mut from) = (point(0.0, 0.0), point(0.0, 0.0));
        while let Some(kind) = self.byte() {
            if kind <= 1 { raster.draw_line(from, start); }
            if kind == 0 { break; }
            let first = next(self);
            from = match kind {
                1 => { start = first; first }
                2 => { raster.draw_line(from, first); first }
                3 => { let to = next(self); raster.draw_quad(from, first, to); to }
                _ => {
                    let (second, to) = (next(self), next(self));
                    raster.draw_cubic(from, first, second, to);
                    to
                }
            };
        }
    }
}
