use alloc::vec::Vec;

use crate::image::{Image, ImageMut};
use crate::rect::Rect;
use crate::row;

const POINT: u32 = 16;
const LOW_PAIR: u32 = 0x00ff_00ff;

struct Steps {
    step: u64,
    start: i32,
    last: u32,
}

impl Steps {
    fn new(source: u32, start: i32, length: u32) -> Self {
        Self {
            step: (u64::from(source) << POINT) / u64::from(length.max(1)),
            start,
            last: source.saturating_sub(1),
        }
    }

    fn at(&self, place: i32) -> u32 {
        let offset = i64::from(place) - i64::from(self.start);
        let middle = offset.max(0) as u64 * self.step + self.step / 2;
        ((middle >> POINT) as u32).min(self.last)
    }
}

impl ImageMut<'_> {
    pub fn stretch(&mut self, source: &Image, to: Rect, cover: u32) {
        let shown = to.intersect(&self.clip());
        let (width, height) = source.size();
        if shown.is_empty() || width == 0 || height == 0 || cover == 0 {
            return;
        }
        let length = shown.width as usize;
        let rows = Steps::new(height, to.y, to.height);
        if (width, height) == (to.width, to.height) {
            for y in shown.y..shown.y + shown.height as i32 {
                let from = source.row((y - to.y) as u32, (shown.x - to.x) as u32, length);
                row::blend_faded(self.span(shown.x as u32, y as u32, length), from, cover);
            }
            return;
        }
        let columns = Steps::new(width, to.x, to.width);
        let places: Vec<u32> = (0..shown.width as i32).map(|x| columns.at(shown.x + x)).collect();
        let mut line: Vec<u32> = Vec::with_capacity(length);
        let mut taken = None;
        for y in shown.y..shown.y + shown.height as i32 {
            let wanted = rows.at(y);
            if taken.replace(wanted) != Some(wanted) {
                let from = source.row(wanted, 0, width as usize);
                line.clear();
                line.extend(places.iter().map(|&x| from[x as usize]));
            }
            row::blend_faded(self.span(shown.x as u32, y as u32, length), &line, cover);
        }
    }
}

const MOST_SAMPLES: usize = 16;

struct Part {
    start: usize,
    end: usize,
    step: usize,
}

impl Part {
    fn sampled(&self) -> usize {
        (self.end - self.start).div_ceil(self.step)
    }
}

fn parts(from: u32, to: u32) -> Vec<Part> {
    let edge = |at: u32| (u64::from(at) * u64::from(from) / u64::from(to.max(1))) as usize;
    let part = |at: u32| {
        let start = edge(at);
        let end = edge(at + 1).max(start + 1).min(from as usize);
        let step = (end - start).div_ceil(MOST_SAMPLES).max(1);
        Part { start, end, step }
    };
    (0..to).map(part).collect()
}

const fn averaged(pair: u32, share: u32) -> u32 {
    let low = ((pair & 0xffff) * share) >> POINT;
    let high = ((pair >> POINT) * share) >> POINT;
    low | high << POINT
}

pub fn shrink(source: &Image, width: u32, height: u32, out: &mut Vec<u32>) {
    let (from_width, from_height) = source.size();
    let columns = parts(from_width, width);
    let mut sums: Vec<(u32, u32)> = Vec::new();
    for lines in parts(from_height, height) {
        sums.clear();
        sums.resize(columns.len(), (0, 0));
        for line in (lines.start..lines.end).step_by(lines.step) {
            let row = source.row(line as u32, 0, from_width as usize);
            for (sum, column) in sums.iter_mut().zip(&columns) {
                for &pixel in row[column.start..column.end].iter().step_by(column.step) {
                    sum.0 += pixel & LOW_PAIR;
                    sum.1 += pixel >> 8 & LOW_PAIR;
                }
            }
        }
        let tall = lines.sampled();
        out.extend(sums.iter().zip(&columns).map(|(&(low, high), column)| {
            let count = (column.sampled() * tall).max(1) as u32;
            let share = (1u32 << POINT).div_ceil(count);
            averaged(low, share) | averaged(high, share) << 8
        }));
    }
}
