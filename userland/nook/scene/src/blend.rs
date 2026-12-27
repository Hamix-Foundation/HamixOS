use alloc::vec::Vec;

use hxdraw::math::{atan2, floor, sqrt};
use hxdraw::{Color, ImageMut, Radii, Rect, Shape};

use crate::item::{Blend, Shade, Stop};

const STEPS: usize = 512;
const TURN: f32 = core::f32::consts::TAU;

fn color_at(stops: &[Stop], at: f32) -> Color {
    let after = stops.iter().position(|s| s.at >= at);
    match after {
        Some(0) => stops[0].color,
        Some(i) => {
            let (a, b) = (stops[i - 1], stops[i]);
            let span = (b.at - a.at).max(1e-6);
            a.color.mix(b.color, ((at - a.at) / span * 256.0) as u32)
        }
        None => stops.last().map_or(Color::TRANSPARENT, |s| s.color),
    }
}

struct Ramp {
    colors: Vec<Color>,
    from: f32,
    scale: f32,
}

impl Ramp {
    fn new(stops: &[Stop]) -> Self {
        let from = stops.first().map_or(0.0, |s| s.at);
        let to = stops.last().map_or(1.0, |s| s.at);
        let span = (to - from).max(1e-6);
        let last = (STEPS - 1) as f32;
        let colors = (0..STEPS).map(|i| color_at(stops, from + span * i as f32 / last));
        Self {
            colors: colors.collect(),
            from,
            scale: last / span,
        }
    }

    fn at(&self, t: f32) -> Color {
        let index = ((t - self.from) * self.scale + 0.5) as usize;
        self.colors[index.min(STEPS - 1)]
    }
}

struct Wrap {
    start: f32,
    size: f32,
    repeats: bool,
}

impl Wrap {
    fn of(&self, position: f32) -> f32 {
        let offset = position - self.start;
        match self.repeats {
            true => offset - floor(offset / self.size) * self.size,
            false => offset,
        }
    }
}

impl Blend {
    fn wraps(&self, area: Rect) -> (Wrap, Wrap) {
        let axis = |start: i32, offset: f32, size: f32| Wrap {
            start: start as f32 + offset,
            size,
            repeats: self.repeats,
        };
        (
            axis(area.x, self.tile.x, self.tile.width),
            axis(area.y, self.tile.y, self.tile.height),
        )
    }

    fn length(&self, x: f32, y: f32) -> f32 {
        (self.tile.width * x.abs() + self.tile.height * y.abs()).max(1e-3)
    }

    pub(crate) fn each_row(&self, area: Rect, clip: Rect, mut row_of: impl FnMut(i32, &[Color])) {
        let clip = area.intersect(&clip);
        if clip.is_empty() {
            return;
        }
        let (across, along) = self.wraps(area);
        let (first, end) = (clip.x, clip.x + clip.width as i32);
        let columns: Vec<f32> = (first..end).map(|x| across.of(x as f32 + 0.5)).collect();
        let mut row: Vec<Color> = Vec::with_capacity(columns.len());
        let ramp = Ramp::new(&self.stops);
        let rows = clip.y..clip.y + clip.height as i32;
        match self.shade {
            Shade::Linear { x, y } if y.abs() < 1e-6 => {
                let (length, middle) = (self.length(x, y), self.tile.width / 2.0);
                let color = |c: &f32| color_at(&self.stops, (c - middle) * x / length + 0.5);
                row.extend(columns.iter().map(color));
                rows.for_each(|line| row_of(line, &row));
            }
            Shade::Linear { x, y } if x.abs() < 1e-6 => {
                let (length, middle) = (self.length(x, y), self.tile.height / 2.0);
                for line in rows {
                    let at = (along.of(line as f32 + 0.5) - middle) * y / length + 0.5;
                    row.clear();
                    row.resize(columns.len(), color_at(&self.stops, at));
                    row_of(line, &row);
                }
            }
            Shade::Linear { x, y } => {
                let length = self.length(x, y);
                let (cx, cy) = (self.tile.width / 2.0, self.tile.height / 2.0);
                for line in rows {
                    let base = (along.of(line as f32 + 0.5) - cy) * y / length + 0.5;
                    row.clear();
                    row.extend(columns.iter().map(|c| ramp.at(base + (c - cx) * x / length)));
                    row_of(line, &row);
                }
            }
            Shade::Radial {
                x,
                y,
                across: wide,
                along: tall,
            } => {
                let (wide, tall) = (wide.max(1e-3), tall.max(1e-3));
                for line in rows {
                    let dy = (along.of(line as f32 + 0.5) - y) / tall;
                    row.clear();
                    row.extend(columns.iter().map(|c| {
                        let dx = (c - x) / wide;
                        ramp.at(sqrt(dx * dx + dy * dy))
                    }));
                    row_of(line, &row);
                }
            }
            Shade::Conic { x, y, turn } => {
                for line in rows {
                    let dy = along.of(line as f32 + 0.5) - y;
                    row.clear();
                    row.extend(columns.iter().map(|c| {
                        let angle = atan2(c - x, -dy) / TURN - turn;
                        ramp.at(angle - floor(angle))
                    }));
                    row_of(line, &row);
                }
            }
        }
    }

    pub(crate) fn paint(&self, target: &mut ImageMut, area: Rect, corners: Radii, alpha: u32) {
        let clip = area.intersect(&target.clip());
        let shape = Shape::new(area, corners);
        let r = shape.radii;
        let (upper, lower) = (r.top_left.max(r.top_right), r.bottom_left.max(r.bottom_right));
        let (top, bottom) = (area.y + upper as i32, area.y + area.height as i32 - lower as i32);
        self.each_row(area, clip, |line, colors| {
            let is_whole = (top..bottom).contains(&line);
            let row = &mut target.row_mut(line as u32)[clip.x as usize..][..colors.len()];
            for (i, (pixel, color)) in row.iter_mut().zip(colors).enumerate() {
                let mut color = if alpha == 255 { *color } else { color.fade(alpha) };
                if !is_whole {
                    let cover = shape.coverage(clip.x + i as i32, line);
                    color = color.fade(cover * 255 / Shape::FULL);
                }
                *pixel = color.over(Color(*pixel)).0;
            }
        });
    }
}
