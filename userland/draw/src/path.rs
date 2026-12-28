use alloc::vec::Vec;

use hxfont::Outline;

use crate::math::{ceil, cos, floor, sin};
use crate::{Color, ImageMut, Rect};

const MAX_MASK_EDGE: f32 = 16384.0;
const MAX_MASK_PIXELS: f32 = 16_777_216.0;
const FLATNESS: f32 = 0.25;
const MAX_SEGMENTS: usize = 64;
const CIRCLE_STEP_PIXELS: f32 = 2.0;
const MIN_CIRCLE_POINTS: usize = 8;
const MAX_CIRCLE_POINTS: usize = 64;
const MAX_DASHES: usize = 10_000;
const SMOOTH_TURN: f32 = 0.94;
const ROW_SPARE: usize = 2;
const MITER_REACH: f32 = 0.125;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub scale_x: f32,
    pub scale_y: f32,
    pub dx: f32,
    pub dy: f32,
}

impl Transform {
    pub const IDENTITY: Self = Self {
        scale_x: 1.0,
        scale_y: 1.0,
        dx: 0.0,
        dy: 0.0,
    };

    pub const fn scale(scale: f32) -> Self {
        Self {
            scale_x: scale,
            scale_y: scale,
            dx: 0.0,
            dy: 0.0,
        }
    }

    fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.scale_x + self.dx, y * self.scale_y + self.dy)
    }
}

#[derive(Clone, Debug, Default)]
struct Subpath {
    points: Vec<(f32, f32)>,
    closed: bool,
}

impl Subpath {
    fn line(&self) -> Vec<(f32, f32)> {
        let mut line = self.points.clone();
        line.extend(self.points.first().filter(|_| self.closed));
        line
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug)]
pub struct Nib {
    pub width: f32,
    pub cap: Cap,
    pub join: Join,
    pub dashes: Vec<f32>,
    pub offset: f32,
}

#[derive(Clone, Debug)]
pub struct Path {
    subpaths: Vec<Subpath>,
    transform: Transform,
}

pub struct Mask {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

fn segments_for(length: f32) -> usize {
    let mut n = 1usize;
    while n < MAX_SEGMENTS && (n * n) as f32 * FLATNESS < length {
        n += 1;
    }
    n
}

fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let d = dx * dx + dy * dy;
    let mut r = d.max(1e-6);
    for _ in 0..6 {
        r = 0.5 * (r + d / r);
    }
    r
}

fn dashed(line: &[(f32, f32)], nib: &Nib, total: f32) -> Vec<Vec<(f32, f32)>> {
    let count = nib.dashes.len();
    let whole = if count % 2 == 1 { 2.0 * total } else { total };
    let mut left = nib.offset - whole * floor(nib.offset / whole);
    let mut index = 0;
    while left >= nib.dashes[index % count] && index < 2 * count {
        left -= nib.dashes[index % count];
        index += 1;
    }
    let mut room = nib.dashes[index % count] - left;
    let mut out: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut open = index % 2 == 0;
    if open {
        out.extend(line.first().map(|p| alloc::vec![*p]));
    }
    for pair in line.windows(2) {
        let (p, q) = (pair[0], pair[1]);
        let length = distance(p, q);
        let mut done = 0.0;
        while length - done > room {
            if out.len() > MAX_DASHES {
                return out;
            }
            done += room;
            let t = done / length;
            let at = (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t);
            match open {
                true => out.last_mut().into_iter().for_each(|l| l.push(at)),
                false => out.push(alloc::vec![at]),
            }
            open = !open;
            index += 1;
            room = nib.dashes[index % count].max(1e-3);
        }
        room -= length - done;
        if open {
            out.last_mut().into_iter().for_each(|l| l.push(q));
        }
    }
    out.iter_mut().for_each(|l| l.dedup_by(|a, b| distance(*a, *b) < 1e-3));
    out
}

impl Default for Path {
    fn default() -> Self {
        Self::new(Transform::IDENTITY)
    }
}

impl Path {
    pub const fn new(transform: Transform) -> Self {
        Self {
            subpaths: Vec::new(),
            transform,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.subpaths.iter().all(|s| s.points.len() < 2)
    }

    pub fn is_started(&self) -> bool {
        !self.subpaths.is_empty()
    }

    fn last(&self) -> Option<(f32, f32)> {
        self.subpaths.last().and_then(|s| s.points.last().copied())
    }

    fn push(&mut self, point: (f32, f32)) {
        match self.subpaths.last_mut() {
            Some(s) if !s.closed => s.points.push(point),
            _ => self.subpaths.push(Subpath {
                points: alloc::vec![point],
                closed: false,
            }),
        }
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        let point = self.transform.apply(x, y);
        self.subpaths.push(Subpath {
            points: alloc::vec![point],
            closed: false,
        });
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        let point = self.transform.apply(x, y);
        self.push(point);
    }

    pub fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let start = self.last().unwrap_or((0.0, 0.0));
        let c = self.transform.apply(cx, cy);
        let end = self.transform.apply(x, y);
        let n = segments_for(distance(start, c) + distance(c, end));
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            self.push((
                u * u * start.0 + 2.0 * u * t * c.0 + t * t * end.0,
                u * u * start.1 + 2.0 * u * t * c.1 + t * t * end.1,
            ));
        }
    }

    pub fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        let start = self.last().unwrap_or((0.0, 0.0));
        let a = self.transform.apply(c1x, c1y);
        let b = self.transform.apply(c2x, c2y);
        let end = self.transform.apply(x, y);
        let n = segments_for(distance(start, a) + distance(a, b) + distance(b, end));
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.push((
                w0 * start.0 + w1 * a.0 + w2 * b.0 + w3 * end.0,
                w0 * start.1 + w1 * a.1 + w2 * b.1 + w3 * end.1,
            ));
        }
    }

    pub fn append(&mut self, other: Path) {
        self.subpaths.extend(other.subpaths);
    }

    pub fn close(&mut self) {
        if let Some(s) = self.subpaths.last_mut() {
            s.closed = true;
        }
    }

    pub fn rect(&mut self, x: f32, y: f32, width: f32, height: f32) {
        self.move_to(x, y);
        self.line_to(x + width, y);
        self.line_to(x + width, y + height);
        self.line_to(x, y + height);
        self.close();
    }

    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32) {
        let (centre, edge) = (self.transform.apply(cx, cy), self.transform.apply(cx + radius, cy));
        let pixels = distance(centre, edge);
        let steps = ((pixels * 6.3 / CIRCLE_STEP_PIXELS) as usize).clamp(MIN_CIRCLE_POINTS, MAX_CIRCLE_POINTS);
        for i in 0..steps {
            let angle = -(i as f32) * core::f32::consts::TAU / steps as f32;
            let (x, y) = (cx + radius * cos(angle), cy + radius * sin(angle));
            match i {
                0 => self.move_to(x, y),
                _ => self.line_to(x, y),
            }
        }
        self.close();
    }

    pub fn stroke(&self, width: f32) -> Self {
        self.outlined(&Nib {
            width,
            cap: Cap::Round,
            join: Join::Round,
            dashes: Vec::new(),
            offset: 0.0,
        })
    }

    pub fn length(&self) -> f32 {
        let lines = self.subpaths.iter().map(Subpath::line);
        lines
            .map(|l| l.windows(2).map(|w| distance(w[0], w[1])).sum::<f32>())
            .sum()
    }

    pub fn outlined(&self, nib: &Nib) -> Self {
        let mut out = Self::default();
        for subpath in &self.subpaths {
            let mut line = subpath.line();
            line.dedup_by(|a, b| distance(*a, *b) < 1e-3);
            let total: f32 = nib.dashes.iter().sum();
            if total <= 1e-3 {
                out.trace(&line, subpath.closed, nib);
                continue;
            }
            for dash in dashed(&line, nib, total) {
                out.trace(&dash, false, nib);
            }
        }
        out
    }

    fn polygon(&mut self, mut points: Vec<(f32, f32)>) {
        let next = points.iter().cycle().skip(1);
        let area: f32 = points.iter().zip(next).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum();
        if area > 0.0 {
            points.reverse();
        }
        self.subpaths.push(Subpath { points, closed: true });
    }

    fn dot(&mut self, at: (f32, f32), half: f32) {
        let mut dot = Self::default();
        dot.circle(at.0, at.1, half);
        dot.subpaths.into_iter().for_each(|s| self.polygon(s.points));
    }

    fn trace(&mut self, line: &[(f32, f32)], closed: bool, nib: &Nib) {
        let half = nib.width / 2.0;
        if let [only] = line {
            match nib.cap {
                Cap::Butt => {}
                Cap::Round => self.dot(*only, half),
                Cap::Square => {
                    let (x, y) = *only;
                    self.polygon(alloc::vec![
                        (x - half, y - half),
                        (x + half, y - half),
                        (x + half, y + half),
                        (x - half, y + half)
                    ]);
                }
            }
            return;
        }
        let along = |a: (f32, f32), b: (f32, f32)| {
            let length = distance(a, b).max(1e-6);
            ((b.0 - a.0) / length * half, (b.1 - a.1) / length * half)
        };
        let last = line.len().saturating_sub(1);
        for (i, pair) in line.windows(2).enumerate() {
            let (mut p, mut q) = (pair[0], pair[1]);
            let (dx, dy) = along(p, q);
            if nib.cap == Cap::Square && !closed {
                if i == 0 {
                    p = (p.0 - dx, p.1 - dy);
                }
                if i + 1 == last {
                    q = (q.0 + dx, q.1 + dy);
                }
            }
            self.polygon(alloc::vec![
                (p.0 - dy, p.1 + dx),
                (q.0 - dy, q.1 + dx),
                (q.0 + dy, q.1 - dx),
                (p.0 + dy, p.1 - dx)
            ]);
            let after = match (line.get(i + 2), closed) {
                (Some(after), _) => *after,
                (None, true) => line[1],
                (None, false) => continue,
            };
            self.joint(pair[1], (dx, dy), along(pair[1], after), nib);
        }
        if nib.cap == Cap::Round && !closed && line.len() > 1 {
            self.dot(line[0], half);
            self.dot(line[last], half);
        }
    }

    fn joint(&mut self, at: (f32, f32), a: (f32, f32), b: (f32, f32), nib: &Nib) {
        let half = nib.width / 2.0;
        let square = (half * half).max(1e-9);
        let turn = (a.0 * b.1 - a.1 * b.0) / square;
        let same = (a.0 * b.0 + a.1 * b.1) / square;
        if same > SMOOTH_TURN && turn > -1e-3 && turn < 1e-3 {
            return;
        }
        if nib.join == Join::Round && same < SMOOTH_TURN {
            return self.dot(at, half);
        }
        let side = if turn > 0.0 { 1.0 } else { -1.0 };
        let (from, to) = ((a.1 * side, -a.0 * side), (b.1 * side, -b.0 * side));
        let corner = |p: (f32, f32)| (at.0 + p.0, at.1 + p.1);
        let mut points = alloc::vec![at, corner(from)];
        let reach = 1.0 + same;
        if (nib.join == Join::Miter || same >= SMOOTH_TURN) && reach > MITER_REACH {
            points.push(corner(((from.0 + to.0) / reach, (from.1 + to.1) / reach)));
        }
        points.push(corner(to));
        self.polygon(points);
    }

    fn edges(&self) -> impl Iterator<Item = ((f32, f32), (f32, f32))> + '_ {
        self.subpaths.iter().filter(|s| s.points.len() >= 2).flat_map(|s| {
            let n = s.points.len();
            (0..n).map(move |i| (s.points[i], s.points[(i + 1) % n]))
        })
    }

    pub fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        self.subpaths
            .iter()
            .flat_map(|s| s.points.iter())
            .fold(None, |b: Option<(f32, f32, f32, f32)>, &(x, y)| {
                Some(match b {
                    None => (x, y, x, y),
                    Some((l, t, r, bo)) => (l.min(x), t.min(y), r.max(x), bo.max(y)),
                })
            })
    }

    pub fn rasterize(&self) -> Option<Mask> {
        self.covered(None, nonzero)
    }

    pub fn rasterize_within(&self, window: Rect, is_even_odd: bool) -> Option<Mask> {
        self.covered(Some(window), if is_even_odd { even_odd } else { nonzero })
    }

    pub fn rasterize_even_odd(&self) -> Option<Mask> {
        self.covered(None, even_odd)
    }

    fn covered(&self, window: Option<Rect>, cover: fn(f32) -> f32) -> Option<Mask> {
        let (left, top, right, bottom) = self.bounds()?;
        if !(left.is_finite() && top.is_finite() && right.is_finite() && bottom.is_finite()) {
            return None;
        }
        let window = window.map(|w| (w.x as f32, w.y as f32, w.right() as f32, w.bottom() as f32));
        let (least_x, least_y, most_x, most_y) = window.unwrap_or((left, top, right, bottom));
        let (x0, y0) = (floor(left.max(least_x)), floor(top.max(least_y)));
        let width = ceil(right.min(most_x)) - x0 + 1.0;
        let height = ceil(bottom.min(most_y)) - y0 + 1.0;
        let is_too_large = width > MAX_MASK_EDGE || height > MAX_MASK_EDGE || width * height > MAX_MASK_PIXELS;
        if is_too_large || width < 1.0 || height < 1.0 {
            return None;
        }
        let (w, h) = (width as usize, height as usize);
        let mut accumulation = alloc::vec![0f32; (w + ROW_SPARE) * h];
        for (a, b) in self.edges() {
            accumulate(&mut accumulation, w, h, (a.0 - x0, a.1 - y0), (b.0 - x0, b.1 - y0));
        }
        let mut alpha = Vec::with_capacity(w * h);
        for row in accumulation.chunks_exact(w + ROW_SPARE) {
            let mut sum = 0.0f32;
            alpha.extend(row[..w].iter().map(|a| {
                sum += a;
                let winding = if sum < 0.0 { -sum } else { sum };
                (cover(winding) * 255.0 + 0.5) as u8
            }));
        }
        Some(Mask {
            x: x0 as i32,
            y: y0 as i32,
            width: w as u32,
            height: h as u32,
            alpha,
        })
    }
}

fn nonzero(winding: f32) -> f32 {
    winding.min(1.0)
}

fn even_odd(winding: f32) -> f32 {
    let rest = winding - 2.0 * floor(winding / 2.0);
    rest.min(2.0 - rest)
}

fn accumulate(a: &mut [f32], w: usize, h: usize, p0: (f32, f32), p1: (f32, f32)) {
    if p0.1 == p1.1 {
        return;
    }
    let (direction, p0, p1) = match p0.1 < p1.1 {
        true => (1.0f32, p0, p1),
        false => (-1.0f32, p1, p0),
    };
    let slope = (p1.0 - p0.0) / (p1.1 - p0.1);
    let y_start = p0.1.max(0.0);
    let mut reached = p0.0 + (y_start - p0.1) * slope;
    let y_end = p1.1.min(h as f32);
    let first_row = y_start as usize;
    let last_row = (ceil(y_end) as usize).min(h);
    for row in first_row..last_row {
        let top = (row as f32).max(y_start);
        let bottom = ((row + 1) as f32).min(y_end);
        let dy = bottom - top;
        if dy <= 0.0 {
            continue;
        }
        let from = reached;
        reached += slope * dy;
        let (x, next) = (from.clamp(0.0, w as f32), reached.clamp(0.0, w as f32));
        let d = dy * direction;
        let (lo, hi) = if x < next { (x, next) } else { (next, x) };
        let line = row * (w + ROW_SPARE);
        let lo_floor = floor(lo);
        let lo_index = lo_floor as usize;
        let hi_ceil = ceil(hi);
        let hi_index = hi_ceil as usize;
        let slot = |i: usize| line + i.min(w + 1);
        if hi_index <= lo_index + 1 {
            let middle = 0.5 * (x + next) - lo_floor;
            a[slot(lo_index)] += d - d * middle;
            a[slot(lo_index + 1)] += d * middle;
        } else {
            let s = 1.0 / (hi - lo);
            let lo_fraction = lo - lo_floor;
            let a0 = 0.5 * s * (1.0 - lo_fraction) * (1.0 - lo_fraction);
            let hi_fraction = hi - hi_ceil + 1.0;
            let am = 0.5 * s * hi_fraction * hi_fraction;
            a[slot(lo_index)] += d * a0;
            if hi_index == lo_index + 2 {
                a[slot(lo_index + 1)] += d * (1.0 - a0 - am);
            } else {
                let a1 = s * (1.5 - lo_fraction);
                a[slot(lo_index + 1)] += d * (a1 - a0);
                for i in lo_index + 2..hi_index - 1 {
                    a[slot(i)] += d * s;
                }
                let a2 = a1 + (hi_index - lo_index - 3) as f32 * s;
                a[slot(hi_index - 1)] += d * (1.0 - a2 - am);
            }
            a[slot(hi_index)] += d * am;
        }
    }
}

impl Outline for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        Path::move_to(self, x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        Path::line_to(self, x, y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        Path::quad_to(self, cx, cy, x, y);
    }

    fn close(&mut self) {
        Path::close(self);
    }
}

impl ImageMut<'_> {
    pub fn draw_mask(&mut self, mask: &Mask, x: i32, y: i32, color: Color) -> Rect {
        let area = Rect::new(
            x.saturating_add(mask.x),
            y.saturating_add(mask.y),
            mask.width,
            mask.height,
        );
        let clip = area.intersect(&self.clip());
        for row in clip.y..clip.y + clip.height as i32 {
            let mask_row = (row - area.y) as usize * mask.width as usize;
            let from = (clip.x - area.x) as usize;
            let coverage = &mask.alpha[mask_row + from..mask_row + from + clip.width as usize];
            let pixels = self.span(clip.x as u32, row as u32, clip.width as usize);
            for (p, &c) in pixels.iter_mut().zip(coverage) {
                if c != 0 {
                    *p = color.fade(u32::from(c)).over(Color(*p)).0;
                }
            }
        }
        area
    }

    pub fn fill_path(&mut self, path: &Path, color: Color) -> Option<Rect> {
        path.rasterize_within(self.clip(), false)
            .map(|mask| self.draw_mask(&mask, 0, 0, color))
    }
}
