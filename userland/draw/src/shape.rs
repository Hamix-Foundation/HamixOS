use crate::color::Color;
use crate::image::ImageMut;
use crate::rect::Rect;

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

struct Corner {
    centre_x: i64,
    centre_y: i64,
    radius: i64,
}

impl Shape {
    pub const FULL: u32 = (SAMPLES * SAMPLES) as u32;

    pub fn new(area: Rect, radii: Radii) -> Self {
        Self {
            area,
            radii: radii.fit(area),
        }
    }

    fn corner(&self, x: i32, y: i32) -> Option<Corner> {
        let a = self.area;
        let (x, y) = (i64::from(x), i64::from(y));
        let (left, top, right, bottom) = (i64::from(a.x), i64::from(a.y), a.right(), a.bottom());
        let r = &self.radii;
        let candidates = [
            (
                r.top_left,
                x < left + i64::from(r.top_left) && y < top + i64::from(r.top_left),
                true,
                true,
            ),
            (
                r.top_right,
                x >= right - i64::from(r.top_right) && y < top + i64::from(r.top_right),
                false,
                true,
            ),
            (
                r.bottom_right,
                x >= right - i64::from(r.bottom_right) && y >= bottom - i64::from(r.bottom_right),
                false,
                false,
            ),
            (
                r.bottom_left,
                x < left + i64::from(r.bottom_left) && y >= bottom - i64::from(r.bottom_left),
                true,
                false,
            ),
        ];
        let (radius, _, on_left, on_top) = candidates
            .into_iter()
            .find(|&(radius, inside, ..)| radius > 0 && inside)?;
        let radius = i64::from(radius);
        Some(Corner {
            centre_x: if on_left { left + radius } else { right - radius },
            centre_y: if on_top { top + radius } else { bottom - radius },
            radius,
        })
    }

    pub fn coverage(&self, x: i32, y: i32) -> u32 {
        if !self.area.contains(x, y) {
            return 0;
        }
        let Some(corner) = self.corner(x, y) else {
            return FULL;
        };
        let limit = (corner.radius * SUBPIXEL) * (corner.radius * SUBPIXEL);
        let mut inside = 0;
        for sy in 0..SAMPLES {
            let dy = i64::from(y) * SUBPIXEL + 1 + 2 * sy - corner.centre_y * SUBPIXEL;
            for sx in 0..SAMPLES {
                let dx = i64::from(x) * SUBPIXEL + 1 + 2 * sx - corner.centre_x * SUBPIXEL;
                if dx * dx + dy * dy <= limit {
                    inside += 1;
                }
            }
        }
        inside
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

#[derive(Clone, Copy)]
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

fn cover_at(shape: &Shape, span: Span, x: i32, y: i32) -> u32 {
    match span.solid(i64::from(x)) {
        true => FULL,
        false => shape.coverage(x, y),
    }
}

const DISTANCE_UNIT: i64 = 16;
const FADE_ONE: i64 = 1 << 12;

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

    fn alpha(&self, x: i64, y: i64) -> u32 {
        let dx = Self::outside(x, self.left, self.right);
        let dy = Self::outside(y, self.top, self.bottom);
        let distance = match dx == 0 || dy == 0 {
            true => (dx + dy) * DISTANCE_UNIT,
            false => ((dx * dx + dy * dy) * DISTANCE_UNIT * DISTANCE_UNIT).isqrt(),
        };
        let depth = (self.inset + self.blur) * DISTANCE_UNIT - distance;
        let span = 2 * self.blur * DISTANCE_UNIT;
        let t = depth.clamp(0, span) * FADE_ONE / span;
        let smooth = t * t / FADE_ONE * (3 * FADE_ONE - 2 * t) / FADE_ONE;
        (smooth * 255 / FADE_ONE) as u32
    }
}

impl ImageMut<'_> {
    pub fn fill_shape(&mut self, shape: Shape, hole: Option<Shape>, color_at: impl Fn(i32, i32) -> Color) {
        let clip = shape.area.intersect(&self.clip());
        if clip.is_empty() {
            return;
        }
        let (first, end) = (i64::from(clip.x), i64::from(clip.x) + i64::from(clip.width));
        for y in clip.y..clip.y + clip.height as i32 {
            let Some(outer) = shape.solid_span(y) else {
                continue;
            };
            let inner = hole.and_then(|h| h.solid_span(y).map(|span| (h, span)));
            let skipped = match inner {
                Some((_, span)) if span.solid_from < span.solid_to => {
                    span.solid_from.clamp(first, end)..span.solid_to.clamp(first, end)
                }
                _ => end..end,
            };
            let row = self.span(clip.x as u32, y as u32, clip.width as usize);
            for x in (first..skipped.start).chain(skipped.end.max(first)..end) {
                let x = x as i32;
                let mut cover = cover_at(&shape, outer, x, y);
                if let Some((h, span)) = inner
                    && span.covers(i64::from(x))
                {
                    cover = cover.saturating_sub(cover_at(&h, span, x, y));
                }
                if cover == 0 {
                    continue;
                }
                let pixel = &mut row[(i64::from(x) - first) as usize];
                let color = match cover {
                    FULL => color_at(x, y),
                    partial => color_at(x, y).fade(partial * 255 / FULL),
                };
                *pixel = color.over(Color(*pixel)).0;
            }
        }
    }

    pub fn inner_shadow(&mut self, shape: Shape, blur: u32, color: Color, hole: Shape) {
        if hole.area.is_empty() {
            return self.fill_shape(shape, None, |_, _| color);
        }
        let edge = SoftEdge::new(hole, blur);
        let clip = shape.area.intersect(&self.clip());
        let (first, end) = (i64::from(clip.x), clip.right());
        let calm = edge.inset.max(edge.blur);
        let (left, right) = (i64::from(hole.area.x) + calm, hole.area.right() - calm);
        let (top, bottom) = (i64::from(hole.area.y) + calm, hole.area.bottom() - calm);
        for y in clip.y..clip.y + clip.height as i32 {
            let Some(outer) = shape.solid_span(y) else {
                continue;
            };
            let is_calm = left < right && (top..bottom).contains(&i64::from(y));
            let skipped = match is_calm {
                true => left.clamp(first, end)..right.clamp(first, end),
                false => end..end,
            };
            let row = self.span(clip.x as u32, y as u32, clip.width as usize);
            for x in (first..skipped.start).chain(skipped.end..end) {
                let lit = 255 - edge.alpha(x, i64::from(y));
                let alpha = lit * cover_at(&shape, outer, x as i32, y) / FULL;
                if alpha != 0 {
                    let pixel = &mut row[(x - first) as usize];
                    *pixel = color.fade(alpha).over(Color(*pixel)).0;
                }
            }
        }
    }

    pub fn soft_shadow(&mut self, shape: Shape, blur: u32, color: Color, hole: Shape) {
        let edge = SoftEdge::new(shape, blur);
        let reach = i32::try_from(blur).unwrap_or(i32::MAX);
        let a = shape.area;
        let clip = Rect::new(
            a.x.saturating_sub(reach),
            a.y.saturating_sub(reach),
            a.width.saturating_add(2 * blur),
            a.height.saturating_add(2 * blur),
        )
        .intersect(&self.clip());
        let (first, end) = (i64::from(clip.x), clip.right());
        for y in clip.y..clip.y + clip.height as i32 {
            let covered = hole.solid_span(y);
            let skipped = match covered {
                Some(span) if span.solid_from < span.solid_to => {
                    span.solid_from.clamp(first, end)..span.solid_to.clamp(first, end)
                }
                _ => end..end,
            };
            let row = self.span(clip.x as u32, y as u32, clip.width as usize);
            let straight = edge.alpha(edge.left, i64::from(y));
            for x in (first..skipped.start).chain(skipped.end..end) {
                let open = match covered {
                    Some(span) if span.covers(x) => FULL - cover_at(&hole, span, x as i32, y),
                    _ => FULL,
                };
                let faded = match x >= edge.left && x < edge.right {
                    true => straight,
                    false => edge.alpha(x, i64::from(y)),
                };
                let alpha = faded * open / FULL;
                if alpha != 0 {
                    let pixel = &mut row[(x - first) as usize];
                    *pixel = color.fade(alpha).over(Color(*pixel)).0;
                }
            }
        }
    }
}
