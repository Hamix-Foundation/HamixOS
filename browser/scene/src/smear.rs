use alloc::vec::Vec;

use hxdraw::math::sqrt;
use hxdraw::row;

const PASSES: u32 = 3;
const CHANNELS: usize = 4;
const HALVED_FROM: u32 = 4;
const QUARTERED_FROM: u32 = 8;
const EIGHTH_FROM: u32 = 24;

fn shrinks_by(reach: u32) -> usize {
    match reach {
        ..HALVED_FROM => 1,
        HALVED_FROM..QUARTERED_FROM => 2,
        QUARTERED_FROM..EIGHTH_FROM => 4,
        _ => 8,
    }
}

fn reaches(reach: u32, by: usize) -> [usize; PASSES as usize] {
    let spread = |reach: f32| (2.0 * reach + 1.0) * (2.0 * reach + 1.0) - 1.0;
    let wanted = spread(reach as f32) / (by * by) as f32;
    let least = ((sqrt(wanted + 1.0) - 1.0) / 2.0) as u32;
    let (small, large) = (spread(least as f32), spread(least as f32 + 1.0));
    let grown = ((wanted - small) * PASSES as f32 / (large - small) + 0.5) as u32;
    core::array::from_fn(|pass| (least + u32::from((pass as u32) < grown)) as usize)
}

struct Share {
    half: u16,
    factor: u32,
}

impl Share {
    fn new(span: usize) -> Self {
        Self {
            half: (span / 2) as u16,
            factor: (1u32 << 16).div_ceil(span as u32),
        }
    }

    #[inline(always)]
    fn of(&self, sum: u16) -> u8 {
        ((u32::from(sum.wrapping_add(self.half)) * u32::from(self.factor as u16)) >> 16) as u8
    }
}

fn change(sums: &mut [u16], row: &[u32], by: impl Fn(u16, u16) -> u16) {
    for (sums, pixel) in sums.as_chunks_mut::<CHANNELS>().0.iter_mut().zip(row) {
        let bytes = pixel.to_le_bytes();
        for (sum, byte) in sums.iter_mut().zip(bytes) {
            *sum = by(*sum, byte.into());
        }
    }
}

fn smear_columns(from: &[u32], to: &mut [u32], width: usize, reach: usize, sums: &mut Vec<u16>) {
    if reach == 0 {
        return to.copy_from_slice(from);
    }
    let share = Share::new(2 * reach + 1);
    let row = |line: usize| from.get(line * width..(line + 1) * width);
    sums.clear();
    sums.resize(width * CHANNELS, 0);
    for line in 0..reach {
        row(line)
            .into_iter()
            .for_each(|row| change(sums, row, u16::wrapping_add));
    }
    for (line, out) in to.chunks_exact_mut(width).enumerate() {
        if let Some(next) = row(line + reach) {
            change(sums, next, u16::wrapping_add);
        }
        for (pixel, sums) in out.iter_mut().zip(sums.as_chunks::<CHANNELS>().0) {
            *pixel = u32::from_le_bytes(sums.map(|sum| share.of(sum)));
        }
        if let Some(gone) = line.checked_sub(reach).and_then(row) {
            change(sums, gone, u16::wrapping_sub);
        }
    }
}

fn turn(from: &[u32], to: &mut [u32], width: usize, height: usize) {
    const TILE: usize = 16;
    for top in (0..height).step_by(TILE) {
        for left in (0..width).step_by(TILE) {
            for line in top..(top + TILE).min(height) {
                let row = &from[line * width..][..width];
                for column in left..(left + TILE).min(width) {
                    to[column * height + line] = row[column];
                }
            }
        }
    }
}

fn smear_small(pixels: &mut Vec<u32>, (width, height): (usize, usize), reaches: [usize; PASSES as usize]) {
    let mut other = alloc::vec![0; pixels.len()];
    let mut sums = Vec::new();
    for (width, height) in [(width, height), (height, width)] {
        for reach in reaches {
            smear_columns(pixels, &mut other, width, reach, &mut sums);
            core::mem::swap(pixels, &mut other);
        }
        turn(pixels, &mut other, width, height);
        core::mem::swap(pixels, &mut other);
    }
}

const EVEN: u32 = 0x00ff_00ff;
const LANE: u64 = 0x0001_0001_0001_0001;

const fn widened(pixel: u32) -> u64 {
    (pixel & EVEN) as u64 | ((pixel >> 8 & EVEN) as u64) << 32
}

const fn narrowed(lanes: u64) -> u32 {
    let lanes = lanes & (0xff * LANE);
    lanes as u32 | ((lanes >> 32) as u32) << 8
}

fn shrink(pixels: &[u32], (width, height): (usize, usize), by: usize) -> (Vec<u32>, (usize, usize)) {
    let small = (width.div_ceil(by), height.div_ceil(by));
    let mut out = Vec::with_capacity(small.0 * small.1);
    let mut sums = Vec::with_capacity(small.0);
    let shift = 2 * by.trailing_zeros();
    let half = LANE << (shift - 1);
    for rows in pixels.chunks(width * by) {
        sums.clear();
        sums.resize(small.0, half);
        for row in rows.chunks_exact(width) {
            for (sum, group) in sums.iter_mut().zip(row.chunks(by)) {
                *sum += group.iter().map(|p| widened(*p)).sum::<u64>();
            }
        }
        out.extend(sums.iter().map(|sum| narrowed(*sum >> shift)));
    }
    (out, small)
}

struct Between {
    near: usize,
    far: usize,
    weight: u32,
}

fn between(at: usize, by: usize, count: usize) -> Between {
    let place = (2 * at + 1) * 128 / by;
    let shifted = place.saturating_sub(128);
    let near = (shifted / 256).min(count - 1);
    Between {
        near,
        far: (near + 1).min(count - 1),
        weight: (shifted % 256) as u32,
    }
}

fn enlarge(small: &[u32], (small_width, small_height): (usize, usize), pixels: &mut [u32], width: usize, by: usize) {
    let columns: Vec<Between> = (0..width).map(|x| between(x, by, small_width)).collect();
    let load = |into: &mut [u32], line: usize| {
        let row = &small[line * small_width..][..small_width];
        for (pixel, column) in into.iter_mut().zip(&columns) {
            let (near, far) = (hxdraw::Color(row[column.near]), hxdraw::Color(row[column.far]));
            *pixel = near.mix(far, column.weight).0;
        }
    };
    let mut upper = alloc::vec![0; width];
    let mut lower = upper.clone();
    let mut loaded = None;
    for (line, out) in pixels.chunks_exact_mut(width).enumerate() {
        let place = between(line, by, small_height);
        if loaded.replace(place.near) != Some(place.near) {
            load(&mut upper, place.near);
            load(&mut lower, place.far);
        }
        row::mix(out, &upper, &lower, place.weight);
    }
}

pub fn smear(pixels: &mut Vec<u32>, (width, height): (usize, usize), blur: u32) {
    let reach = blur.div_ceil(2).max(1);
    let by = shrinks_by(reach);
    if by == 1 {
        return smear_small(pixels, (width, height), [reach as usize; PASSES as usize]);
    }
    let (mut small, size) = shrink(pixels, (width, height), by);
    smear_small(&mut small, size, reaches(reach, by));
    enlarge(&small, size, pixels, width, by);
}
