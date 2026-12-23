//! Compact Font Format outlines, including CID-keyed fonts as CJK collections use.

use ab_glyph_rasterizer::point;

use crate::{Pen, array, i16_at, u8_at, u16_at, u32_at};

/// How deeply subroutines may call each other, and how many operators one glyph may run.
const DEPTH: u8 = 10;
const OPERATORS: u32 = 1 << 20;
const OPERANDS: usize = 48;

/// Items found by their offsets, each counted from one.
#[derive(Clone, Copy, Default)]
struct Index<'a> {
    offsets: &'a [u8],
    size: u8,
    data: &'a [u8],
}

impl<'a> Index<'a> {
    fn parse(table: &'a [u8], at: &mut usize) -> Option<Self> {
        let count = usize::from(u16_at(table, *at)?);
        *at += 2;
        if count == 0 { return Some(Self::default()); }
        let size = u8_at(table, *at).filter(|size| (1..=4).contains(size))?;
        let offsets = array(table, *at + 1, count + 1, size.into())?;
        *at += 1 + offsets.len();
        let mut index = Self { offsets, size, data: &[] };
        let Some(length) = index.offset(count) else { return Some(Self::default()) };
        index.data = array(table, *at, length, 1)?;
        *at += length;
        Some(index)
    }

    fn offset(&self, index: usize) -> Option<usize> {
        let size = usize::from(self.size);
        let bytes = array(self.offsets, index.checked_mul(size)?, 1, size)?;
        bytes.iter().fold(0, |offset, &byte| offset << 8 | usize::from(byte)).checked_sub(1)
    }

    fn count(&self) -> usize {
        if self.size == 0 { 0 } else { (self.offsets.len() / usize::from(self.size)).saturating_sub(1) }
    }

    fn get(&self, index: usize) -> Option<&'a [u8]> {
        self.data.get(self.offset(index)?..self.offset(index.checked_add(1)?)?)
    }
}

fn number(data: &[u8], at: &mut usize) -> Option<i32> {
    let first = u8_at(data, *at)?;
    *at += 1;
    Some(match first {
        28 => {
            *at += 2;
            i16_at(data, *at - 2)?.into()
        }
        29 => {
            *at += 4;
            u32_at(data, *at - 4)? as i32
        }
        // A real number ends at its first nibble of ones. None of those read here is one, so
        // it stands for an offset that cannot be.
        30 => {
            loop {
                let byte = u8_at(data, *at)?;
                *at += 1;
                if byte >> 4 == 0xf || byte & 0xf == 0xf { break; }
            }
            i32::MIN
        }
        32..=246 => i32::from(first) - 139,
        247..=250 => {
            *at += 1;
            (i32::from(first) - 247) * 256 + i32::from(u8_at(data, *at - 1)?) + 108
        }
        251..=254 => {
            *at += 1;
            -(i32::from(first) - 251) * 256 - i32::from(u8_at(data, *at - 1)?) - 108
        }
        _ => return None,
    })
}

/// Calls `entry` with each operator of a dictionary and the operands before it, if they read.
fn dictionary(data: &[u8], mut entry: impl FnMut(u16, Option<&[i32]>)) {
    let mut at = 0;
    loop {
        let mut operands = [0; OPERANDS];
        let (mut count, mut read) = (0, true);
        let operator = loop {
            let Some(byte) = u8_at(data, at) else { return };
            if matches!(byte, 0..=27 | 31 | 255) {
                at += 1;
                if byte != 12 { break u16::from(byte); }
                let Some(second) = u8_at(data, at) else { return };
                at += 1;
                break 1200 + u16::from(second);
            }
            match number(data, &mut at) {
                Some(value) if count < OPERANDS => {
                    operands[count] = value;
                    count += 1;
                }
                Some(_) => {}
                None => read = false,
            }
        };
        entry(operator, read.then_some(&operands[..count]));
    }
}

fn offset(operands: Option<&[i32]>) -> Option<usize> {
    match operands? {
        &[offset] => usize::try_from(offset).ok(),
        _ => None,
    }
}

/// A private dictionary's place, given as its length and offset.
fn range(operands: Option<&[i32]>) -> Option<std::ops::Range<usize>> {
    match operands? {
        &[length, start] => {
            let (length, start) = (usize::try_from(length).ok()?, usize::try_from(start).ok()?);
            Some(start..start.checked_add(length)?)
        }
        _ => None,
    }
}

/// The subroutines of the private dictionary at `private`, which counts them from its start.
fn private_subroutines(table: &[u8], private: std::ops::Range<usize>) -> Option<Option<Index<'_>>> {
    let mut at = None;
    dictionary(table.get(private.clone())?, |operator, operands| {
        if operator == 19 { at = offset(operands); }
    });
    let Some(at) = at.and_then(|at| private.start.checked_add(at)) else { return Some(None) };
    table.get(at..)?;
    Index::parse(table, &mut { at }).map(Some)
}

enum Kind<'a> {
    Simple { subroutines: Index<'a> },
    /// A CID-keyed font chooses a private dictionary, and so subroutines, for each glyph.
    Keyed { fonts: Index<'a>, select: &'a [u8], format: u8 },
}

pub(crate) struct Cff<'a> {
    table: &'a [u8],
    global: Index<'a>,
    glyphs: Index<'a>,
    charset: Charset<'a>,
    kind: Kind<'a>,
}

#[derive(Clone, Copy)]
enum Charset<'a> {
    IsoAdobe,
    Expert,
    Listed(&'a [u8]),
    /// Runs of names, with a one- or two-byte count of those after the first.
    Ranges(&'a [u8], usize),
}

impl<'a> Charset<'a> {
    fn parse(table: &'a [u8], at: usize, glyphs: u16) -> Option<Self> {
        let format = u8_at(table, at)?;
        let data = table.get(at + 1..)?;
        match format {
            0 => Some(Self::Listed(array(data, 0, usize::from(glyphs) - 1, 2)?)),
            1 | 2 => {
                let size = usize::from(format) + 2;
                let (mut left, mut count) = (glyphs - 1, 0);
                while left > 0 {
                    let after = if format == 1 {
                        u16::from(u8_at(data, count * size + 2)?)
                    } else {
                        u16_at(data, count * size + 2)?
                    };
                    left = left.checked_sub(after.checked_add(1)?)?;
                    count += 1;
                }
                Some(Self::Ranges(array(data, 0, count, size)?, size))
            }
            _ => None,
        }
    }

    /// The glyph whose name is the standard string `sid`.
    fn glyph(&self, sid: u16) -> Option<u16> {
        match *self {
            _ if sid == 0 => Some(0),
            Self::IsoAdobe | Self::Expert => None,
            Self::Listed(names) => names
                .chunks_exact(2)
                .position(|name| name == sid.to_be_bytes())
                .map(|index| index as u16 + 1),
            Self::Ranges(ranges, size) => {
                let mut glyph = 1u16;
                for range in ranges.chunks_exact(size) {
                    let first = u16_at(range, 0)?;
                    let after = if size == 3 { u16::from(range[2]) } else { u16_at(range, 2)? };
                    if first <= sid && u32::from(sid) <= u32::from(first) + u32::from(after) {
                        return Some(glyph.wrapping_add(sid - first));
                    }
                    glyph = glyph.wrapping_add(after).wrapping_add(1);
                }
                None
            }
        }
    }
}

/// Whether the encoding at `at` reads. Ink maps characters with `cmap`, but a font whose
/// encoding is damaged has no outlines.
fn encoding_reads(table: &[u8], at: usize) -> Option<()> {
    let format = u8_at(table, at)?;
    let count = usize::from(u8_at(table, at + 1)?);
    let size = match format & 0x7f { 0 => 1, 1 => 2, _ => return None };
    // The format 1 ranges are two bytes each.
    let ranges = array(table, at + 2, count, size)?;
    if format & 0x80 != 0 {
        let after = at + 2 + ranges.len();
        array(table, after + 1, u8_at(table, after)?.into(), 3)?;
    }
    Some(())
}

impl<'a> Cff<'a> {
    pub(crate) fn parse(table: &'a [u8]) -> Option<Self> {
        if u8_at(table, 0)? != 1 { return None; }
        let mut at = usize::from(u8_at(table, 2)?).max(4);
        u8_at(table, 3)?;
        Index::parse(table, &mut at)?;

        let (mut charset, mut encoding, mut glyphs, mut private) = (None, None, Some(0), None);
        let (mut keyed, mut fonts, mut select) = (false, None, None);
        dictionary(Index::parse(table, &mut at)?.get(0)?, |operator, operands| match operator {
            15 => charset = offset(operands),
            16 => encoding = offset(operands),
            17 => glyphs = glyphs.and(offset(operands)),
            18 => private = range(operands),
            1230 => keyed = true,
            1236 => fonts = offset(operands),
            1237 => select = offset(operands),
            _ => {}
        });
        let glyphs = glyphs.filter(|&at| at != 0)?;
        // The string index.
        Index::parse(table, &mut at)?;
        let global = Index::parse(table, &mut at)?;
        table.get(glyphs..)?;
        let glyphs = Index::parse(table, &mut { glyphs })?;
        let count = u16::try_from(glyphs.count()).ok().filter(|&count| count != 0)?;
        let charset_at = charset;
        let charset = match charset {
            None | Some(0) => Charset::IsoAdobe,
            Some(1 | 2) => Charset::Expert,
            Some(at) => Charset::parse(table, at, count)?,
        };
        let kind = if keyed {
            let (Some(fonts), Some(select), Some(3..)) = (fonts, select, charset_at) else { return None };
            table.get(fonts..)?;
            let fonts = Index::parse(table, &mut { fonts })?;
            let format = u8_at(table, select)?;
            let select = table.get(select + 1..)?;
            let select = match format {
                0 => array(select, 0, count.into(), 1)?,
                3 => select,
                _ => return None,
            };
            Kind::Keyed { fonts, select, format }
        } else {
            if let Some(at @ 2..) = encoding {
                encoding_reads(table, at)?;
            }
            let subroutines = match private {
                Some(private) => private_subroutines(table, private)?.unwrap_or_default(),
                None => Index::default(),
            };
            Kind::Simple { subroutines }
        };
        Some(Self { table, global, glyphs, charset, kind })
    }

    /// The local subroutines of a glyph in a CID-keyed font.
    fn keyed_subroutines(&self, glyph: u16) -> Option<Index<'a>> {
        let Kind::Keyed { fonts, select, format } = self.kind else { return None };
        let font = if format == 0 {
            u8_at(select, glyph.into())?
        } else {
            // Ranges of glyphs, each with its font, and then the glyph after the last.
            let ranges = usize::from(u16_at(select, 0)?);
            if ranges == 0 || ranges == usize::from(u16::MAX) { return None; }
            let mut found = None;
            for range in 0..ranges {
                let at = 2 + range * 3;
                let font = u8_at(select, at + 2)?;
                if (u16_at(select, at)?..u16_at(select, at + 3)?).contains(&glyph) {
                    found = Some(font);
                    break;
                }
            }
            found?
        };
        let mut private = None;
        let mut seen = false;
        dictionary(fonts.get(font.into())?, |operator, operands| {
            if operator == 18 && !seen {
                seen = true;
                private = range(operands);
            }
        });
        private_subroutines(self.table, private?)?
    }

    pub(crate) fn outline(&self, id: u16, pen: &mut Pen) -> Option<()> {
        let mut machine = Machine {
            cff: self,
            pen,
            glyph: id,
            local: match self.kind {
                Kind::Simple { subroutines } => Some(subroutines),
                Kind::Keyed { .. } => None,
            },
            stack: [0.0; OPERANDS],
            length: 0,
            x: 0.0,
            y: 0.0,
            stems: 0,
            width: false,
            moved: false,
            open: false,
            ended: false,
            composed: false,
            budget: OPERATORS,
        };
        machine.run(self.glyphs.get(id.into())?, 0)?;
        machine.ended.then_some(())
    }
}

/// Runs a glyph's Type 2 charstring.
struct Machine<'a, 'p> {
    cff: &'p Cff<'a>,
    pen: &'p mut Pen,
    glyph: u16,
    local: Option<Index<'a>>,
    stack: [f32; OPERANDS],
    length: usize,
    x: f32,
    y: f32,
    stems: u32,
    /// Whether the advance width, an optional first operand, has been passed.
    width: bool,
    moved: bool,
    open: bool,
    ended: bool,
    /// Whether the glyph is composed of two others, the standard encoding accented characters.
    composed: bool,
    budget: u32,
}

impl<'a> Machine<'a, '_> {
    fn push(&mut self, value: f32) -> Option<()> {
        *self.stack.get_mut(self.length)? = value;
        self.length += 1;
        Some(())
    }

    fn pop(&mut self) -> Option<f32> {
        self.length = self.length.checked_sub(1)?;
        Some(self.stack[self.length])
    }

    fn line(&mut self, dx: f32, dy: f32) {
        self.x += dx;
        self.y += dy;
        self.pen.line_to(point(self.x, self.y));
    }

    fn curve(&mut self, [a, b, c, d, e, f]: [f32; 6]) {
        let (x1, y1) = (self.x + a, self.y + b);
        let (x2, y2) = (x1 + c, y1 + d);
        (self.x, self.y) = (x2 + e, y2 + f);
        self.pen.cubic_to(point(x1, y1), point(x2, y2), point(self.x, self.y));
    }

    /// Moves to start a contour. An extra first operand is the width.
    fn move_to(&mut self, arguments: usize) -> Option<usize> {
        let first = usize::from(self.length == arguments + 1);
        self.width |= first == 1;
        if self.length != first + arguments { return None; }
        if self.open { self.pen.close(); }
        (self.open, self.moved) = (true, true);
        Some(first)
    }

    fn moved_to(&mut self) {
        self.pen.move_to(point(self.x, self.y));
    }

    fn stem(&mut self) {
        let mut operands = self.length;
        if operands % 2 == 1 && !self.width {
            self.width = true;
            operands -= 1;
        }
        self.stems += operands as u32 / 2;
    }

    fn subroutine(&mut self, index: Index<'a>, depth: u8) -> Option<()> {
        let number = self.pop()?;
        if depth == DEPTH || !(number > -40000.0 && number < 70000.0) { return None; }
        let bias = match index.count() { ..1240 => 107, ..33900 => 1131, _ => 32768 };
        let subroutine = usize::try_from(number as i32 + bias).ok()?;
        self.run(index.get(subroutine)?, depth + 1)
    }

    /// Draws the glyph named by a code of the standard encoding.
    fn part(&self, code: f32) -> Option<&'a [u8]> {
        let code = Some(code).filter(|&code| code > -1.0 && code < 256.0)? as u8;
        let sid = standard_string(code);
        let glyph = match self.cff.charset {
            Charset::IsoAdobe => (code <= 228).then_some(sid)?,
            charset => charset.glyph(sid)?,
        };
        self.cff.glyphs.get(glyph.into())
    }

    fn run(&mut self, code: &[u8], depth: u8) -> Option<()> {
        let mut at = 0;
        while at < code.len() {
            self.budget = self.budget.checked_sub(1)?;
            let operator = code[at];
            at += 1;
            // Operands come first, as most of a charstring is them.
            let operand = match operator {
                28 => {
                    at += 2;
                    Some(i16_at(code, at - 2)?.into())
                }
                32..=246 => Some(f32::from(i16::from(operator) - 139)),
                247..=254 => {
                    let second = i16::from(u8_at(code, at)?);
                    at += 1;
                    Some(f32::from(if operator <= 250 {
                        (i16::from(operator) - 247) * 256 + second + 108
                    } else {
                        -(i16::from(operator) - 251) * 256 - second - 108
                    }))
                }
                255 => {
                    at += 4;
                    Some(u32_at(code, at - 4)? as i32 as f32 / 65536.0)
                }
                _ => None,
            };
            if let Some(value) = operand {
                self.push(value)?;
                continue;
            }
            let length = self.length;
            let s = self.stack;
            match operator {
                // Stem hints.
                1 | 3 | 18 | 23 => self.stem(),
                19 | 20 => {
                    self.stem();
                    at += (self.stems as usize + 7) / 8;
                }
                4 => {
                    let first = self.move_to(1)?;
                    self.y += s[first];
                    self.moved_to();
                }
                22 => {
                    let first = self.move_to(1)?;
                    self.x += s[first];
                    self.moved_to();
                }
                21 => {
                    let first = self.move_to(2)?;
                    self.x += s[first];
                    self.y += s[first + 1];
                    self.moved_to();
                }
                // Lines.
                5 => {
                    if !self.moved || length % 2 != 0 { return None; }
                    for pair in s[..length].chunks_exact(2) { self.line(pair[0], pair[1]); }
                }
                // Alternately horizontal and vertical lines.
                6 | 7 => {
                    if !self.moved || length == 0 { return None; }
                    for (index, &step) in s[..length].iter().enumerate() {
                        if (index % 2 == 0) == (operator == 6) {
                            self.x += step;
                        } else {
                            self.y += step;
                        }
                        self.pen.line_to(point(self.x, self.y));
                    }
                }
                // Curves, curves then a line, and lines then a curve.
                8 | 24 | 25 => {
                    let (lines, curves) = match operator {
                        8 if length % 6 == 0 => (0, length),
                        24 if length >= 8 && length % 6 == 2 => (0, length - 2),
                        25 if length >= 8 && length % 2 == 0 => (length - 6, length),
                        _ => return None,
                    };
                    if !self.moved { return None; }
                    for pair in s[..lines].chunks_exact(2) { self.line(pair[0], pair[1]); }
                    for six in s[lines..curves].chunks_exact(6) { self.curve(six.try_into().ok()?); }
                    if operator == 24 { self.line(s[curves], s[curves + 1]); }
                }
                // Curves that start and end vertically or horizontally.
                26 | 27 => {
                    let first = length % 2;
                    if !self.moved || (length - first) % 4 != 0 { return None; }
                    if first == 1 {
                        if operator == 26 { self.x += s[0]; } else { self.y += s[0]; }
                    }
                    for four in s[first..length].chunks_exact(4) {
                        let &[a, b, c, d] = four else { return None };
                        // The unchanged coordinate is kept exactly by adding zero.
                        self.curve(if operator == 26 { [0.0, a, b, c, 0.0, d] } else { [a, 0.0, b, c, d, 0.0] });
                    }
                }
                // Curves that turn from vertical to horizontal and back.
                30 | 31 => {
                    if !self.moved || length < 4 { return None; }
                    let mut horizontal = operator == 31;
                    let mut index = 0;
                    while index < length {
                        let &[a, b, c, d] = s[..length].get(index..index + 4)? else { return None };
                        index += 4;
                        let mut last = 0.0;
                        if length - index == 1 {
                            last = s[index];
                            index += 1;
                        }
                        self.curve(if horizontal { [a, 0.0, b, c, last, d] } else { [0.0, a, b, c, d, last] });
                        horizontal = !horizontal;
                    }
                }
                // Flex: two curves drawn as hinted flattening would.
                12 => {
                    let flex = u8_at(code, at)?;
                    at += 1;
                    let arguments = match flex { 34 => 7, 35 => 13, 36 => 9, 37 => 11, _ => return None };
                    if !self.moved || length != arguments { return None; }
                    let (x, y) = (self.x, self.y);
                    let [first, second] = match flex {
                        34 => [[s[0], 0.0, s[1], s[2], s[3], 0.0], [s[4], 0.0, s[5], 0.0, s[6], 0.0]],
                        35 => [[s[0], s[1], s[2], s[3], s[4], s[5]], [s[6], s[7], s[8], s[9], s[10], s[11]]],
                        36 => [[s[0], s[1], s[2], s[3], s[4], 0.0], [s[5], 0.0, s[6], s[7], s[8], 0.0]],
                        _ => [[s[0], s[1], s[2], s[3], s[4], s[5]], [s[6], s[7], s[8], s[9], 0.0, 0.0]],
                    };
                    self.curve(first);
                    let control = (self.x + second[0], self.y + second[1]);
                    let other = (control.0 + second[2], control.1 + second[3]);
                    let to = match flex {
                        // These end level with where they started.
                        34 | 36 => (other.0 + second[4], y),
                        35 => (other.0 + second[4], other.1 + second[5]),
                        _ if (other.0 - x).abs() > (other.1 - y).abs() => (other.0 + s[10], y),
                        _ => (x, other.1 + s[10]),
                    };
                    let control2 = if flex == 34 { (other.0, y) } else { other };
                    (self.x, self.y) = to;
                    self.pen.cubic_to(point(control.0, control.1), point(control2.0, control2.1), point(to.0, to.1));
                }
                10 => {
                    if self.local.is_none() {
                        self.local = self.cff.keyed_subroutines(self.glyph);
                    }
                    self.subroutine(self.local?, depth)?;
                }
                29 => self.subroutine(self.cff.global, depth)?,
                11 => return Some(()),
                14 => {
                    if length == 4 || (!self.width && length == 5) {
                        let accent = self.pop()?;
                        let base = self.pop()?;
                        let dy = self.pop()?;
                        let dx = self.pop()?;
                        if !self.width && self.length > 0 {
                            self.pop()?;
                            self.width = true;
                        }
                        self.composed = true;
                        if depth == DEPTH { return None; }
                        let base = self.part(base)?;
                        let accent = self.part(accent);
                        self.run(base, depth + 1)?;
                        (self.x, self.y) = (dx, dy);
                        self.run(accent?, depth + 1)?;
                    } else if length == 1 && !self.width {
                        self.length = 0;
                        self.width = true;
                    }
                    if self.open {
                        self.open = false;
                        self.pen.close();
                    }
                    if at < code.len() { return None; }
                    self.ended = true;
                    return Some(());
                }
                _ => return None,
            }
            match operator {
                // A subroutine may have ended the glyph.
                10 | 29 => {
                    if self.ended && !self.composed {
                        return (at >= code.len()).then_some(());
                    }
                }
                _ => self.length = 0,
            }
        }
        Some(())
    }
}

/// The standard string that the standard encoding gives a code.
fn standard_string(code: u8) -> u16 {
    // The encoding's runs of consecutive names, and the names outside them.
    const HIGH: [u8; 96] = [
        0, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110,
        0, 111, 112, 113, 114, 0, 115, 116, 117, 118, 119, 120, 121, 122, 0, 123,
        0, 124, 125, 126, 127, 128, 129, 130, 131, 0, 132, 133, 0, 134, 135, 136,
        137, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 138, 0, 139, 0, 0, 0, 0, 140, 141, 142, 143, 0, 0, 0, 0,
        0, 144, 0, 0, 0, 145, 0, 0, 146, 147, 148, 149, 0, 0, 0, 0,
    ];
    match code {
        32..=126 => u16::from(code) - 31,
        160.. => HIGH[usize::from(code) - 160].into(),
        _ => 0,
    }
}
