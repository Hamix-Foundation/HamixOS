use hxdraw::Path;

const HALF_EXPONENT: u32 = 0x1fbd_1df5;
const NEWTON_STEPS: usize = 4;
const TINY: f32 = 1e-6;

type Point = (f32, f32);

pub struct Arc {
    pub from: Point,
    pub to: Point,
    pub radii: Point,
    pub is_large: bool,
    pub is_clockwise: bool,
}

fn square_root(value: f32) -> f32 {
    if value <= 0.0 {
        return 0.0;
    }
    let guess = f32::from_bits((value.to_bits() >> 1) + HALF_EXPONENT);
    (0..NEWTON_STEPS).fold(guess, |root, _| 0.5 * (root + value / root))
}

fn dot(a: Point, b: Point) -> f32 {
    a.0 * b.0 + a.1 * b.1
}

fn turned(p: Point, is_clockwise: bool) -> Point {
    match is_clockwise {
        true => (-p.1, p.0),
        false => (p.1, -p.0),
    }
}

struct Ellipse {
    centre: Point,
    radii: Point,
    is_clockwise: bool,
}

impl Ellipse {
    fn at(&self, p: Point) -> Point {
        (self.centre.0 + p.0 * self.radii.0, self.centre.1 + p.1 * self.radii.1)
    }

    fn quarter(&self, path: &mut Path, from: Point, to: Point) {
        let cosine = dot(from, to).clamp(-1.0, 1.0);
        let half = square_root((1.0 - cosine) / (1.0 + cosine).max(TINY));
        let reach = 4.0 / 3.0 * half / (1.0 + square_root(1.0 + half * half));
        let (leaving, arriving) = (turned(from, self.is_clockwise), turned(to, self.is_clockwise));
        let first = self.at((from.0 + leaving.0 * reach, from.1 + leaving.1 * reach));
        let second = self.at((to.0 - arriving.0 * reach, to.1 - arriving.1 * reach));
        let end = self.at(to);
        path.cubic_to(first.0, first.1, second.0, second.1, end.0, end.1);
    }

    fn sweep(&self, path: &mut Path, from: Point, to: Point) {
        let mut at = from;
        for _ in 0..3 {
            let ahead = turned(at, self.is_clockwise);
            if dot(at, to) >= 0.0 && dot(ahead, to) >= 0.0 {
                break;
            }
            self.quarter(path, at, ahead);
            at = ahead;
        }
        self.quarter(path, at, to);
    }
}

impl Arc {
    pub fn trace(&self, path: &mut Path) {
        let (rx, ry) = (self.radii.0.abs(), self.radii.1.abs());
        let half = ((self.from.0 - self.to.0) / 2.0, (self.from.1 - self.to.1) / 2.0);
        if rx < TINY || ry < TINY {
            path.line_to(self.to.0, self.to.1);
            return;
        }
        let near = (half.0 / rx, half.1 / ry);
        let length = dot(near, near);
        if length < TINY {
            return;
        }
        let grown = square_root(length.max(1.0));
        let radii = (rx * grown, ry * grown);
        let near = (near.0 / grown, near.1 / grown);
        let offset = square_root((1.0 - dot(near, near)).max(0.0) / dot(near, near));
        let side = turned(near, self.is_large == self.is_clockwise);
        let middle = (side.0 * offset, side.1 * offset);
        let ellipse = Ellipse {
            centre: (
                (self.from.0 + self.to.0) / 2.0 + middle.0 * radii.0,
                (self.from.1 + self.to.1) / 2.0 + middle.1 * radii.1,
            ),
            radii,
            is_clockwise: self.is_clockwise,
        };
        let from = (near.0 - middle.0, near.1 - middle.1);
        let to = (-near.0 - middle.0, -near.1 - middle.1);
        ellipse.sweep(path, from, to);
    }
}
