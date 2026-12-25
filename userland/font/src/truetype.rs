#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrueTypeError {
    Truncated,
    MissingTable,
    BadFormat,
    NoCharacterMap,
    TooDeep,
}

pub trait Outline {
    fn move_to(&mut self, x: f32, y: f32);
    fn line_to(&mut self, x: f32, y: f32);
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32);
    fn close(&mut self);
}

#[derive(Clone, Copy, Debug)]
struct Span {
    start: usize,
    end: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CharacterMap {
    Segments(usize),
    Groups(usize),
}

#[derive(Clone, Copy)]
pub struct TrueType<'a> {
    data: &'a [u8],
    glyf: Span,
    loca: Span,
    hmtx: Span,
    long_offsets: bool,
    glyphs: u16,
    metrics: u16,
    units_per_em: u16,
    ascender: i16,
    descender: i16,
    line_gap: i16,
    map: CharacterMap,
}

const COMPOSITE_DEPTH: usize = 8;
const ON_CURVE: u8 = 1;
const X_SHORT: u8 = 2;
const Y_SHORT: u8 = 4;
const REPEAT: u8 = 8;
const X_SAME_OR_POSITIVE: u8 = 16;
const Y_SAME_OR_POSITIVE: u8 = 32;
const ARGS_ARE_WORDS: u16 = 1;
const ARGS_ARE_OFFSETS: u16 = 2;
const HAS_SCALE: u16 = 8;
const MORE_COMPONENTS: u16 = 0x20;
const HAS_XY_SCALE: u16 = 0x40;
const HAS_MATRIX: u16 = 0x80;
const F2DOT14: f32 = 16384.0;

fn u8_at(data: &[u8], at: usize) -> Result<u8, TrueTypeError> {
    data.get(at).copied().ok_or(TrueTypeError::Truncated)
}

fn u16_at(data: &[u8], at: usize) -> Result<u16, TrueTypeError> {
    let b = data
        .get(at..at.checked_add(2).ok_or(TrueTypeError::Truncated)?)
        .ok_or(TrueTypeError::Truncated)?;
    Ok(u16::from_be_bytes([b[0], b[1]]))
}

fn i16_at(data: &[u8], at: usize) -> Result<i16, TrueTypeError> {
    u16_at(data, at).map(|v| v as i16)
}

fn u32_at(data: &[u8], at: usize) -> Result<u32, TrueTypeError> {
    let b = data
        .get(at..at.checked_add(4).ok_or(TrueTypeError::Truncated)?)
        .ok_or(TrueTypeError::Truncated)?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn table(data: &[u8], tag: &[u8; 4]) -> Result<Span, TrueTypeError> {
    let count = usize::from(u16_at(data, 4)?);
    for i in 0..count {
        let record = 12 + 16 * i;
        if data.get(record..record + 4).ok_or(TrueTypeError::Truncated)? == tag {
            let start = u32_at(data, record + 8)? as usize;
            let end = start
                .checked_add(u32_at(data, record + 12)? as usize)
                .ok_or(TrueTypeError::Truncated)?;
            if end > data.len() {
                return Err(TrueTypeError::Truncated);
            }
            return Ok(Span { start, end });
        }
    }
    Err(TrueTypeError::MissingTable)
}

fn character_map(data: &[u8]) -> Result<CharacterMap, TrueTypeError> {
    let cmap = table(data, b"cmap")?;
    let count = usize::from(u16_at(data, cmap.start + 2)?);
    let mut segments = None;
    for i in 0..count {
        let record = cmap.start + 4 + 8 * i;
        let (platform, encoding) = (u16_at(data, record)?, u16_at(data, record + 2)?);
        let at = cmap.start + u32_at(data, record + 4)? as usize;
        let format = u16_at(data, at)?;
        match (platform, encoding, format) {
            (0, _, 12) | (3, 10, 12) => return Ok(CharacterMap::Groups(at)),
            (0, _, 4) | (3, 1, 4) => segments = Some(CharacterMap::Segments(at)),
            _ => {}
        }
    }
    segments.ok_or(TrueTypeError::NoCharacterMap)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Point {
    x: f32,
    y: f32,
    on: bool,
}

fn middle(a: Point, b: Point) -> Point {
    Point {
        x: (a.x + b.x) / 2.0,
        y: (a.y + b.y) / 2.0,
        on: true,
    }
}

#[derive(Clone, Copy)]
struct Points<'a> {
    data: &'a [u8],
    flags: usize,
    xs: usize,
    ys: usize,
    flag: u8,
    repeat: u8,
    x: i32,
    y: i32,
}

impl Points<'_> {
    fn next(&mut self) -> Result<Point, TrueTypeError> {
        if self.repeat == 0 {
            self.flag = u8_at(self.data, self.flags)?;
            self.flags += 1;
            if self.flag & REPEAT != 0 {
                self.repeat = u8_at(self.data, self.flags)?;
                self.flags += 1;
            }
        } else {
            self.repeat -= 1;
        }
        let flag = self.flag;
        self.x += delta(self.data, &mut self.xs, flag, X_SHORT, X_SAME_OR_POSITIVE)?;
        self.y += delta(self.data, &mut self.ys, flag, Y_SHORT, Y_SAME_OR_POSITIVE)?;
        Ok(Point {
            x: self.x as f32,
            y: self.y as f32,
            on: flag & ON_CURVE != 0,
        })
    }
}

fn delta(data: &[u8], at: &mut usize, flag: u8, short: u8, same: u8) -> Result<i32, TrueTypeError> {
    match (flag & short != 0, flag & same != 0) {
        (true, positive) => {
            let v = i32::from(u8_at(data, *at)?);
            *at += 1;
            Ok(if positive { v } else { -v })
        }
        (false, true) => Ok(0),
        (false, false) => {
            let v = i32::from(i16_at(data, *at)?);
            *at += 2;
            Ok(v)
        }
    }
}

fn skip_coordinates(data: &[u8], flags: usize, count: usize) -> Result<(usize, usize), TrueTypeError> {
    let (mut at, mut seen, mut x_bytes) = (flags, 0usize, 0usize);
    while seen < count {
        let flag = u8_at(data, at)?;
        at += 1;
        let times = match flag & REPEAT != 0 {
            true => {
                let r = usize::from(u8_at(data, at)?) + 1;
                at += 1;
                r
            }
            false => 1,
        };
        let size = match (flag & X_SHORT != 0, flag & X_SAME_OR_POSITIVE != 0) {
            (true, _) => 1,
            (false, true) => 0,
            (false, false) => 2,
        };
        x_bytes += size * times;
        seen += times;
    }
    Ok((at, at + x_bytes))
}

struct Transformed<'s> {
    sink: &'s mut dyn Outline,
    matrix: [f32; 6],
}

impl Transformed<'_> {
    fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let m = self.matrix;
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }
}

impl Outline for Transformed<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.apply(x, y);
        self.sink.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.apply(x, y);
        self.sink.line_to(x, y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (cx, cy) = self.apply(cx, cy);
        let (x, y) = self.apply(x, y);
        self.sink.quad_to(cx, cy, x, y);
    }

    fn close(&mut self) {
        self.sink.close();
    }
}

impl<'a> TrueType<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, TrueTypeError> {
        let head = table(data, b"head")?;
        let hhea = table(data, b"hhea")?;
        let maxp = table(data, b"maxp")?;
        let units_per_em = u16_at(data, head.start + 18)?;
        if units_per_em == 0 {
            return Err(TrueTypeError::BadFormat);
        }
        let face = Self {
            data,
            glyf: table(data, b"glyf")?,
            loca: table(data, b"loca")?,
            hmtx: table(data, b"hmtx")?,
            long_offsets: i16_at(data, head.start + 50)? != 0,
            glyphs: u16_at(data, maxp.start + 4)?,
            metrics: u16_at(data, hhea.start + 34)?,
            units_per_em,
            ascender: i16_at(data, hhea.start + 4)?,
            descender: i16_at(data, hhea.start + 6)?,
            line_gap: i16_at(data, hhea.start + 8)?,
            map: character_map(data)?,
        };
        if face.metrics == 0 || face.metrics > face.glyphs {
            return Err(TrueTypeError::BadFormat);
        }
        Ok(face)
    }

    pub const fn units_per_em(&self) -> u16 {
        self.units_per_em
    }

    pub const fn ascender(&self) -> i16 {
        self.ascender
    }

    pub const fn descender(&self) -> i16 {
        self.descender
    }

    pub const fn line_gap(&self) -> i16 {
        self.line_gap
    }

    pub const fn glyph_count(&self) -> u16 {
        self.glyphs
    }

    pub fn glyph_index(&self, c: char) -> Option<u16> {
        let code = u32::from(c);
        let found = match self.map {
            CharacterMap::Groups(at) => self.lookup_groups(at, code),
            CharacterMap::Segments(at) => u16::try_from(code).ok().and_then(|c| self.lookup_segments(at, c)),
        };
        found.filter(|&g| g != 0 && g < self.glyphs)
    }

    fn lookup_groups(&self, at: usize, code: u32) -> Option<u16> {
        let count = u32_at(self.data, at + 12).ok()? as usize;
        let (mut low, mut high) = (0usize, count);
        while low < high {
            let mid = (low + high) / 2;
            let group = at + 16 + 12 * mid;
            let (start, end) = (u32_at(self.data, group).ok()?, u32_at(self.data, group + 4).ok()?);
            if code < start {
                high = mid;
            } else if code > end {
                low = mid + 1;
            } else {
                let glyph = u32_at(self.data, group + 8).ok()?.checked_add(code - start)?;
                return u16::try_from(glyph).ok();
            }
        }
        None
    }

    fn lookup_segments(&self, at: usize, code: u16) -> Option<u16> {
        let data = self.data;
        let segments = usize::from(u16_at(data, at + 6).ok()? / 2);
        let ends = at + 14;
        let starts = ends + 2 * segments + 2;
        let deltas = starts + 2 * segments;
        let ranges = deltas + 2 * segments;
        let (mut low, mut high) = (0usize, segments);
        while low < high {
            let mid = (low + high) / 2;
            if u16_at(data, ends + 2 * mid).ok()? < code {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        let i = low;
        if i >= segments || u16_at(data, starts + 2 * i).ok()? > code {
            return None;
        }
        let start = u16_at(data, starts + 2 * i).ok()?;
        let delta = u16_at(data, deltas + 2 * i).ok()?;
        let range = u16_at(data, ranges + 2 * i).ok()?;
        match range {
            0 => Some(code.wrapping_add(delta)),
            r => {
                let glyph_at = ranges + 2 * i + usize::from(r) + 2 * usize::from(code - start);
                match u16_at(data, glyph_at).ok()? {
                    0 => None,
                    g => Some(g.wrapping_add(delta)),
                }
            }
        }
    }

    pub fn advance(&self, glyph: u16) -> u16 {
        let index = usize::from(glyph.min(self.metrics - 1));
        u16_at(self.data, self.hmtx.start + 4 * index).unwrap_or(0)
    }

    fn glyph_span(&self, glyph: u16) -> Result<Option<Span>, TrueTypeError> {
        if glyph >= self.glyphs {
            return Err(TrueTypeError::BadFormat);
        }
        let i = usize::from(glyph);
        let (start, end) = match self.long_offsets {
            true => (
                u32_at(self.data, self.loca.start + 4 * i)? as usize,
                u32_at(self.data, self.loca.start + 4 * i + 4)? as usize,
            ),
            false => (
                usize::from(u16_at(self.data, self.loca.start + 2 * i)?) * 2,
                usize::from(u16_at(self.data, self.loca.start + 2 * i + 2)?) * 2,
            ),
        };
        if start == end {
            return Ok(None);
        }
        let (start, end) = (self.glyf.start + start, self.glyf.start + end);
        if start > end || end > self.glyf.end {
            return Err(TrueTypeError::Truncated);
        }
        Ok(Some(Span { start, end }))
    }

    pub fn outline(&self, glyph: u16, sink: &mut dyn Outline) -> Result<(), TrueTypeError> {
        self.outline_at(glyph, sink, COMPOSITE_DEPTH)
    }

    fn outline_at(&self, glyph: u16, sink: &mut dyn Outline, depth: usize) -> Result<(), TrueTypeError> {
        if depth == 0 {
            return Err(TrueTypeError::TooDeep);
        }
        let Some(span) = self.glyph_span(glyph)? else {
            return Ok(());
        };
        let data = &self.data[..span.end];
        let contours = i16_at(data, span.start)?;
        match contours {
            n if n >= 0 => self.simple(data, span.start, n as usize, sink),
            _ => self.composite(data, span.start + 10, sink, depth),
        }
    }

    fn simple(&self, data: &[u8], at: usize, contours: usize, sink: &mut dyn Outline) -> Result<(), TrueTypeError> {
        if contours == 0 {
            return Ok(());
        }
        let ends = at + 10;
        let count = usize::from(u16_at(data, ends + 2 * (contours - 1))?) + 1;
        let instructions = usize::from(u16_at(data, ends + 2 * contours)?);
        let flags = ends + 2 * contours + 2 + instructions;
        let (xs, ys) = skip_coordinates(data, flags, count)?;
        let mut points = Points {
            data,
            flags,
            xs,
            ys,
            flag: 0,
            repeat: 0,
            x: 0,
            y: 0,
        };
        let mut first_index = 0usize;
        for contour in 0..contours {
            let last_index = usize::from(u16_at(data, ends + 2 * contour)?);
            if last_index < first_index || last_index >= count {
                return Err(TrueTypeError::BadFormat);
            }
            let length = last_index - first_index + 1;
            let mut probe = points;
            let first = probe.next()?;
            let mut last = first;
            for _ in 1..length {
                last = probe.next()?;
            }
            emit_contour(&mut points, length, first, last, sink)?;
            first_index = last_index + 1;
        }
        Ok(())
    }

    fn composite(&self, data: &[u8], mut at: usize, sink: &mut dyn Outline, depth: usize) -> Result<(), TrueTypeError> {
        loop {
            let flags = u16_at(data, at)?;
            let component = u16_at(data, at + 2)?;
            at += 4;
            let (dx, dy) = match flags & ARGS_ARE_WORDS != 0 {
                true => {
                    let v = (i16_at(data, at)?, i16_at(data, at + 2)?);
                    at += 4;
                    (f32::from(v.0), f32::from(v.1))
                }
                false => {
                    let v = (u8_at(data, at)? as i8, u8_at(data, at + 1)? as i8);
                    at += 2;
                    (f32::from(v.0), f32::from(v.1))
                }
            };
            let (dx, dy) = match flags & ARGS_ARE_OFFSETS != 0 {
                true => (dx, dy),
                false => (0.0, 0.0),
            };
            let scale = |at: usize| i16_at(data, at).map(|v| f32::from(v) / F2DOT14);
            let (a, b, c, d) = if flags & HAS_SCALE != 0 {
                let s = scale(at)?;
                at += 2;
                (s, 0.0, 0.0, s)
            } else if flags & HAS_XY_SCALE != 0 {
                let v = (scale(at)?, scale(at + 2)?);
                at += 4;
                (v.0, 0.0, 0.0, v.1)
            } else if flags & HAS_MATRIX != 0 {
                let v = (scale(at)?, scale(at + 2)?, scale(at + 4)?, scale(at + 6)?);
                at += 8;
                v
            } else {
                (1.0, 0.0, 0.0, 1.0)
            };
            let mut transformed = Transformed {
                sink: &mut *sink,
                matrix: [a, b, c, d, dx, dy],
            };
            self.outline_at(component, &mut transformed, depth - 1)?;
            if flags & MORE_COMPONENTS == 0 {
                return Ok(());
            }
        }
    }
}

fn emit_contour(
    points: &mut Points,
    length: usize,
    first: Point,
    last: Point,
    sink: &mut dyn Outline,
) -> Result<(), TrueTypeError> {
    let start = match (first.on, last.on) {
        (true, _) => first,
        (false, true) => last,
        (false, false) => middle(first, last),
    };
    sink.move_to(start.x, start.y);
    let mut control: Option<Point> = None;
    for index in 0..length {
        let point = points.next()?;
        if index == 0 && first.on {
            continue;
        }
        match (point.on, control) {
            (true, Some(c)) => {
                sink.quad_to(c.x, c.y, point.x, point.y);
                control = None;
            }
            (true, None) => sink.line_to(point.x, point.y),
            (false, Some(c)) => {
                let m = middle(c, point);
                sink.quad_to(c.x, c.y, m.x, m.y);
                control = Some(point);
            }
            (false, None) => control = Some(point),
        }
    }
    match control {
        Some(c) => sink.quad_to(c.x, c.y, start.x, start.y),
        None => sink.line_to(start.x, start.y),
    }
    sink.close();
    Ok(())
}
