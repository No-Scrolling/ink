//! What Ink reads from a TrueType or OpenType font: its metrics, character map, advances,
//! kerning and outlines. A font the system supplies can still be damaged, so every read is
//! checked and gives nothing rather than failing.
//!
//! The rules for choosing between tables and subtables follow ttf-parser, and those from an
//! outline to pixels follow ab_glyph, so that text keeps the widths and pixels it had with them.

mod cff;
mod glyf;

use ab_glyph_rasterizer::{Rasterizer, point};
pub use ab_glyph_rasterizer::Point;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GlyphId(pub u16);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    Line(Point, Point),
    Quad(Point, Point, Point),
    Cubic(Point, Point, Point, Point),
}

fn bytes<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    data.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn u8_at(data: &[u8], at: usize) -> Option<u8> {
    data.get(at).copied()
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    bytes(data, at).map(u16::from_be_bytes)
}

fn i16_at(data: &[u8], at: usize) -> Option<i16> {
    bytes(data, at).map(i16::from_be_bytes)
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    bytes(data, at).map(u32::from_be_bytes)
}

/// `count` records of `size` bytes each.
fn array(data: &[u8], at: usize, count: usize, size: usize) -> Option<&[u8]> {
    data.get(at..at.checked_add(count.checked_mul(size)?)?)
}

/// The record that `compare` calls equal, among records sorted by it.
fn search(records: &[u8], size: usize, compare: impl Fn(&[u8]) -> std::cmp::Ordering) -> Option<&[u8]> {
    let record = |index: usize| &records[index * size..(index + 1) * size];
    let mut left = records.len() / size;
    if left == 0 { return None; }
    let mut base = 0;
    while left > 1 {
        let half = left / 2;
        if compare(record(base + half)).is_le() { base += half; }
        left -= half;
    }
    Some(record(base)).filter(|found| compare(found).is_eq())
}

/// An outline as it is read, with the box around every point given to it.
struct Pen {
    curves: Vec<Curve>,
    last: Point,
    start: Option<Point>,
    min: Point,
    max: Point,
}

impl Pen {
    fn bound(&mut self, to: Point) {
        self.min = point(self.min.x.min(to.x), self.min.y.min(to.y));
        self.max = point(self.max.x.max(to.x), self.max.y.max(to.y));
    }

    fn move_to(&mut self, to: Point) {
        self.bound(to);
        self.last = to;
        self.start = Some(to);
    }

    fn line_to(&mut self, to: Point) {
        self.bound(to);
        self.curves.push(Curve::Line(self.last, to));
        self.last = to;
    }

    fn quad_to(&mut self, control: Point, to: Point) {
        self.bound(control);
        self.bound(to);
        self.curves.push(Curve::Quad(self.last, control, to));
        self.last = to;
    }

    fn cubic_to(&mut self, first: Point, second: Point, to: Point) {
        self.bound(first);
        self.bound(second);
        self.bound(to);
        self.curves.push(Curve::Cubic(self.last, first, second, to));
        self.last = to;
    }

    fn close(&mut self) {
        if let Some(start) = self.start.take() {
            self.curves.push(Curve::Line(self.last, start));
        }
    }

    /// The box in whole font units as `[x_min, y_min, x_max, y_max]`, unless it encloses no area.
    fn bounds(&self) -> Option<[i16; 4]> {
        let whole = |value: f32| (value > -32769.0 && value < 32768.0).then_some(value as i16);
        let bounds @ [x_min, y_min, x_max, y_max] = [whole(self.min.x)?, whole(self.min.y)?, whole(self.max.x)?, whole(self.max.y)?];
        (x_min < x_max && y_min < y_max).then_some(bounds)
    }
}

/// A glyph's curves in font units.
#[derive(Debug)]
pub struct Outline {
    pub curves: Vec<Curve>,
    /// `[x_min, y_min, x_max, y_max]`
    pub bounds: [i16; 4],
}

/// A glyph placed at the pixel origin at one size, ready to be drawn.
pub struct Raster {
    outline: Outline,
    scale: f32,
    /// Where the raster starts from the pen and the baseline.
    pub left: f32,
    pub top: f32,
    pub width: u32,
    pub height: u32,
}

impl Raster {
    /// Calls `pixel` with the coverage of every pixel, row by row.
    pub fn draw(&self, pixel: impl FnMut(u32, u32, f32)) {
        let scale = self.scale;
        let offset = point(0.0 - self.left, 0.0 - self.top);
        let place = |from: Point| point(from.x * scale, from.y * -scale) + offset;
        let mut rasterizer = Rasterizer::new(self.width as usize, self.height as usize);
        for curve in &self.outline.curves {
            match *curve {
                Curve::Line(a, b) => rasterizer.draw_line(place(a), place(b)),
                Curve::Quad(a, b, c) => rasterizer.draw_quad(place(a), place(b), place(c)),
                Curve::Cubic(a, b, c, d) => rasterizer.draw_cubic(place(a), place(b), place(c), place(d)),
            }
        }
        rasterizer.for_each_pixel_2d(pixel);
    }
}

/// A `kern` subtable of horizontal pairs.
struct Kern<'a> {
    format: u8,
    header: usize,
    data: &'a [u8],
}

pub struct Font<'a> {
    units_per_em: u16,
    ascent: i16,
    descent: i16,
    line_gap: i16,
    /// The `hmtx` advance and side bearing pairs, and how many glyphs they answer for.
    metrics: &'a [u8],
    measured: u16,
    /// The Unicode character map subtables, in the font's order.
    cmap: Vec<&'a [u8]>,
    kern: Vec<Kern<'a>>,
    glyf: Option<glyf::Glyf<'a>>,
    cff: Option<cff::Cff<'a>>,
}

impl<'a> Font<'a> {
    /// The face at `index`, which is zero unless `data` is a collection.
    pub fn parse(data: &'a [u8], index: u32) -> Option<Self> {
        const COLLECTION: u32 = u32::from_be_bytes(*b"ttcf");
        let outlines = |magic| matches!(magic, 0x0001_0000 | 0x7472_7565 | 0x4f54_544f);
        let mut start = 0;
        let mut magic = u32_at(data, 0)?;
        if magic == COLLECTION {
            let faces = array(data, 12, u32_at(data, 8)? as usize, 4)?;
            start = u32_at(faces, (index as usize).checked_mul(4)?)? as usize;
            if start < 12 + faces.len() { return None; }
            magic = u32_at(data, start)?;
        } else if index != 0 {
            return None;
        }
        if !outlines(magic) { return None; }
        let records = array(data, start + 12, u16_at(data, start + 4)? as usize, 16)?;
        // A later record of the same table replaces an earlier one.
        let table = |tag: &[u8; 4]| {
            let record = records.chunks_exact(16).rev().find(|record| &record[..4] == tag)?;
            let offset = u32_at(record, 8)? as usize;
            data.get(offset..offset.checked_add(u32_at(record, 12)? as usize)?)
        };

        let head = table(b"head").filter(|head| head.len() >= 54)?;
        let units_per_em = u16_at(head, 18).filter(|units| (16..=16384).contains(units))?;
        let long_offsets = match u16_at(head, 50)? { 0 => false, 1 => true, _ => return None };
        let hhea = table(b"hhea").filter(|hhea| hhea.len() >= 36)?;
        let maxp = table(b"maxp")?;
        if !matches!(u32_at(maxp, 0)?, 0x0000_5000 | 0x0001_0000) { return None; }
        let glyphs = u16_at(maxp, 4).filter(|&glyphs| glyphs != 0)?;

        let count = u16_at(hhea, 34)?;
        let metrics = table(b"hmtx")
            .filter(|_| count != 0)
            .and_then(|hmtx| array(hmtx, 0, count as usize, 4));

        let [ascent, descent, line_gap] = vertical_metrics(table(b"OS/2"), hhea);
        let glyf = table(b"loca")
            .and_then(|loca| glyf::Glyf::parse(loca, table(b"glyf")?, glyphs, long_offsets));
        Some(Self {
            units_per_em,
            ascent,
            descent,
            line_gap,
            measured: if metrics.is_some() { count.max(glyphs) } else { 0 },
            metrics: metrics.unwrap_or_default(),
            cmap: table(b"cmap").map(character_maps).unwrap_or_default(),
            kern: table(b"kern").map(kerning).unwrap_or_default(),
            cff: if glyf.is_none() { table(b"CFF ").and_then(cff::Cff::parse) } else { None },
            glyf,
        })
    }

    pub fn units_per_em(&self) -> f32 { self.units_per_em.into() }
    pub fn ascent_unscaled(&self) -> f32 { self.ascent.into() }
    pub fn descent_unscaled(&self) -> f32 { self.descent.into() }
    pub fn line_gap_unscaled(&self) -> f32 { self.line_gap.into() }

    /// Ascent to descent in font units, which is what a pixel size measures.
    pub fn height_unscaled(&self) -> f32 {
        self.ascent_unscaled() - self.descent_unscaled()
    }

    fn scale(&self, size: f32) -> f32 {
        size / self.height_unscaled()
    }

    /// The glyph for a character, or glyph zero.
    pub fn glyph_id(&self, character: char) -> GlyphId {
        let code = u32::from(character);
        GlyphId(self.cmap.iter().find_map(|map| lookup(map, code)).unwrap_or(0))
    }

    pub fn h_advance_unscaled(&self, id: GlyphId) -> f32 {
        if id.0 >= self.measured { return 0.0; }
        let index = usize::from(id.0).min(self.metrics.len() / 4 - 1);
        u16_at(self.metrics, index * 4).unwrap_or(0).into()
    }

    pub fn kern_unscaled(&self, first: GlyphId, second: GlyphId) -> f32 {
        self.kern.iter().find_map(|table| table.pair(first.0, second.0)).unwrap_or(0).into()
    }

    pub fn ascent(&self, size: f32) -> f32 {
        self.scale(size) * self.ascent_unscaled()
    }

    pub fn h_advance(&self, id: GlyphId, size: f32) -> f32 {
        self.scale(size) * self.h_advance_unscaled(id)
    }

    pub fn kern(&self, first: GlyphId, second: GlyphId, size: f32) -> f32 {
        self.scale(size) * self.kern_unscaled(first, second)
    }

    /// The glyph's curves, if it has any that enclose an area.
    pub fn outline(&self, id: GlyphId) -> Option<Outline> {
        let mut pen = Pen {
            curves: Vec::new(),
            last: point(0.0, 0.0),
            start: None,
            min: point(f32::MAX, f32::MAX),
            max: point(f32::MIN, f32::MIN),
        };
        match (&self.glyf, &self.cff) {
            (Some(glyf), _) => glyf.outline(id.0, &mut pen)?,
            (None, Some(cff)) => cff.outline(id.0, &mut pen)?,
            (None, None) => return None,
        }
        let bounds = pen.bounds()?;
        pen.close();
        Some(Outline { curves: pen.curves, bounds })
    }

    /// The glyph at `size` pixels from ascent to descent.
    pub fn raster(&self, id: GlyphId, size: f32) -> Option<Raster> {
        let outline = self.outline(id)?;
        let scale = self.scale(size);
        let [x_min, y_min, x_max, y_max] = outline.bounds.map(f32::from);
        let left = (x_min * scale + 0.0).floor() + 0.0;
        let top = (y_max * -scale + 0.0).floor() + 0.0;
        let right = (x_max * scale + 0.0).ceil() + 0.0;
        let bottom = (y_min * -scale + 0.0).ceil() + 0.0;
        Some(Raster { outline, scale, left, top, width: (right - left) as u32, height: (bottom - top) as u32 })
    }
}

/// Ascent, descent and line gap: `OS/2`'s typographic ones where the font asks for them,
/// otherwise `hhea`'s, with `OS/2`'s standing in for those left zero.
fn vertical_metrics(os2: Option<&[u8]>, hhea: &[u8]) -> [i16; 3] {
    let os2 = os2.filter(|os2| {
        let length = match u16_at(os2, 0) { Some(0) => 78, Some(1) => 86, Some(2..=4) => 96, Some(5) => 100, _ => return false };
        os2.len() >= length
    });
    let [mut ascent, mut descent, mut line_gap] = [4, 6, 8].map(|at| i16_at(hhea, at).unwrap_or(0));
    let Some(os2) = os2 else { return [ascent, descent, line_gap] };
    let value = |at| i16_at(os2, at).unwrap_or(0);
    let typographic = [value(68), value(70), value(72)];
    if u16_at(os2, 0) >= Some(4) && u16_at(os2, 62).unwrap_or(0) & 0x80 != 0 {
        return typographic;
    }
    if ascent == 0 || descent == 0 {
        line_gap = if typographic[0] != 0 || typographic[1] != 0 { typographic[2] } else { 0 };
    }
    if ascent == 0 {
        ascent = if typographic[0] != 0 { typographic[0] } else { value(74) };
    }
    if descent == 0 {
        descent = if typographic[1] != 0 { typographic[1] } else { value(76).wrapping_neg() };
    }
    [ascent, descent, line_gap]
}

/// The Unicode subtables of `cmap`. One which does not read ends the list.
fn character_maps(cmap: &[u8]) -> Vec<&[u8]> {
    let mut maps = Vec::new();
    let Some(records) = u16_at(cmap, 2).and_then(|count| array(cmap, 4, count.into(), 8)) else { return maps };
    for record in records.chunks_exact(8) {
        let platform = u16::from_be_bytes([record[0], record[1]]);
        let encoding = u16::from_be_bytes([record[2], record[3]]);
        let offset = u32::from_be_bytes([record[4], record[5], record[6], record[7]]);
        if platform > 4 { break; }
        let Some((map, format)) = cmap.get(offset as usize..).and_then(|map| Some((map, u16_at(map, 0)?))) else { break };
        if !readable(map, format) { break; }
        // Unicode, or Windows' Basic Multilingual Plane or full repertoire.
        if platform == 0 || platform == 3 && (encoding == 1 || encoding == 10 && matches!(format, 12 | 13)) {
            maps.push(map);
        }
    }
    maps
}

/// Whether a character map subtable holds what its header promises.
fn readable(map: &[u8], format: u16) -> bool {
    let entries = |at: usize, count: Option<usize>, size| count.and_then(|count| array(map, at, count, size)).is_some();
    let count16 = |at| u16_at(map, at).map(usize::from);
    let count32 = |at| u32_at(map, at).map(|count| count as usize);
    match format {
        0 => map.len() >= 262,
        2 => array(map, 6, 256, 2).is_some_and(|keys| {
            let headers = keys.chunks_exact(2).map(|key| u16::from_be_bytes([key[0], key[1]]) / 8).max().unwrap_or(0) + 1;
            entries(518, Some(headers.into()), 8)
        }),
        4 => count16(6).filter(|&twice| twice >= 2).is_some_and(|twice| entries(16, Some(twice / 2 * 4), 2)),
        6 => entries(10, count16(8), 2),
        8 => true,
        10 => entries(20, count32(16), 2),
        12 | 13 => entries(16, count32(12), 12),
        14 => entries(10, count32(6), 11),
        _ => false,
    }
}

/// What a subtable says about `code`; `None` leaves the question to the next subtable.
fn lookup(map: &[u8], code: u32) -> Option<u16> {
    match u16_at(map, 0)? {
        0 => {
            let glyph = u8_at(map, 6 + usize::try_from(code).ok().filter(|&code| code < 256)?)?;
            (glyph != 0).then_some(glyph.into())
        }
        2 => {
            let code = u16::try_from(code).ok()?;
            let low = code & 0xff;
            let index = if code < 0xff { 0 } else { usize::from(u16_at(map, 6 + usize::from(code >> 8) * 2)? / 8) };
            let header = 518 + index * 8;
            let first = u16_at(map, header)?;
            let end = first.checked_add(u16_at(map, header + 2)?)?;
            if low < first || low >= end { return None; }
            let at = header + 6 + usize::from(u16_at(map, header + 6)?) + usize::from(low - first) * 2;
            let glyph = u16_at(map, at).filter(|&glyph| glyph != 0)?;
            u16::try_from((i32::from(glyph) + i32::from(i16_at(map, header + 4)?)) % 65536).ok()
        }
        4 => {
            let code = u16::try_from(code).ok()?;
            let segments = usize::from(u16_at(map, 6)? / 2);
            let (ends, starts) = (14, 16 + segments * 2);
            let (deltas, offsets) = (starts + segments * 2, starts + segments * 4);
            let (mut start, mut end) = (0, segments);
            while end > start {
                let index = (start + end) / 2;
                if u16_at(map, ends + index * 2)? < code {
                    start = index + 1;
                    continue;
                }
                let first = u16_at(map, starts + index * 2)?;
                if first > code {
                    end = index;
                    continue;
                }
                let offset = u16_at(map, offsets + index * 2)?;
                let delta = u16_at(map, deltas + index * 2)?;
                if offset == 0 { return Some(code.wrapping_add(delta)); }
                if offset == 0xffff { return None; }
                let into = u16::try_from((u32::from(code) - u32::from(first)) * 2).ok()?;
                // The position is kept to sixteen bits.
                let at = ((offsets + index * 2) as u16).wrapping_add(into).wrapping_add(offset);
                let glyph = u16_at(map, at.into()).filter(|&glyph| glyph != 0)?;
                return u16::try_from((glyph as i16).wrapping_add(delta as i16)).ok();
            }
            None
        }
        6 => {
            let index = u16::try_from(code).ok()?.checked_sub(u16_at(map, 6)?)?;
            (index < u16_at(map, 8)?).then(|| u16_at(map, 10 + usize::from(index) * 2)).flatten()
        }
        10 => {
            let index = code.checked_sub(u32_at(map, 12)?)?;
            (index < u32_at(map, 16)?).then(|| u16_at(map, 20 + index as usize * 2)).flatten()
        }
        format @ (12 | 13) => {
            let groups = array(map, 16, u32_at(map, 12)? as usize, 12)?;
            let range = |group: &[u8]| Some((u32_at(group, 0)?, u32_at(group, 4)?, u32_at(group, 8)?));
            if format == 13 {
                let (_, _, glyph) = groups.chunks_exact(12).filter_map(range).find(|&(first, last, _)| code >= first && code <= last)?;
                return u16::try_from(glyph).ok();
            }
            let group = search(groups, 12, |group| match range(group) {
                Some((first, _, _)) if first > code => std::cmp::Ordering::Greater,
                Some((_, last, _)) if last < code => std::cmp::Ordering::Less,
                _ => std::cmp::Ordering::Equal,
            })?;
            let (first, _, glyph) = range(group)?;
            u16::try_from(glyph.checked_add(code)?.checked_sub(first)?).ok()
        }
        _ => None,
    }
}

/// The horizontal pair tables of `kern`, in the OpenType or the Apple layout.
fn kerning(kern: &[u8]) -> Vec<Kern<'_>> {
    let mut tables = Vec::new();
    let apple = u16_at(kern, 0) != Some(0);
    let count = if apple { u32_at(kern, 4) } else { u16_at(kern, 2).map(u32::from) };
    let Some(count) = count else { return tables };
    let mut at = if apple { 8 } else { 4 };
    for _ in 0..count {
        if at >= kern.len() { break; }
        let header = if apple { 8 } else { 6 };
        let (length, format, horizontal) = if apple {
            let (Some(length), Some(coverage), Some(format)) = (u32_at(kern, at), u8_at(kern, at + 4), u8_at(kern, at + 5)) else { break };
            if format > 3 { break; }
            (length as usize, format, coverage & 0xa0 == 0)
        } else {
            let (Some(length), Some(format), Some(coverage)) = (u16_at(kern, at + 2), u8_at(kern, at + 4), u8_at(kern, at + 5)) else { break };
            if format != 0 && format != 2 { break; }
            (usize::from(length), format, coverage & 1 != 0)
        };
        // A lone OpenType table may be longer than its sixteen-bit length can say.
        let data = if !apple && count == 1 {
            kern.get(at + header..)
        } else {
            length.checked_sub(header).and_then(|length| array(kern, at + header, length, 1))
        };
        let Some(data) = data else { break };
        if format == 0 && u16_at(data, 0).and_then(|pairs| array(data, 8, pairs.into(), 6)).is_none() { break; }
        at += header + data.len();
        // Format 1 is a state machine, which kerning pairs cannot express.
        if horizontal && format != 1 {
            tables.push(Kern { format, header, data });
        }
    }
    tables
}

impl Kern<'_> {
    fn pair(&self, left: u16, right: u16) -> Option<i16> {
        let data = self.data;
        match self.format {
            0 => {
                let needle = u32::from(left) << 16 | u32::from(right);
                let pairs = array(data, 8, u16_at(data, 0)?.into(), 6)?;
                let pair = search(pairs, 6, |pair| u32_at(pair, 0).unwrap_or(0).cmp(&needle))?;
                i16_at(pair, 4)
            }
            2 => {
                let offset = |at| usize::from(u16_at(data, at)?).checked_sub(self.header);
                let (lefts, rights, values) = (offset(2)?, offset(4)?, offset(6)?);
                let class = |glyph: u16, at: usize| {
                    let index = glyph.checked_sub(u16_at(data, at)?)?;
                    let classes = array(data, at + 4, u16_at(data, at + 2)?.into(), 2)?;
                    u16_at(classes, usize::from(index) * 2)
                };
                let left = usize::from(class(left, lefts).unwrap_or(0));
                if left < values { return None; }
                let index = left + usize::from(class(right, rights).unwrap_or(0));
                i16_at(data, index.checked_sub(self.header)?)
            }
            _ => {
                let glyphs = usize::from(u16_at(data, 0)?);
                let [value_count, left_count, right_count] = bytes(data, 2)?;
                let values = array(data, 6, value_count.into(), 2)?;
                let lefts = array(data, 6 + values.len(), glyphs, 1)?;
                let rights = array(data, 6 + values.len() + glyphs, glyphs, 1)?;
                let indices = array(data, 6 + values.len() + glyphs * 2, usize::from(left_count) * usize::from(right_count), 1)?;
                let left = u8_at(lefts, left.into())?;
                let right = u8_at(rights, right.into())?;
                if left > left_count || right > right_count { return None; }
                let index = u8_at(indices, usize::from(left) * usize::from(right_count) + usize::from(right))?;
                i16_at(values, usize::from(index) * 2)
            }
        }
    }
}
