use alloc::vec::Vec;

use crate::color::Color;
use crate::image::ImageMut;
use crate::math::sqrt;
use crate::rect::Rect;
use crate::row;

const SAMPLES: i64 = 4;
const SUBPIXEL: i64 = 2 * SAMPLES;
const FULL: u32 = Shape::FULL;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Radii {
    pub top_left: u32,
    pub top_right: u32,
    pub bottom_right: u32,
    pub bottom_left: u32,
}

impl Radii {
    pub const fn all(radius: u32) -> Self {
        Self {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        }
    }

    pub const fn is_square(&self) -> bool {
        self.top_left == 0 && self.top_right == 0 && self.bottom_right == 0 && self.bottom_left == 0
    }

    pub fn fit(self, area: Rect) -> Self {
        let limit = area.width.min(area.height) / 2;
        Self {
            top_left: self.top_left.min(limit),
            top_right: self.top_right.min(limit),
            bottom_right: self.bottom_right.min(limit),
            bottom_left: self.bottom_left.min(limit),
        }
    }

    pub const fn shrink(self, by: u32) -> Self {
        Self {
            top_left: self.top_left.saturating_sub(by),
            top_right: self.top_right.saturating_sub(by),
            bottom_right: self.bottom_right.saturating_sub(by),
            bottom_left: self.bottom_left.saturating_sub(by),
        }
    }

    pub fn grow(self, by: u32) -> Self {
        let grown = |r: u32| if r == 0 { 0 } else { r.saturating_add(by) };
        Self {
            top_left: grown(self.top_left),
            top_right: grown(self.top_right),
            bottom_right: grown(self.bottom_right),
            bottom_left: grown(self.bottom_left),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub area: Rect,
    pub radii: Radii,
}

impl Shape {
    pub const FULL: u32 = (SAMPLES * SAMPLES) as u32;

    pub fn new(area: Rect, radii: Radii) -> Self {
        Self {
            area,
            radii: radii.fit(area),
        }
    }

    fn solid_span(&self, y: i32) -> Option<Span> {
        let a = self.area;
        let (y, top, bottom) = (i64::from(y), i64::from(a.y), a.bottom());
        if y < top || y >= bottom {
            return None;
        }
        let r = &self.radii;
        let indent = |upper: u32, lower: u32| {
            let reach = if y < top + i64::from(upper) {
                upper
            } else if y >= bottom - i64::from(lower) {
                lower
            } else {
                0
            };
            i64::from(reach)
        };
        let (left, right) = (i64::from(a.x), a.right());
        Some(Span {
            left,
            solid_from: left + indent(r.top_left, r.bottom_left),
            solid_to: right - indent(r.top_right, r.bottom_right),
            right,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Span {
    left: i64,
    solid_from: i64,
    solid_to: i64,
    right: i64,
}

impl Span {
    const fn covers(&self, x: i64) -> bool {
        x >= self.left && x < self.right
    }

    const fn solid(&self, x: i64) -> bool {
        x >= self.solid_from && x < self.solid_to
    }
}

type Chords = [i64; SAMPLES as usize];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Bend {
    centre: i64,
    chords: Chords,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Line {
    span: Span,
    left: Bend,
    right: Bend,
}

impl Bend {
    fn cover(&self, x: i64) -> u32 {
        let start = (x - self.centre) * SUBPIXEL + 1;
        let is_inside = |chord: &i64, step: i64| u32::from((start + 2 * step).abs() <= *chord);
        self.chords
            .iter()
            .map(|chord| (0..SAMPLES).map(|step| is_inside(chord, step)).sum::<u32>())
            .sum()
    }
}

impl Line {
    fn cover(&self, x: i64) -> u32 {
        match x {
            _ if !self.span.covers(x) => 0,
            _ if self.span.solid(x) => FULL,
            _ if x < self.span.solid_from => self.left.cover(x),
            _ => self.right.cover(x),
        }
    }
}

impl Shape {
    fn line(&self, y: i32) -> Option<Line> {
        let span = self.solid_span(y)?;
        let (y, top, bottom) = (i64::from(y), i64::from(self.area.y), self.area.bottom());
        let bend = |radius: i64, centre: i64| {
            let middle = if y < top + radius {
                top + radius
            } else {
                bottom - radius
            };
            let limit = (radius * SUBPIXEL) * (radius * SUBPIXEL);
            let chord = |step: usize| {
                let dy = (y - middle) * SUBPIXEL + 1 + 2 * step as i64;
                let rest = limit - dy * dy;
                if rest < 0 { -1 } else { rest.isqrt() }
            };
            Bend {
                centre,
                chords: core::array::from_fn(chord),
            }
        };
        Some(Line {
            span,
            left: bend(span.solid_from - span.left, span.solid_from),
            right: bend(span.right - span.solid_to, span.solid_to),
        })
    }

    pub fn covers(&self, y: i32, x: i32, out: &mut [u8]) {
        match self.line(y) {
            Some(line) => out
                .iter_mut()
                .zip(i64::from(x)..)
                .for_each(|(out, x)| *out = (line.cover(x) * 255 / FULL) as u8),
            None => out.fill(0),
        }
    }
}

struct Piece<'a> {
    first: i64,
    pixels: &'a mut [u32],
    covers: Option<&'a [u8]>,
}

impl ImageMut<'_> {
    fn pieces(&mut self, shape: &Shape, hole: Option<&Shape>, mut paint: impl FnMut(i32, Piece)) {
        let clip = shape.area.intersect(&self.clip());
        if clip.is_empty() {
            return;
        }
        let (first, end) = (i64::from(clip.x), clip.right());
        let mut covers = Vec::new();
        for y in clip.y..clip.y + clip.height as i32 {
            let Some(outer) = shape.line(y) else {
                continue;
            };
            let inner = hole.and_then(|h| h.line(y));
            let ends = |line: Line| {
                [
                    line.span.left,
                    line.span.solid_from,
                    line.span.solid_to,
                    line.span.right,
                ]
            };
            let [a, b, c, d] = ends(outer);
            let [e, f, g, h] = inner.map_or([end; 4], ends);
            let mut stops = [first, end, a, b, c, d, e, f, g, h].map(|x| x.clamp(first, end));
            stops.sort_unstable();
            for pair in stops.windows(2).filter(|pair| pair[0] < pair[1]) {
                let (from, to) = (pair[0], pair[1]);
                let is_whole = outer.span.solid(from);
                let is_bare = inner.is_none_or(|line| !line.span.covers(from));
                if !outer.span.covers(from) || inner.is_some_and(|line| line.span.solid(from)) {
                    continue;
                }
                let pixels = self.span(from as u32, y as u32, (to - from) as usize);
                let mask = !(is_whole && is_bare);
                if mask {
                    covers.clear();
                    covers.extend((from..to).map(|x| {
                        let gone = inner.map_or(0, |line| line.cover(x));
                        (outer.cover(x).saturating_sub(gone) * 255 / FULL) as u8
                    }));
                }
                paint(
                    y,
                    Piece {
                        first: from,
                        pixels,
                        covers: mask.then_some(&covers),
                    },
                );
            }
        }
    }

    pub fn fill_shape(&mut self, shape: Shape, hole: Option<Shape>, color_at: impl Fn(i32, i32) -> Color) {
        self.pieces(&shape, hole.as_ref(), |y, piece| {
            for (i, pixel) in piece.pixels.iter_mut().enumerate() {
                let cover = piece.covers.map_or(255, |c| c[i].into());
                if cover != 0 {
                    let color = color_at((piece.first + i as i64) as i32, y);
                    let color = if cover == 255 { color } else { color.fade(cover) };
                    *pixel = color.over(Color(*pixel)).0;
                }
            }
        });
    }

    pub fn tint_shape(&mut self, shape: Shape, hole: Option<Shape>, color: Color) {
        self.pieces(&shape, hole.as_ref(), |_, piece| match piece.covers {
            Some(covers) => row::tint_covered(piece.pixels, color, covers),
            None => row::tint(piece.pixels, color),
        });
    }

    fn soften(
        &mut self,
        clip: Rect,
        edge: &SoftEdge,
        color: Color,
        same: impl Fn(i32) -> Option<Line>,
        cover_at: impl Fn(Option<Line>, i64, u32) -> u32,
        skipped: impl Fn(i32, Option<Line>) -> (i64, i64),
    ) {
        if clip.is_empty() || color.alpha() == 0 {
            return;
        }
        let (first, end) = (i64::from(clip.x), clip.right());
        let width = clip.width as usize;
        let mut slope = Vec::new();
        let mut covers = alloc::vec![0; width];
        let mut known = None;
        for y in clip.y..clip.y + clip.height as i32 {
            let line = same(y);
            let height = SoftEdge::outside(y.into(), edge.top, edge.bottom);
            let (from, to) = skipped(y, line);
            let (from, to) = (from.clamp(first, end), to.clamp(first, end));
            let parts = match from < to {
                true => [(first, from), (to, end)],
                false => [(first, end), (end, end)],
            };
            let parts = parts.map(|(from, to)| (from - first) as usize..(to - first) as usize);
            if known != Some((height, line, from, to)) {
                edge.slope(height, &mut slope);
                for part in parts.clone() {
                    let start = first + part.start as i64;
                    for (cover, x) in covers[part].iter_mut().zip(start..) {
                        let distance = SoftEdge::outside(x, edge.left, edge.right);
                        let alpha = slope.get(distance as usize).copied().unwrap_or(0);
                        *cover = cover_at(line, x, alpha.into()) as u8;
                    }
                }
                known = Some((height, line, from, to));
            }
            let row = self.span(clip.x as u32, y as u32, width);
            for part in parts {
                row::tint_covered(&mut row[part.clone()], color, &covers[part]);
            }
        }
    }

    pub fn inner_shadow(&mut self, shape: Shape, blur: u32, color: Color, hole: Shape) {
        if hole.area.is_empty() {
            return self.tint_shape(shape, None, color);
        }
        let edge = SoftEdge::new(hole, blur);
        let calm = edge.inset.max(edge.blur);
        let (left, right) = (i64::from(hole.area.x) + calm, hole.area.right() - calm);
        let (top, bottom) = (i64::from(hole.area.y) + calm, hole.area.bottom() - calm);
        self.soften(
            shape.area.intersect(&self.clip()),
            &edge,
            color,
            |y| shape.line(y),
            |line, x, alpha| (255 - alpha) * line.map_or(0, |line| line.cover(x)) / FULL,
            |y, _| match (top..bottom).contains(&i64::from(y)) {
                true => (left, right),
                false => (0, 0),
            },
        );
    }

    pub fn soft_shadow(&mut self, shape: Shape, blur: u32, color: Color, hole: Shape) {
        let reach = i32::try_from(blur).unwrap_or(i32::MAX);
        let a = shape.area;
        let around = Rect::new(
            a.x.saturating_sub(reach),
            a.y.saturating_sub(reach),
            a.width.saturating_add(2 * blur),
            a.height.saturating_add(2 * blur),
        );
        self.soften(
            around.intersect(&self.clip()),
            &SoftEdge::new(shape, blur),
            color,
            |y| hole.line(y),
            |line, x, alpha| alpha * (FULL - line.map_or(0, |line| line.cover(x))) / FULL,
            |_, line| line.map_or((0, 0), |line| (line.span.solid_from, line.span.solid_to)),
        );
    }
}

struct SoftEdge {
    left: i64,
    top: i64,
    right: i64,
    bottom: i64,
    inset: i64,
    blur: i64,
}

impl SoftEdge {
    fn new(shape: Shape, blur: u32) -> Self {
        let a = shape.area;
        let r = &shape.radii;
        let roundest = r.top_left.max(r.top_right).max(r.bottom_right).max(r.bottom_left);
        let inset = i64::from(roundest.max(blur).min(a.width.min(a.height) / 2));
        Self {
            left: i64::from(a.x) + inset,
            top: i64::from(a.y) + inset,
            right: a.right() - inset,
            bottom: a.bottom() - inset,
            inset,
            blur: i64::from(blur.max(1)),
        }
    }

    fn outside(position: i64, start: i64, end: i64) -> i64 {
        (start - position).max(position + 1 - end).max(0)
    }

    fn slope(&self, height: i64, out: &mut Vec<u8>) {
        let reach = self.inset + self.blur;
        let (height, span) = (height as f32, 2.0 * self.blur as f32);
        out.clear();
        out.extend((0..=reach as i32).map(|across| {
            let across = across as f32;
            let distance = sqrt(across * across + height * height);
            let t = ((reach as f32 - distance) / span).clamp(0.0, 1.0);
            (t * t * (3.0 - 2.0 * t) * 255.0) as i32 as u8
        }));
    }
}
