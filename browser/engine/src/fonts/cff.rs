use hxweb_scene::Stroke;

use super::bytes::Bytes;

const MAX_STACK: usize = 48;
const MAX_CALLS: usize = 10;
const MAX_STROKES: usize = 20_000;
const MAX_STEPS: usize = 200_000;
const MAX_FONTS: usize = 256;

const CHARSTRINGS: u16 = 17;
const PRIVATE: u16 = 18;
const LOCAL_SUBRS: u16 = 19;
const FONT_ARRAY: u16 = 0x0c24;
const FONT_SELECT: u16 = 0x0c25;

#[derive(Clone, Copy, Default)]
struct Index {
    count: usize,
    offsets: usize,
    width: usize,
    data: usize,
    end: usize,
}

impl Index {
    fn parse(cff: &[u8], at: usize) -> Option<Self> {
        let mut r = Bytes::from(cff, at);
        let count = usize::from(r.word()?);
        if count == 0 {
            return Some(Self {
                end: r.at,
                ..Self::default()
            });
        }
        let width = usize::from(r.byte()?).clamp(1, 4);
        let offsets = r.at;
        let data = offsets + (count + 1) * width - 1;
        let end = data + offset(cff, offsets + count * width, width)?;
        Some(Self {
            count,
            offsets,
            width,
            data,
            end,
        })
    }

    fn get<'a>(&self, cff: &'a [u8], item: usize) -> Option<&'a [u8]> {
        if item >= self.count {
            return None;
        }
        let at = |i: usize| offset(cff, self.offsets + i * self.width, self.width);
        cff.get(self.data.checked_add(at(item)?)?..self.data.checked_add(at(item + 1)?)?)
    }
}

fn offset(cff: &[u8], at: usize, width: usize) -> Option<usize> {
    let bytes = cff.get(at..at + width)?;
    Some(bytes.iter().fold(0, |sum, b| sum << 8 | usize::from(*b)))
}

fn entries(dictionary: &[u8]) -> Vec<(u16, Vec<i32>)> {
    let mut r = Bytes::new(dictionary);
    let mut operands = Vec::new();
    let mut found = Vec::new();
    while let Some(first) = r.byte() {
        let number = match first {
            0..=21 => {
                let operator = match first {
                    12 => 0x0c00 | u16::from(r.byte().unwrap_or(0)),
                    first => u16::from(first),
                };
                found.push((operator, std::mem::take(&mut operands)));
                continue;
            }
            28 => r.signed().map(i32::from),
            29 => r.long().map(|v| v as i32),
            30 => {
                while r.byte().is_some_and(|b| b & 0x0f != 0x0f && b >> 4 != 0x0f) {}
                Some(0)
            }
            32..=246 => Some(i32::from(first) - 139),
            247..=250 => r.byte().map(|b| (i32::from(first) - 247) * 256 + i32::from(b) + 108),
            251..=254 => r.byte().map(|b| -(i32::from(first) - 251) * 256 - i32::from(b) - 108),
            _ => Some(0),
        };
        match number {
            Some(number) if operands.len() < MAX_STACK => operands.push(number),
            _ => break,
        }
    }
    found
}

fn operands(entries: &[(u16, Vec<i32>)], operator: u16) -> Option<&[i32]> {
    entries.iter().find(|(o, _)| *o == operator).map(|(_, v)| v.as_slice())
}

fn place(value: i32) -> Option<usize> {
    usize::try_from(value).ok()
}

fn local_subrs(cff: &[u8], dictionary: &[(u16, Vec<i32>)]) -> Index {
    let found = || {
        let [size, at] = operands(dictionary, PRIVATE)? else {
            return None;
        };
        let (size, at) = (place(*size)?, place(*at)?);
        let private = entries(cff.get(at..at.checked_add(size)?)?);
        let subrs = place(*operands(&private, LOCAL_SUBRS)?.first()?)?;
        Index::parse(cff, at.checked_add(subrs)?)
    };
    found().unwrap_or_default()
}

pub struct Cff {
    glyphs: Index,
    shared: Index,
    locals: Vec<Index>,
    select: Option<usize>,
}

impl Cff {
    pub fn parse(cff: &[u8]) -> Option<Self> {
        let header = usize::from(*cff.get(2)?);
        let names = Index::parse(cff, header)?;
        let tops = Index::parse(cff, names.end)?;
        let strings = Index::parse(cff, tops.end)?;
        let shared = Index::parse(cff, strings.end)?;
        let top = entries(tops.get(cff, 0)?);
        let glyphs = Index::parse(cff, place(*operands(&top, CHARSTRINGS)?.first()?)?)?;
        let single = |operator| place(*operands(&top, operator)?.first()?);
        let (locals, select) = match single(FONT_ARRAY) {
            Some(at) => {
                let fonts = Index::parse(cff, at)?;
                let own = (0..fonts.count.min(MAX_FONTS))
                    .map(|i| local_subrs(cff, &entries(fonts.get(cff, i).unwrap_or_default())));
                (own.collect(), single(FONT_SELECT))
            }
            None => (vec![local_subrs(cff, &top)], None),
        };
        Some(Self {
            glyphs,
            shared,
            locals,
            select,
        })
    }

    fn font_of(&self, cff: &[u8], glyph: u16) -> Option<usize> {
        let Some(at) = self.select else {
            return Some(0);
        };
        let mut r = Bytes::from(cff, at);
        match r.byte()? {
            0 => cff.get(r.at + usize::from(glyph)).map(|b| usize::from(*b)),
            3 => {
                let ranges = r.word()?;
                let mut first = r.word()?;
                (0..ranges).find_map(|_| {
                    let (font, next) = (r.byte()?, r.word()?);
                    let is_here = (first..next).contains(&glyph);
                    first = next;
                    is_here.then_some(usize::from(font))
                })
            }
            _ => None,
        }
    }

    pub fn outline(&self, cff: &[u8], glyph: u16, scale: f32) -> Vec<Stroke> {
        let code = self.glyphs.get(cff, usize::from(glyph));
        let local = self.font_of(cff, glyph).and_then(|f| self.locals.get(f));
        let mut pen = Pen {
            cff,
            shared: self.shared,
            local: local.copied().unwrap_or_default(),
            scale,
            stack: Vec::new(),
            at: (0.0, 0.0),
            stems: 0,
            has_width: false,
            is_open: false,
            steps: 0,
            strokes: Vec::new(),
        };
        if let Some(code) = code {
            pen.run(code, MAX_CALLS);
            pen.close();
        }
        pen.strokes
    }
}

struct Pen<'a> {
    cff: &'a [u8],
    shared: Index,
    local: Index,
    scale: f32,
    stack: Vec<f32>,
    at: (f32, f32),
    stems: usize,
    has_width: bool,
    is_open: bool,
    steps: usize,
    strokes: Vec<Stroke>,
}

enum Flow {
    Return,
    Stop,
}

impl Pen<'_> {
    fn drop_width(&mut self, has_extra: bool) {
        if !std::mem::replace(&mut self.has_width, true) && has_extra && !self.stack.is_empty() {
            self.stack.remove(0);
        }
    }

    fn close(&mut self) {
        if std::mem::take(&mut self.is_open) {
            self.strokes.push(Stroke::Close);
        }
    }

    fn move_by(&mut self, dx: f32, dy: f32) {
        self.close();
        self.at = (self.at.0 + dx, self.at.1 + dy);
        self.strokes
            .push(Stroke::Move(self.at.0 * self.scale, self.at.1 * self.scale));
        self.is_open = true;
    }

    fn line_by(&mut self, dx: f32, dy: f32) {
        self.at = (self.at.0 + dx, self.at.1 + dy);
        self.strokes
            .push(Stroke::Line(self.at.0 * self.scale, self.at.1 * self.scale));
    }

    fn curve_by(&mut self, [ax, ay, bx, by, cx, cy]: [f32; 6]) {
        let start = self.at;
        let first = (start.0 + ax, start.1 + ay);
        let second = (first.0 + bx, first.1 + by);
        let end = (second.0 + cx, second.1 + cy);
        let halfway = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let (one, two, three) = (halfway(start, first), halfway(first, second), halfway(second, end));
        let (left, right) = (halfway(one, two), halfway(two, three));
        let middle = halfway(left, right);
        for (from, a, b, to) in [(start, one, left, middle), (middle, right, three, end)] {
            let lean = |a: f32, b: f32, from: f32, to: f32| (3.0 * (a + b) - from - to) / 4.0;
            let control = (lean(a.0, b.0, from.0, to.0), lean(a.1, b.1, from.1, to.1));
            self.strokes.push(Stroke::Quad(
                control.0 * self.scale,
                control.1 * self.scale,
                to.0 * self.scale,
                to.1 * self.scale,
            ));
        }
        self.at = end;
    }

    fn lines(&mut self, args: &[f32]) {
        for pair in args.as_chunks::<2>().0 {
            self.line_by(pair[0], pair[1]);
        }
    }

    fn curves(&mut self, args: &[f32]) {
        for six in args.as_chunks::<6>().0 {
            self.curve_by(*six);
        }
    }

    fn alternating_lines(&mut self, args: &[f32], mut is_across: bool) {
        for length in args {
            match is_across {
                true => self.line_by(*length, 0.0),
                false => self.line_by(0.0, *length),
            }
            is_across = !is_across;
        }
    }

    fn alternating_curves(&mut self, args: &[f32], mut is_across: bool) {
        let mut rest = args;
        while let [a, b, c, d, ..] = *rest {
            let last = if rest.len() == 5 { rest[4] } else { 0.0 };
            self.curve_by(match is_across {
                true => [a, 0.0, b, c, last, d],
                false => [0.0, a, b, c, d, last],
            });
            is_across = !is_across;
            rest = &rest[4..];
        }
    }

    fn level_curves(&mut self, args: &[f32], is_across: bool) {
        let (mut lead, rest) = match args.len() % 4 {
            1 => (args[0], &args[1..]),
            _ => (0.0, args),
        };
        for &[a, b, c, d] in rest.as_chunks::<4>().0 {
            self.curve_by(match is_across {
                true => [a, lead, b, c, d, 0.0],
                false => [lead, a, b, c, 0.0, d],
            });
            lead = 0.0;
        }
    }

    fn draw(&mut self, operator: u8, args: &[f32]) {
        let count = args.len();
        match operator {
            5 => self.lines(args),
            6 => self.alternating_lines(args, true),
            7 => self.alternating_lines(args, false),
            8 => self.curves(args),
            24 if count >= 2 => {
                self.curves(&args[..count - 2]);
                self.lines(&args[count - 2..]);
            }
            25 if count >= 6 => {
                self.lines(&args[..count - 6]);
                self.curves(&args[count - 6..]);
            }
            26 => self.level_curves(args, false),
            27 => self.level_curves(args, true),
            30 => self.alternating_curves(args, false),
            31 => self.alternating_curves(args, true),
            _ => {}
        }
    }

    fn flex(&mut self, operator: u8, args: &[f32]) {
        match (operator, args) {
            (34, &[a, b, c, d, e, f, g]) => {
                self.curve_by([a, 0.0, b, c, d, 0.0]);
                self.curve_by([e, 0.0, f, -c, g, 0.0]);
            }
            (35, &[a, b, c, d, e, f, g, h, i, j, k, l, _]) => {
                self.curve_by([a, b, c, d, e, f]);
                self.curve_by([g, h, i, j, k, l]);
            }
            (36, &[a, b, c, d, e, f, g, h, i]) => {
                self.curve_by([a, b, c, d, e, 0.0]);
                self.curve_by([f, 0.0, g, h, i, -(b + d + h)]);
            }
            (37, &[a, b, c, d, e, f, g, h, i, j, k]) => {
                let (dx, dy) = (a + c + e + g + i, b + d + f + h + j);
                let (x, y) = match dx.abs() > dy.abs() {
                    true => (k, -dy),
                    false => (-dx, k),
                };
                self.curve_by([a, b, c, d, e, f]);
                self.curve_by([g, h, i, j, x, y]);
            }
            _ => {}
        }
    }

    fn call(&mut self, index: Index, depth: usize) -> Option<Flow> {
        let bias = match index.count {
            0..1240 => 107,
            1240..33900 => 1131,
            _ => 32768,
        };
        let item = self.stack.pop()? as i32 + bias;
        let code = index.get(self.cff, place(item)?)?;
        Some(self.run(code, depth.checked_sub(1)?))
    }

    fn run(&mut self, code: &[u8], depth: usize) -> Flow {
        let mut r = Bytes::new(code);
        while let Some(first) = r.byte() {
            self.steps += 1;
            if self.steps > MAX_STEPS || self.strokes.len() > MAX_STROKES || self.stack.len() > MAX_STACK {
                return Flow::Stop;
            }
            let number = match first {
                28 => r.signed().map(f32::from),
                32..=246 => Some(f32::from(first) - 139.0),
                247..=250 => r
                    .byte()
                    .map(|b| (f32::from(first) - 247.0) * 256.0 + f32::from(b) + 108.0),
                251..=254 => r
                    .byte()
                    .map(|b| -(f32::from(first) - 251.0) * 256.0 - f32::from(b) - 108.0),
                255 => r.fixed(),
                _ => None,
            };
            if let Some(number) = number {
                self.stack.push(number);
                continue;
            }
            match first {
                10 | 29 => {
                    let index = if first == 10 { self.local } else { self.shared };
                    match self.call(index, depth) {
                        Some(Flow::Return) => continue,
                        _ => return Flow::Stop,
                    }
                }
                11 => return Flow::Return,
                14 => {
                    self.drop_width(self.stack.len() % 2 == 1);
                    return Flow::Stop;
                }
                1 | 3 | 18 | 23 | 19 | 20 => {
                    self.drop_width(self.stack.len() % 2 == 1);
                    self.stems += self.stack.len() / 2;
                    if matches!(first, 19 | 20) {
                        r.at += self.stems.div_ceil(8);
                    }
                }
                4 | 22 => {
                    self.drop_width(self.stack.len() > 1);
                    let by = self.stack.first().copied().unwrap_or(0.0);
                    match first {
                        4 => self.move_by(0.0, by),
                        _ => self.move_by(by, 0.0),
                    }
                }
                21 => {
                    self.drop_width(self.stack.len() > 2);
                    if let [x, y, ..] = self.stack[..] {
                        self.move_by(x, y);
                    }
                }
                12 => {
                    let second = r.byte().unwrap_or(0);
                    let args = std::mem::take(&mut self.stack);
                    self.flex(second, &args);
                }
                operator => {
                    let args = std::mem::take(&mut self.stack);
                    self.draw(operator, &args);
                }
            }
            self.stack.clear();
        }
        Flow::Return
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(items: &[&[u8]]) -> Vec<u8> {
        let mut out = vec![0, items.len() as u8];
        if items.is_empty() {
            return out;
        }
        out.push(1);
        let mut at = 1;
        out.push(at);
        for item in items {
            at += item.len() as u8;
            out.push(at);
        }
        items.iter().for_each(|i| out.extend_from_slice(i));
        out
    }

    fn number(value: i32) -> u8 {
        (value + 139) as u8
    }

    fn font(glyph: &[u8], subroutine: &[u8]) -> Vec<u8> {
        let header = [1, 0, 4, 1];
        let names = index(&[b"f"]);
        let shared = index(&[subroutine]);
        let top_length = index(&[&[number(0), 17]]).len();
        let start = header.len() + names.len() + top_length + 2 + shared.len();
        let top = index(&[&[number(start as i32), 17]]);
        [&header[..], &names, &top, &index(&[]), &shared, &index(&[glyph])].concat()
    }

    #[test]
    fn a_charstring_draws_lines_curves_and_shared_parts() {
        let square = [number(100), number(0), 5, 11];
        let glyph = [
            number(50),
            number(10),
            number(20),
            21,
            number(-107),
            29,
            number(0),
            number(30),
            number(30),
            number(0),
            31,
            14,
        ];
        let data = font(&glyph, &square);
        let strokes = Cff::parse(&data).expect("a font").outline(&data, 0, 1.0);
        assert_eq!(strokes[0], Stroke::Move(10.0, 20.0));
        assert_eq!(strokes[1], Stroke::Line(110.0, 20.0));
        assert!(matches!(strokes[3], Stroke::Quad(_, _, x, y) if (x, y) == (140.0, 50.0)));
        assert_eq!(strokes.last(), Some(&Stroke::Close));
    }

    #[test]
    fn no_changed_byte_makes_it_fail() {
        let square = [number(100), number(0), 5, 11];
        let data = font(&[number(-107), 29, number(1), 19, 0xff, 21, 14], &square);
        for at in 0..data.len() {
            for value in [0, 1, 10, 12, 19, 28, 29, 127, 247, 255] {
                let mut changed = data.clone();
                changed[at] = value;
                if let Some(cff) = Cff::parse(&changed) {
                    cff.outline(&changed, 0, 1.0);
                }
            }
        }
    }

    #[test]
    fn broken_data_draws_nothing_instead_of_failing() {
        let data = font(&[number(-107), 10, 29, 14], &[number(-107), 29]);
        assert!(Cff::parse(&data).expect("a font").outline(&data, 0, 1.0).is_empty());
        assert!(Cff::parse(&data).expect("a font").outline(&data, 9, 1.0).is_empty());
        for length in 0..data.len() {
            if let Some(cff) = Cff::parse(&data[..length]) {
                cff.outline(&data[..length], 0, 1.0);
            }
        }
    }
}
