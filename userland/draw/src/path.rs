use alloc::vec::Vec;

use hxfont::Outline;

use crate::math::{ceil, cos, floor, sin};
use crate::{Color, ImageMut, Rect};

const MAX_MASK_EDGE: f32 = 4096.0;
const FLATNESS: f32 = 0.25;
const MAX_SEGMENTS: usize = 64;
const CIRCLE_STEP_PIXELS: f32 = 2.0;
const MIN_CIRCLE_POINTS: usize = 8;
const MAX_CIRCLE_POINTS: usize = 64;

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
        let half = width / 2.0;
        let mut out = Self::default();
        for subpath in &self.subpaths {
            let points = &subpath.points;
            let mut joints: Vec<(f32, f32)> = points.clone();
            let mut pairs: Vec<((f32, f32), (f32, f32))> = points.windows(2).map(|w| (w[0], w[1])).collect();
            if subpath.closed && points.len() > 2 {
                pairs.push((points[points.len() - 1], points[0]));
            }
            joints.dedup();
            for (p, q) in pairs {
                let length = distance(p, q);
                if length < 1e-3 {
                    continue;
                }
                let (nx, ny) = (-(q.1 - p.1) / length * half, (q.0 - p.0) / length * half);
                out.subpaths.push(Subpath {
                    points: alloc::vec![
                        (p.0 + nx, p.1 + ny),
                        (q.0 + nx, q.1 + ny),
                        (q.0 - nx, q.1 - ny),
                        (p.0 - nx, p.1 - ny)
                    ],
                    closed: true,
                });
            }
            for (x, y) in joints {
                let mut dot = Self::default();
                dot.circle(x, y, half);
                out.subpaths.extend(dot.subpaths);
            }
        }
        out
    }

    fn edges(&self) -> impl Iterator<Item = ((f32, f32), (f32, f32))> + '_ {
        self.subpaths.iter().filter(|s| s.points.len() >= 2).flat_map(|s| {
            let n = s.points.len();
            (0..n).map(move |i| (s.points[i], s.points[(i + 1) % n]))
        })
    }

    fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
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
        self.covered(|winding| winding.min(1.0))
    }

    pub fn rasterize_even_odd(&self) -> Option<Mask> {
        self.covered(|winding| {
            let rest = winding - 2.0 * floor(winding / 2.0);
            rest.min(2.0 - rest)
        })
    }

    fn covered(&self, cover: impl Fn(f32) -> f32) -> Option<Mask> {
        let (left, top, right, bottom) = self.bounds()?;
        if !(left.is_finite() && top.is_finite() && right.is_finite() && bottom.is_finite()) {
            return None;
        }
        let (x0, y0) = (floor(left), floor(top));
        let width = ceil(right) - x0 + 1.0;
        let height = ceil(bottom) - y0 + 1.0;
        if width > MAX_MASK_EDGE || height > MAX_MASK_EDGE || width < 1.0 || height < 1.0 {
            return None;
        }
        let (w, h) = (width as usize, height as usize);
        let mut accumulation = alloc::vec![0f32; w * h + 3];
        for (a, b) in self.edges() {
            accumulate(&mut accumulation, w, h, (a.0 - x0, a.1 - y0), (b.0 - x0, b.1 - y0));
        }
        let mut alpha = Vec::with_capacity(w * h);
        let mut sum = 0.0f32;
        for a in &accumulation[..w * h] {
            sum += a;
            let winding = if sum < 0.0 { -sum } else { sum };
            alpha.push((cover(winding) * 255.0 + 0.5) as u8);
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

fn accumulate(a: &mut [f32], w: usize, h: usize, p0: (f32, f32), p1: (f32, f32)) {
    if p0.1 == p1.1 {
        return;
    }
    let (direction, p0, p1) = match p0.1 < p1.1 {
        true => (1.0f32, p0, p1),
        false => (-1.0f32, p1, p0),
    };
    let slope = (p1.0 - p0.0) / (p1.1 - p0.1);
    let mut x = p0.0.max(0.0);
    let y_start = p0.1.max(0.0);
    if p0.1 < 0.0 {
        x = (p0.0 - p0.1 * slope).max(0.0);
    }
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
        let next = (x + slope * dy).max(0.0);
        let d = dy * direction;
        let (lo, hi) = if x < next { (x, next) } else { (next, x) };
        let line = row * w;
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
        x = next;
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
        path.rasterize().map(|mask| self.draw_mask(&mask, 0, 0, color))
    }
}
