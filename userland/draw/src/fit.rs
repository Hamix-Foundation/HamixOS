use alloc::vec::Vec;

use crate::Rect;

const WEIGHT_BITS: u32 = 6;
const WHOLE: u32 = 1 << WEIGHT_BITS;
const PAIR: u32 = 0x00ff_00ff;

#[derive(Clone, Copy)]
struct Sample {
    first: u32,
    second: u32,
    weight: u32,
}

pub struct Fit {
    source: (u32, u32),
    area: Rect,
    columns: Vec<Sample>,
    lines: Vec<Sample>,
}

fn samples(from: u32, to: u32) -> Vec<Sample> {
    let step = (u64::from(from) << WEIGHT_BITS) * 2;
    let sample = |at: u32| {
        let middle = (u64::from(at) * 2 + 1) * step / (u64::from(to) * 4);
        let place = middle.saturating_sub(u64::from(WHOLE / 2));
        let first = ((place >> WEIGHT_BITS) as u32).min(from - 1);
        Sample {
            first,
            second: (first + 1).min(from - 1),
            weight: place as u32 & (WHOLE - 1),
        }
    };
    (0..to).map(sample).collect()
}

const fn blend(a: u32, b: u32, weight: u32) -> u32 {
    let low = ((a & PAIR) * (WHOLE - weight) + (b & PAIR) * weight) >> WEIGHT_BITS & PAIR;
    let high = ((a >> 8 & PAIR) * (WHOLE - weight) + (b >> 8 & PAIR) * weight) >> WEIGHT_BITS & PAIR;
    low | high << 8
}

fn span(samples: &[Sample], start: u32, end: u32) -> (usize, usize) {
    let from = samples.partition_point(|s| s.second < start);
    let to = samples.partition_point(|s| s.first < end);
    (from, to.max(from))
}

impl Fit {
    pub fn new(source: (u32, u32), screen: (u32, u32)) -> Option<Self> {
        if [source.0, source.1, screen.0, screen.1].contains(&0) {
            return None;
        }
        let is_wide = u64::from(source.0) * u64::from(screen.1) >= u64::from(source.1) * u64::from(screen.0);
        let part = |of: u32, by: u32, to: u32| (u64::from(of) * u64::from(by) / u64::from(to)).max(1) as u32;
        let (width, height) = match is_wide {
            true => (screen.0, part(source.1, screen.0, source.0)),
            false => (part(source.0, screen.1, source.1), screen.1),
        };
        let area = Rect::new(
            ((screen.0 - width) / 2) as i32,
            ((screen.1 - height) / 2) as i32,
            width,
            height,
        );
        Some(Self {
            source,
            area,
            columns: samples(source.0, width),
            lines: samples(source.1, height),
        })
    }

    pub const fn area(&self) -> Rect {
        self.area
    }

    pub fn point(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let along = |at: i32, start: i32, size: u32, source: u32| {
            let inside = i64::from((at - start).clamp(0, size as i32 - 1));
            (inside * i64::from(source) / i64::from(size)) as i32
        };
        (
            along(x, self.area.x, self.area.width, self.source.0),
            along(y, self.area.y, self.area.height, self.source.1),
        )
    }

    pub fn draw(&self, pixels: &[u32], changed: Rect, mut put: impl FnMut(u32, u32, &[u32])) {
        let (width, height) = self.source;
        let changed = changed.intersect(&Rect::sized(width, height));
        if changed.is_empty() || pixels.len() < width as usize * height as usize {
            return;
        }
        let (left, top) = (changed.x as u32, changed.y as u32);
        let (from, to) = span(&self.columns, left, left + changed.width);
        let (first, last) = span(&self.lines, top, top + changed.height);
        let columns = &self.columns[from..to];
        let stretched = |line: u32, row: &mut Vec<u32>| {
            let start = line as usize * width as usize;
            let source = &pixels[start..start + width as usize];
            row.clear();
            row.extend(
                columns
                    .iter()
                    .map(|c| blend(source[c.first as usize], source[c.second as usize], c.weight)),
            );
        };
        let (mut above, mut below, mut mixed) = (Vec::new(), Vec::new(), Vec::new());
        let (mut above_is, mut below_is) = (None, None);
        for (at, line) in self.lines[first..last].iter().enumerate() {
            if above_is != Some(line.first) {
                match below_is == Some(line.first) {
                    true => {
                        core::mem::swap(&mut above, &mut below);
                        below_is = above_is;
                    }
                    false => stretched(line.first, &mut above),
                }
                above_is = Some(line.first);
            }
            if below_is != Some(line.second) {
                stretched(line.second, &mut below);
                below_is = Some(line.second);
            }
            mixed.clear();
            mixed.extend(above.iter().zip(&below).map(|(&a, &b)| blend(a, b, line.weight)));
            put(
                self.area.x as u32 + from as u32,
                self.area.y as u32 + (first + at) as u32,
                &mixed,
            );
        }
    }
}
