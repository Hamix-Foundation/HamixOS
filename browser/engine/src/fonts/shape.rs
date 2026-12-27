use hxweb_scene::Stroke;

use super::bytes::Bytes;

const MAX_POINTS: usize = 40_000;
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
const HAS_INSTRUCTIONS: u16 = 0x100;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    pub on: bool,
}

#[derive(Clone, Debug)]
pub struct Component {
    pub glyph: u16,
    pub at: (f32, f32),
    pub matrix: [f32; 4],
}

#[derive(Clone, Debug, Default)]
pub enum Shape {
    #[default]
    Empty,
    Simple {
        points: Vec<Point>,
        ends: Vec<u16>,
    },
    Composite(Vec<Component>),
}

pub fn components(r: &mut Bytes) -> Option<(Vec<Component>, bool)> {
    let mut out = Vec::new();
    loop {
        let flags = r.word()?;
        let glyph = r.word()?;
        let (x, y) = match flags & ARGS_ARE_WORDS != 0 {
            true => (r.signed()?, r.signed()?),
            false => (i16::from(r.byte()? as i8), i16::from(r.byte()? as i8)),
        };
        let at = match flags & ARGS_ARE_OFFSETS != 0 {
            true => (f32::from(x), f32::from(y)),
            false => (0.0, 0.0),
        };
        let matrix = if flags & HAS_SCALE != 0 {
            let s = r.fraction()?;
            [s, 0.0, 0.0, s]
        } else if flags & HAS_XY_SCALE != 0 {
            [r.fraction()?, 0.0, 0.0, r.fraction()?]
        } else if flags & HAS_MATRIX != 0 {
            [r.fraction()?, r.fraction()?, r.fraction()?, r.fraction()?]
        } else {
            [1.0, 0.0, 0.0, 1.0]
        };
        out.push(Component { glyph, at, matrix });
        if flags & MORE_COMPONENTS == 0 {
            return Some((out, flags & HAS_INSTRUCTIONS != 0));
        }
    }
}

fn plain_points(r: &mut Bytes, count: usize) -> Option<Vec<Point>> {
    let mut flags = Vec::with_capacity(count);
    while flags.len() < count {
        let flag = r.byte()?;
        let times = match flag & REPEAT != 0 {
            true => usize::from(r.byte()?) + 1,
            false => 1,
        };
        flags.extend(std::iter::repeat_n(flag, times));
    }
    flags.truncate(count);
    let mut line = |short: u8, same: u8| {
        let mut at = 0i32;
        let steps = flags.iter().map(|flag| {
            at += match (flag & short != 0, flag & same != 0) {
                (true, true) => i32::from(r.byte()?),
                (true, false) => -i32::from(r.byte()?),
                (false, true) => 0,
                (false, false) => i32::from(r.signed()?),
            };
            Some(at as f32)
        });
        steps.collect::<Option<Vec<f32>>>()
    };
    let xs = line(X_SHORT, X_SAME_OR_POSITIVE)?;
    let ys = line(Y_SHORT, Y_SAME_OR_POSITIVE)?;
    let points = flags.iter().zip(xs).zip(ys).map(|((flag, x), y)| Point {
        x,
        y,
        on: flag & ON_CURVE != 0,
    });
    Some(points.collect())
}

impl Shape {
    pub fn parse(glyph: &[u8]) -> Option<Self> {
        let mut r = Bytes::new(glyph);
        let contours = r.signed()?;
        r.take(8)?;
        if contours < 0 {
            return components(&mut r).map(|(list, _)| Self::Composite(list));
        }
        if contours == 0 {
            return Some(Self::Empty);
        }
        let ends = (0..contours).map(|_| r.word()).collect::<Option<Vec<_>>>()?;
        let count = usize::from(*ends.last()?) + 1;
        let instructions = usize::from(r.word()?);
        r.take(instructions)?;
        let points = plain_points(&mut r, count)?;
        Self::Simple { points, ends }.checked()
    }

    pub fn checked(self) -> Option<Self> {
        if let Self::Simple { points, ends } = &self {
            let is_rising = ends.windows(2).all(|w| w[0] <= w[1]);
            let is_whole = ends.last().is_some_and(|e| usize::from(*e) + 1 == points.len());
            if !is_rising || !is_whole || points.len() > MAX_POINTS {
                return None;
            }
        }
        Some(self)
    }
}

pub struct Placed {
    pub matrix: [f32; 6],
}

impl Placed {
    pub fn inside(&self, component: &Component) -> Self {
        let [a, b, c, d, e, f] = self.matrix;
        let [a2, b2, c2, d2] = component.matrix;
        let (x, y) = component.at;
        Self {
            matrix: [
                a * a2 + c * b2,
                b * a2 + d * b2,
                a * c2 + c * d2,
                b * c2 + d * d2,
                a * x + c * y + e,
                b * x + d * y + f,
            ],
        }
    }

    fn apply(&self, p: Point) -> Point {
        let [a, b, c, d, e, f] = self.matrix;
        Point {
            x: a * p.x + c * p.y + e,
            y: b * p.x + d * p.y + f,
            on: p.on,
        }
    }

    pub fn draw(&self, points: &[Point], ends: &[u16], out: &mut Vec<Stroke>) {
        let mut first = 0;
        for end in ends {
            let end = usize::from(*end) + 1;
            if let Some(contour) = points.get(first..end).filter(|c| !c.is_empty()) {
                let contour: Vec<Point> = contour.iter().map(|p| self.apply(*p)).collect();
                draw_contour(&contour, out);
            }
            first = end;
        }
    }
}

fn middle(a: Point, b: Point) -> Point {
    Point {
        x: (a.x + b.x) / 2.0,
        y: (a.y + b.y) / 2.0,
        on: true,
    }
}

fn draw_contour(points: &[Point], out: &mut Vec<Stroke>) {
    let (first, last) = (points[0], points[points.len() - 1]);
    let start = match (first.on, last.on) {
        (true, _) => first,
        (false, true) => last,
        (false, false) => middle(first, last),
    };
    out.push(Stroke::Move(start.x, start.y));
    let mut control: Option<Point> = None;
    for point in &points[usize::from(first.on)..] {
        match (point.on, control) {
            (true, Some(c)) => {
                out.push(Stroke::Quad(c.x, c.y, point.x, point.y));
                control = None;
            }
            (true, None) => out.push(Stroke::Line(point.x, point.y)),
            (false, Some(c)) => {
                let m = middle(c, *point);
                out.push(Stroke::Quad(c.x, c.y, m.x, m.y));
                control = Some(*point);
            }
            (false, None) => control = Some(*point),
        }
    }
    if let Some(c) = control {
        out.push(Stroke::Quad(c.x, c.y, start.x, start.y));
    }
    out.push(Stroke::Close);
}
