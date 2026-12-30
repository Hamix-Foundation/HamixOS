use alloc::vec::Vec;

use hxdraw::math::{atan2, floor, sqrt};
use hxdraw::{Color, ImageMut, Radii, Rect, Shape, row};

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

    fn fill(&self, row: &mut [Color], places: &[f32]) {
        for (color, t) in row.iter_mut().zip(places) {
            let index = ((t - self.from) * self.scale + 0.5) as i32;
            *color = self.colors[index.clamp(0, STEPS as i32 - 1) as usize];
        }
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

pub(crate) enum Run<'a> {
    Same(Color),
    Colors(&'a [Color]),
}

impl Run<'_> {
    pub fn at(&self, index: usize) -> Color {
        match self {
            Self::Same(color) => *color,
            Self::Colors(colors) => colors.get(index).copied().unwrap_or_default(),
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

    pub(crate) fn each_row(&self, area: Rect, clip: Rect, mut row_of: impl FnMut(i32, Run)) {
        let clip = area.intersect(&clip);
        if clip.is_empty() {
            return;
        }
        let (across, along) = self.wraps(area);
        let (first, end) = (clip.x, clip.x + clip.width as i32);
        let columns: Vec<f32> = (first..end).map(|x| across.of(x as f32 + 0.5)).collect();
        let mut row = alloc::vec![Color::TRANSPARENT; columns.len()];
        let mut places = alloc::vec![0.0f32; columns.len()];
        let ramp = Ramp::new(&self.stops);
        let rows = clip.y..clip.y + clip.height as i32;
        match self.shade {
            Shade::Linear { x, y } if y.abs() < 1e-6 => {
                let (length, middle) = (self.length(x, y), self.tile.width / 2.0);
                let color = |c: &f32| color_at(&self.stops, (c - middle) * x / length + 0.5);
                row.iter_mut().zip(&columns).for_each(|(out, c)| *out = color(c));
                rows.for_each(|line| row_of(line, Run::Colors(&row)));
            }
            Shade::Linear { x, y } if x.abs() < 1e-6 => {
                let (length, middle) = (self.length(x, y), self.tile.height / 2.0);
                for line in rows {
                    let at = (along.of(line as f32 + 0.5) - middle) * y / length + 0.5;
                    row_of(line, Run::Same(color_at(&self.stops, at)));
                }
            }
            Shade::Linear { x, y } => {
                let length = self.length(x, y);
                let (cx, cy) = (self.tile.width / 2.0, self.tile.height / 2.0);
                for line in rows {
                    let base = (along.of(line as f32 + 0.5) - cy) * y / length + 0.5;
                    for (place, c) in places.iter_mut().zip(&columns) {
                        *place = base + (c - cx) * x / length;
                    }
                    ramp.fill(&mut row, &places);
                    row_of(line, Run::Colors(&row));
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
                    for (place, c) in places.iter_mut().zip(&columns) {
                        let dx = (c - x) / wide;
                        *place = sqrt(dx * dx + dy * dy);
                    }
                    ramp.fill(&mut row, &places);
                    row_of(line, Run::Colors(&row));
                }
            }
            Shade::Conic { x, y, turn } => {
                for line in rows {
                    let dy = along.of(line as f32 + 0.5) - y;
                    for (place, c) in places.iter_mut().zip(&columns) {
                        let angle = atan2(c - x, -dy) / TURN - turn;
                        let part = angle - angle as i32 as f32;
                        *place = if part < 0.0 { part + 1.0 } else { part };
                    }
                    ramp.fill(&mut row, &places);
                    row_of(line, Run::Colors(&row));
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
        let mut covers = alloc::vec![0u8; clip.width as usize];
        let mut pixels = alloc::vec![0u32; clip.width as usize];
        self.each_row(area, clip, |line, run| {
            let is_whole = (top..bottom).contains(&line);
            let row = &mut target.row_mut(line as u32)[clip.x as usize..][..pixels.len()];
            if !is_whole {
                shape.covers(line, clip.x, &mut covers);
                covers.iter_mut().for_each(|c| *c = (u32::from(*c) * alpha / 255) as u8);
            }
            match run {
                Run::Same(color) if is_whole => row::tint(row, color.fade(alpha)),
                Run::Same(color) => row::tint_covered(row, color, &covers),
                Run::Colors(colors) => {
                    pixels
                        .iter_mut()
                        .zip(colors)
                        .for_each(|(pixel, color)| *pixel = color.0);
                    match is_whole {
                        true => row::blend_faded(row, &pixels, alpha),
                        false => row::blend_covered(row, &pixels, &covers),
                    }
                }
            }
        });
    }
}
