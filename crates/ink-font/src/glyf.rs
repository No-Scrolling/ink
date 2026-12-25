//! TrueType outlines.

use ab_glyph_rasterizer::{Point, point};

use crate::{Pen, array, i16_at, u8_at, u16_at, u32_at};

/// How deeply components may nest, and how many one glyph may draw in all.
const DEPTH: u8 = 32;
const COMPONENTS: u32 = 4096;

pub(crate) struct Glyf<'a> {
    /// Where each glyph starts, in pairs of bytes unless `long`.
    loca: &'a [u8],
    long: bool,
    glyf: &'a [u8],
}

/// `[a, b, c, d, e, f]`, applied as `(a x + c y + e, b x + d y + f)`.
type Transform = [f32; 6];

const IDENTITY: Transform = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn combine([a, b, c, d, e, f]: Transform, [g, h, i, j, k, l]: Transform) -> Transform {
    [a * g + c * h, b * g + d * h, a * i + c * j, b * i + d * j, a * k + c * l + e, b * k + d * l + f]
}

/// Turns a contour's points, on the curve or off it, into lines and quadratic curves.
struct Contour<'a> {
    pen: &'a mut Pen,
    transform: Transform,
    first_on: Option<Point>,
    first_off: Option<Point>,
    last_off: Option<Point>,
}

fn middle(from: Point, to: Point) -> Point {
    point(from.x + 0.5 * (to.x - from.x), from.y + 0.5 * (to.y - from.y))
}

impl Contour<'_> {
    fn place(&self, at: Point) -> Point {
        let [a, b, c, d, e, f] = self.transform;
        if self.transform == IDENTITY { return at; }
        point(a * at.x + c * at.y + e, b * at.x + d * at.y + f)
    }

    fn quad(&mut self, control: Point, to: Point) {
        let (control, to) = (self.place(control), self.place(to));
        self.pen.quad_to(control, to);
    }

    fn start(&mut self, at: Point) {
        self.first_on = Some(at);
        let at = self.place(at);
        self.pen.move_to(at);
    }

    fn push(&mut self, at: Point, on_curve: bool, last: bool) {
        if self.first_on.is_none() {
            if on_curve {
                self.start(at);
            } else if let Some(off) = self.first_off {
                self.last_off = Some(at);
                self.start(middle(off, at));
            } else {
                self.first_off = Some(at);
            }
        } else {
            match (self.last_off, on_curve) {
                (Some(off), true) => {
                    self.last_off = None;
                    self.quad(off, at);
                }
                (Some(off), false) => {
                    self.last_off = Some(at);
                    self.quad(off, middle(off, at));
                }
                (None, true) => {
                    let at = self.place(at);
                    self.pen.line_to(at);
                }
                (None, false) => self.last_off = Some(at),
            }
        }
        if last { self.finish(); }
    }

    fn finish(&mut self) {
        if let (Some(first), Some(last)) = (self.first_off, self.last_off) {
            self.last_off = None;
            self.quad(last, middle(last, first));
        }
        if let Some(on) = self.first_on {
            match self.first_off.or(self.last_off) {
                Some(off) => self.quad(off, on),
                None => {
                    let on = self.place(on);
                    self.pen.line_to(on);
                }
            }
        }
        (self.first_on, self.first_off, self.last_off) = (None, None, None);
        self.pen.close();
    }
}

impl<'a> Glyf<'a> {
    pub(crate) fn parse(loca: &'a [u8], glyf: &'a [u8], glyphs: u16, long: bool) -> Option<Self> {
        let size = if long { 4 } else { 2 };
        let held = u16::try_from(loca.len() / size).ok()?;
        let loca = array(loca, 0, glyphs.saturating_add(1).min(held).into(), size)?;
        Some(Self { loca, long, glyf })
    }

    fn glyph(&self, id: u16) -> Option<&'a [u8]> {
        let at = |index: usize| if self.long {
            u32_at(self.loca, index * 4).map(|offset| offset as usize)
        } else {
            u16_at(self.loca, index * 2).map(|offset| usize::from(offset) * 2)
        };
        let (start, end) = (at(id.into())?, at(usize::from(id) + 1)?);
        if id == u16::MAX || start >= end { return None; }
        self.glyf.get(start..end)
    }

    pub(crate) fn outline(&self, id: u16, pen: &mut Pen) -> Option<()> {
        let mut budget = COMPONENTS;
        self.draw(self.glyph(id)?, IDENTITY, 0, &mut budget, pen)
    }

    fn draw(&self, data: &[u8], transform: Transform, depth: u8, budget: &mut u32, pen: &mut Pen) -> Option<()> {
        if depth >= DEPTH { return None; }
        *budget = budget.checked_sub(1)?;
        let contours = i16_at(data, 0)?;
        // The box in the header is skipped: the drawn points give the one that is used.
        if contours > 0 {
            simple(data.get(10..)?, contours as usize, &mut Contour { pen, transform, first_on: None, first_off: None, last_off: None })
        } else if contours < 0 {
            self.compound(data.get(10..)?, transform, depth, budget, pen)
        } else {
            Some(())
        }
    }

    fn compound(&self, data: &[u8], transform: Transform, depth: u8, budget: &mut u32, pen: &mut Pen) -> Option<()> {
        let mut at = 0;
        loop {
            // A list cut short ends the glyph with the components read so far.
            let Some((id, own, more)) = component(data, &mut at) else { return Some(()) };
            if let Some(glyph) = self.glyph(id) {
                self.draw(glyph, combine(transform, own), depth + 1, budget, pen)?;
            }
            if !more { return Some(()); }
        }
    }
}

/// A compound glyph's next part: its glyph, its placement and whether another follows.
fn component(data: &[u8], at: &mut usize) -> Option<(u16, Transform, bool)> {
    let flags = u16_at(data, *at)?;
    let id = u16_at(data, *at + 2)?;
    *at += 4;
    let mut transform = IDENTITY;
    // Arguments that name points to match instead are not read.
    if flags & 0x2 != 0 {
        for slot in [4, 5] {
            if flags & 0x1 != 0 {
                transform[slot] = i16_at(data, *at)?.into();
                *at += 2;
            } else {
                transform[slot] = (u8_at(data, *at)? as i8).into();
                *at += 1;
            }
        }
    }
    let scale = |at: &mut usize| {
        let value = f32::from(i16_at(data, *at)?) / 16384.0;
        *at += 2;
        Some(value)
    };
    if flags & 0x80 != 0 {
        for slot in 0..4 { transform[slot] = scale(at)?; }
    } else if flags & 0x40 != 0 {
        transform[0] = scale(at)?;
        transform[3] = scale(at)?;
    } else if flags & 0x8 != 0 {
        transform[0] = scale(at)?;
        transform[3] = transform[0];
    }
    Some((id, transform, flags & 0x20 != 0))
}

/// A simple glyph after its header: contour ends, instructions, flags and then coordinates.
fn simple(data: &[u8], contours: usize, contour: &mut Contour) -> Option<()> {
    let ends = array(data, 0, contours, 2)?;
    let end = |index: usize| u16_at(ends, index * 2);
    let points = end(contours - 1)?.checked_add(1)?;
    if points == 1 { return Some(()); }
    let flags_start = contours * 2 + 2 + usize::from(u16_at(data, contours * 2)?);

    // The flags say how long the x coordinates are, so where the y coordinates start.
    let (mut at, mut left, mut x_length, mut y_length) = (flags_start, u32::from(points), 0, 0);
    while left > 0 {
        let flags = u8_at(data, at)?;
        at += 1;
        let mut repeats = 1;
        if flags & 0x8 != 0 {
            repeats += u32::from(u8_at(data, at)?);
            at += 1;
        }
        left = left.checked_sub(repeats)?;
        let length = |short: u8, same: u8| if flags & short != 0 { 1 } else if flags & same == 0 { 2 } else { 0 };
        x_length += length(0x2, 0x10) * repeats as usize;
        y_length += length(0x4, 0x20) * repeats as usize;
    }
    let flags = data.get(flags_start..at)?;
    let xs = array(data, at, x_length, 1)?;
    let ys = array(data, at + x_length, y_length, 1)?;

    let step = |coordinates: &[u8], at: &mut usize, flags: u8, short: u8, same: u8| -> i16 {
        if flags & short != 0 {
            let value = i16::from(u8_at(coordinates, *at).unwrap_or(0));
            *at += 1;
            if flags & same != 0 { value } else { -value }
        } else if flags & same == 0 {
            let value = i16_at(coordinates, *at).unwrap_or(0);
            *at += 2;
            value
        } else {
            0
        }
    };
    let (mut flag_at, mut x_at, mut y_at) = (0, 0, 0);
    let (mut flag, mut repeats) = (0, 0);
    let (mut x, mut y) = (0i16, 0i16);
    let (mut next_end, mut in_contour) = (1, end(0)?);
    for _ in 0..points {
        if repeats == 0 {
            flag = u8_at(flags, flag_at).unwrap_or(0);
            flag_at += 1;
            if flag & 0x8 != 0 {
                repeats = u8_at(flags, flag_at).unwrap_or(0);
                flag_at += 1;
            }
        } else {
            repeats -= 1;
        }
        x = x.wrapping_add(step(xs, &mut x_at, flag, 0x2, 0x10));
        y = y.wrapping_add(step(ys, &mut y_at, flag, 0x4, 0x20));
        let last = in_contour == 0;
        if !last {
            in_contour -= 1;
        } else if next_end < contours {
            in_contour = end(next_end)?.saturating_sub(end(next_end - 1)?).saturating_sub(1);
            next_end += 1;
        }
        contour.push(point(x.into(), y.into()), flag & 0x1 != 0, last);
    }
    Some(())
}
