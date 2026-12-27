use alloc::vec;
use alloc::vec::Vec;

use super::bits::Coder;
use super::tables::{AC_STEPS, DC_STEPS, SMALL_MODES, TOKEN_UPDATES, TOKENS, Tokens};
use crate::{Bitmap, ImageError, area, opaque};

const START_CODE: [u8; 3] = [0x9d, 0x01, 0x2a];
const FRAME_TAG: usize = 10;
const BANDS: [usize; 17] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7, 0];
const ZIGZAG: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
const EXTRA: [(i32, &[u8]); 6] = [
    (5, &[159]),
    (7, &[165, 145]),
    (11, &[173, 148, 140]),
    (19, &[176, 155, 140, 135]),
    (35, &[180, 157, 141, 134, 130]),
    (67, &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129]),
];
const STRIDE: usize = 32;
const NO_ABOVE: u8 = 127;
const NO_LEFT: u8 = 129;
const MAX_FILTER: i32 = 63;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Whole {
    #[default]
    Dc,
    Vertical,
    Horizontal,
    Motion,
}

type Small = u8;
const SMALL_DC: Small = 0;
const SMALL_MOTION: Small = 1;
const SMALL_VERTICAL: Small = 2;
const SMALL_HORIZONTAL: Small = 3;

pub fn size(data: &[u8]) -> Result<(u32, u32), ImageError> {
    let head: &[u8; FRAME_TAG] = data.first_chunk().ok_or(ImageError::Truncated)?;
    if head[0] & 1 == 1 || head[3..6] != START_CODE {
        return Err(ImageError::Malformed);
    }
    let edge = |a: u8, b: u8| u32::from(u16::from_le_bytes([a, b]) & 0x3fff);
    Ok((edge(head[6], head[7]), edge(head[8], head[9])))
}

#[derive(Clone, Copy, Default)]
struct Steps {
    luma: [i32; 2],
    second: [i32; 2],
    chroma: [i32; 2],
}

#[derive(Default)]
struct Segments {
    is_on: bool,
    has_map: bool,
    is_absolute: bool,
    steps: [i32; 4],
    filters: [i32; 4],
    chances: [u8; 3],
}

impl Segments {
    fn read(coder: &mut Coder) -> Self {
        let mut segments = Self {
            chances: [255; 3],
            ..Self::default()
        };
        segments.is_on = coder.flag();
        if !segments.is_on {
            return segments;
        }
        segments.has_map = coder.flag();
        if coder.flag() {
            segments.is_absolute = coder.flag();
            segments.steps = core::array::from_fn(|_| coder.optional(7).unwrap_or(0));
            segments.filters = core::array::from_fn(|_| coder.optional(6).unwrap_or(0));
        }
        if segments.has_map {
            segments.chances = core::array::from_fn(|_| if coder.flag() { coder.number(8) as u8 } else { 255 });
        }
        segments
    }

    fn pick(&self, coder: &mut Coder) -> usize {
        if !self.has_map {
            return 0;
        }
        match coder.bit(self.chances[0]) {
            false => usize::from(coder.bit(self.chances[1])),
            true => 2 + usize::from(coder.bit(self.chances[2])),
        }
    }

    const fn adjusted(&self, base: i32, own: i32) -> i32 {
        match (self.is_on, self.is_absolute) {
            (false, _) => base,
            (true, true) => own,
            (true, false) => base + own,
        }
    }
}

struct Filter {
    is_simple: bool,
    level: i32,
    sharpness: i32,
    small_change: i32,
    base_change: i32,
}

impl Filter {
    fn read(coder: &mut Coder) -> Self {
        let mut filter = Self {
            is_simple: coder.flag(),
            level: coder.number(6),
            sharpness: coder.number(3),
            small_change: 0,
            base_change: 0,
        };
        if coder.flag() && coder.flag() {
            let changes: [i32; 8] = core::array::from_fn(|_| coder.optional(6).unwrap_or(0));
            filter.base_change = changes[0];
            filter.small_change = changes[4];
        }
        filter
    }

    fn limits(&self, segments: &Segments, segment: usize, is_split: bool) -> Limits {
        let level = segments
            .adjusted(self.level, segments.filters[segment])
            .clamp(0, MAX_FILTER);
        let change = self.base_change + if is_split { self.small_change } else { 0 };
        let level = (level + change).clamp(0, MAX_FILTER);
        let mut inner = level;
        if self.sharpness > 0 {
            inner = (inner >> if self.sharpness > 4 { 2 } else { 1 }).min(9 - self.sharpness);
        }
        let inner = inner.max(1);
        Limits {
            level,
            inner,
            edge: 2 * level + inner,
            steep: i32::from(level >= 15) + i32::from(level >= 40),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Limits {
    level: i32,
    inner: i32,
    edge: i32,
    steep: i32,
}

fn read_steps(coder: &mut Coder, segments: &Segments) -> [Steps; 4] {
    let base = coder.number(7);
    let [luma_dc, second_dc, second_ac, chroma_dc, chroma_ac] =
        core::array::from_fn(|_| coder.optional(4).unwrap_or(0));
    core::array::from_fn(|segment| {
        let level = segments.adjusted(base, segments.steps[segment]);
        let dc = |change: i32| DC_STEPS[(level + change).clamp(0, 127) as usize];
        let ac = |change: i32| AC_STEPS[(level + change).clamp(0, 127) as usize];
        Steps {
            luma: [dc(luma_dc), ac(0)],
            second: [2 * dc(second_dc), (ac(second_ac) * 155 / 100).max(8)],
            chroma: [dc(chroma_dc).min(132), ac(chroma_ac)],
        }
    })
}

fn read_token(coder: &mut Coder, chances: &[u8; 11]) -> i32 {
    if !coder.bit(chances[3]) {
        return match coder.bit(chances[4]) {
            false => 2,
            true => 3 + i32::from(coder.bit(chances[5])),
        };
    }
    let kind = match coder.bit(chances[6]) {
        false => usize::from(coder.bit(chances[7])),
        true => {
            let high = usize::from(coder.bit(chances[8]));
            2 + 2 * high + usize::from(coder.bit(chances[9 + high]))
        }
    };
    let (base, bits) = EXTRA[kind];
    base + bits
        .iter()
        .fold(0, |value, chance| value << 1 | i32::from(coder.bit(*chance)))
}

fn read_block(
    coder: &mut Coder,
    tokens: &[[[u8; 11]; 3]; 8],
    near: u8,
    first: usize,
    steps: [i32; 2],
    out: &mut [i32; 16],
) -> bool {
    let mut at = first;
    let mut chances = &tokens[BANDS[at]][usize::from(near)];
    while at < 16 {
        if !coder.bit(chances[0]) {
            return at > first;
        }
        while !coder.bit(chances[1]) {
            at += 1;
            if at == 16 {
                return true;
            }
            chances = &tokens[BANDS[at]][0];
        }
        let next = &tokens[BANDS[at + 1]];
        let size = match coder.bit(chances[2]) {
            false => {
                chances = &next[1];
                1
            }
            true => {
                let size = read_token(coder, chances);
                chances = &next[2];
                size
            }
        };
        let value = if coder.flag() { -size } else { size };
        out[ZIGZAG[at]] = bounded(value.saturating_mul(steps[usize::from(at > 0)]));
        at += 1;
    }
    true
}

const fn bounded(value: i32) -> i32 {
    if value < i16::MIN as i32 {
        i16::MIN as i32
    } else if value > i16::MAX as i32 {
        i16::MAX as i32
    } else {
        value
    }
}

fn spread_second(input: &[i32; 16]) -> [i32; 16] {
    let mut half = [0i32; 16];
    for i in 0..4 {
        let (a, b) = (input[i] + input[12 + i], input[4 + i] + input[8 + i]);
        let (c, d) = (input[4 + i] - input[8 + i], input[i] - input[12 + i]);
        (half[i], half[4 + i], half[8 + i], half[12 + i]) = (a + b, c + d, a - b, d - c);
    }
    let mut out = [0i32; 16];
    for (row, out) in half.as_chunks::<4>().0.iter().zip(out.as_chunks_mut::<4>().0) {
        let (a, b, c, d) = (row[0] + row[3], row[1] + row[2], row[1] - row[2], row[0] - row[3]);
        *out = [(a + b + 3) >> 3, (c + d + 3) >> 3, (a - b + 3) >> 3, (d - c + 3) >> 3].map(bounded);
    }
    out
}

const fn widened(value: i32) -> i32 {
    value + ((value * 20091) >> 16)
}

const fn narrowed(value: i32) -> i32 {
    (value * 35468) >> 16
}

const fn rotated(a: i32, b: i32) -> (i32, i32) {
    (narrowed(a) - widened(b), widened(a) + narrowed(b))
}

fn add_block(coefficients: &[i32; 16], area: &mut [u8], at: usize) {
    let mut half = [0i32; 16];
    for i in 0..4 {
        let (a, b) = (
            coefficients[i] + coefficients[8 + i],
            coefficients[i] - coefficients[8 + i],
        );
        let (c, d) = rotated(coefficients[4 + i], coefficients[12 + i]);
        [half[i], half[4 + i], half[8 + i], half[12 + i]] = [a + d, b + c, b - c, a - d].map(bounded);
    }
    for (y, row) in half.as_chunks::<4>().0.iter().enumerate() {
        let (a, b) = (row[0] + row[2], row[0] - row[2]);
        let (c, d) = rotated(row[1], row[3]);
        let line = &mut area[at + y * STRIDE..][..4];
        for (pixel, change) in line.iter_mut().zip([a + d, b + c, b - c, a - d]) {
            *pixel = (i32::from(*pixel) + ((change + 4) >> 3)).clamp(0, 255) as u8;
        }
    }
}

fn predict_whole(area: &mut [u8], edge: usize, mode: Whole, has_above: bool, has_left: bool) {
    let start = STRIDE + 1;
    let above: [u8; 16] = core::array::from_fn(|i| area[1 + i]);
    let corner = i32::from(area[0]);
    match mode {
        Whole::Dc => {
            let above_sum: u32 = above[..edge].iter().map(|v| u32::from(*v)).sum();
            let left_sum: u32 = (0..edge).map(|y| u32::from(area[start + y * STRIDE - 1])).sum();
            let half = edge as u32;
            let value = match (has_above, has_left) {
                (true, true) => (above_sum + left_sum + half) / (2 * half),
                (true, false) => (above_sum + half / 2) / half,
                (false, true) => (left_sum + half / 2) / half,
                (false, false) => 128,
            };
            for y in 0..edge {
                area[start + y * STRIDE..][..edge].fill(value as u8);
            }
        }
        Whole::Vertical => {
            for y in 0..edge {
                area[start + y * STRIDE..][..edge].copy_from_slice(&above[..edge]);
            }
        }
        Whole::Horizontal => {
            for y in 0..edge {
                let left = area[start + y * STRIDE - 1];
                area[start + y * STRIDE..][..edge].fill(left);
            }
        }
        Whole::Motion => {
            for y in 0..edge {
                let left = i32::from(area[start + y * STRIDE - 1]) - corner;
                let row = &mut area[start + y * STRIDE..][..edge];
                for (pixel, above) in row.iter_mut().zip(&above) {
                    *pixel = (left + i32::from(*above)).clamp(0, 255) as u8;
                }
            }
        }
    }
}

fn predict_small(area: &mut [u8], at: usize, mode: Small) {
    let edge: [i32; 13] = core::array::from_fn(|i| {
        let place = match i {
            0..4 => at + (3 - i) * STRIDE - 1,
            _ => at - STRIDE + i - 5,
        };
        i32::from(area[place])
    });
    let two = |i: usize| (edge[i] + edge[i + 1] + 1) >> 1;
    let three = |i: usize| (edge[i - 1] + 2 * edge[i] + edge[i + 1] + 2) >> 2;
    let left_end = (edge[1] + 3 * edge[0] + 2) >> 2;
    let mut fill = |value: &dyn Fn(usize, usize) -> i32| {
        for y in 0..4 {
            for x in 0..4 {
                area[at + y * STRIDE + x] = value(x, y) as u8;
            }
        }
    };
    match mode {
        SMALL_DC => {
            let sum: i32 = edge[..4].iter().chain(&edge[5..9]).sum();
            fill(&|_, _| (sum + 4) >> 3);
        }
        SMALL_MOTION => fill(&|x, y| (edge[3 - y] + edge[5 + x] - edge[4]).clamp(0, 255)),
        SMALL_VERTICAL => fill(&|x, _| three(5 + x)),
        SMALL_HORIZONTAL => fill(&|_, y| if y == 3 { left_end } else { three(3 - y) }),
        4 => fill(&|x, y| match x + y {
            6 => (edge[11] + 3 * edge[12] + 2) >> 2,
            far => three(6 + far),
        }),
        5 => fill(&|x, y| three(4 + x - y)),
        6 => fill(&|x, y| match (2 * x + 1).checked_sub(y) {
            Some(far) if far % 2 == 1 => two(4 + far / 2),
            Some(far) => three(4 + far / 2),
            None => three(5 + 2 * x - y),
        }),
        7 => fill(&|x, y| match (x, y) {
            (3, 2) => three(10),
            (3, 3) => three(11),
            _ if y % 2 == 0 => two(5 + x + y / 2),
            _ => three(6 + x + y / 2),
        }),
        8 => fill(&|x, y| match (2 * y + 1).checked_sub(x) {
            Some(far) if far % 2 == 1 => two(3 - far / 2),
            Some(far) => three(4 - far / 2),
            None => three(3 + x - 2 * y),
        }),
        _ => fill(&|x, y| match x + 2 * y {
            6.. => edge[0],
            5 => left_end,
            far if far % 2 == 0 => two(2 - far / 2),
            far => three(2 - far / 2),
        }),
    }
}

struct Plane {
    stride: usize,
    pixels: Vec<u8>,
}

impl Plane {
    fn new(across: usize, down: usize, edge: usize) -> Self {
        Self {
            stride: across * edge,
            pixels: vec![0; across * down * edge * edge],
        }
    }

    fn load_edges(&self, area: &mut [u8], (column, row): (usize, usize), edge: usize) {
        let start = row * edge * self.stride + column * edge;
        match row {
            0 => area[..=edge].fill(NO_ABOVE),
            _ => {
                let above = start - self.stride;
                area[1..=edge].copy_from_slice(&self.pixels[above..][..edge]);
                area[0] = if column > 0 { self.pixels[above - 1] } else { NO_LEFT };
            }
        }
        for y in 0..edge {
            area[(y + 1) * STRIDE] = match column {
                0 => NO_LEFT,
                _ => self.pixels[start + y * self.stride - 1],
            };
        }
    }

    fn store(&mut self, area: &[u8], (column, row): (usize, usize), edge: usize) {
        let start = row * edge * self.stride + column * edge;
        for y in 0..edge {
            let from = &area[(y + 1) * STRIDE + 1..][..edge];
            self.pixels[start + y * self.stride..][..edge].copy_from_slice(from);
        }
    }

    fn ahead(&self, column: usize, row: usize, across: usize) -> [u8; 4] {
        if row == 0 {
            return [NO_ABOVE; 4];
        }
        let from = (row * 16 - 1) * self.stride + column * 16 + 16;
        match column + 1 < across {
            true => core::array::from_fn(|i| self.pixels[from + i]),
            false => [self.pixels[from - 1]; 4],
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Near {
    modes: [Small; 4],
    luma: [u8; 4],
    chroma: [[u8; 2]; 2],
    second: u8,
}

struct Block {
    segment: usize,
    is_skipped: bool,
    whole: Option<Whole>,
    small: [Small; 16],
    chroma: Whole,
}

fn read_modes(coder: &mut Coder, segments: &Segments, skip: Option<u8>, above: &mut Near, left: &mut Near) -> Block {
    let segment = segments.pick(coder);
    let is_skipped = skip.is_some_and(|chance| coder.bit(chance));
    let mut small = [SMALL_DC; 16];
    let whole = match coder.bit(145) {
        false => None,
        true => Some(match coder.bit(156) {
            false if coder.bit(163) => Whole::Vertical,
            false => Whole::Dc,
            true if coder.bit(128) => Whole::Motion,
            true => Whole::Horizontal,
        }),
    };
    match whole {
        None => {
            for (at, mode) in small.iter_mut().enumerate() {
                let (above, left) = (&mut above.modes[at % 4], &mut left.modes[at / 4]);
                *mode = read_small(coder, &SMALL_MODES[usize::from(*above)][usize::from(*left)]);
                (*above, *left) = (*mode, *mode);
            }
        }
        Some(whole) => {
            let mode = match whole {
                Whole::Dc => SMALL_DC,
                Whole::Vertical => SMALL_VERTICAL,
                Whole::Horizontal => SMALL_HORIZONTAL,
                Whole::Motion => SMALL_MOTION,
            };
            (above.modes, left.modes) = ([mode; 4], [mode; 4]);
        }
    }
    let chroma = if !coder.bit(142) {
        Whole::Dc
    } else if !coder.bit(114) {
        Whole::Vertical
    } else if !coder.bit(183) {
        Whole::Horizontal
    } else {
        Whole::Motion
    };
    Block {
        segment,
        is_skipped,
        whole,
        small,
        chroma,
    }
}

fn read_small(coder: &mut Coder, chances: &[u8; 9]) -> Small {
    let mut bit = |i: usize| coder.bit(chances[i]);
    if !bit(0) {
        return SMALL_DC;
    }
    if !bit(1) {
        return SMALL_MOTION;
    }
    if !bit(2) {
        return SMALL_VERTICAL;
    }
    if !bit(3) {
        return match bit(4) {
            false => SMALL_HORIZONTAL,
            true => 5 + u8::from(bit(5)),
        };
    }
    if !bit(6) {
        return 4;
    }
    match bit(7) {
        false => 7,
        true => 8 + u8::from(bit(8)),
    }
}

#[derive(Default)]
struct Residue {
    luma: [[i32; 16]; 16],
    chroma: [[[i32; 16]; 4]; 2],
    has_any: bool,
}

fn read_residue(
    coder: &mut Coder,
    tokens: &Tokens,
    steps: &Steps,
    block: &Block,
    above: &mut Near,
    left: &mut Near,
) -> Residue {
    let mut residue = Residue::default();
    let (kind, first) = match block.whole {
        None => (3, 0),
        Some(_) => {
            let mut second = [0; 16];
            let near = above.second + left.second;
            let has_any = read_block(coder, &tokens[1], near, 0, steps.second, &mut second);
            (above.second, left.second) = (u8::from(has_any), u8::from(has_any));
            residue.has_any |= has_any;
            if has_any {
                for (block, dc) in residue.luma.iter_mut().zip(spread_second(&second)) {
                    block[0] = dc;
                }
            }
            (0, 1)
        }
    };
    for (at, out) in residue.luma.iter_mut().enumerate() {
        let (above, left) = (&mut above.luma[at % 4], &mut left.luma[at / 4]);
        let has_any = read_block(coder, &tokens[kind], *above + *left, first, steps.luma, out);
        (*above, *left) = (u8::from(has_any), u8::from(has_any));
        residue.has_any |= has_any;
    }
    for (plane, blocks) in residue.chroma.iter_mut().enumerate() {
        for (at, out) in blocks.iter_mut().enumerate() {
            let (above, left) = (&mut above.chroma[plane][at % 2], &mut left.chroma[plane][at / 2]);
            let has_any = read_block(coder, &tokens[2], *above + *left, 0, steps.chroma, out);
            (*above, *left) = (u8::from(has_any), u8::from(has_any));
            residue.has_any |= has_any;
        }
    }
    residue
}

const fn signed(value: u8) -> i32 {
    value as i32 - 128
}

fn small(value: i32) -> i32 {
    value.clamp(-128, 127)
}

fn unsigned(value: i32) -> u8 {
    (small(value) + 128) as u8
}

fn differ(a: u8, b: u8) -> i32 {
    i32::from(a.abs_diff(b))
}

fn adjust(pixels: &mut [u8], at: usize, step: usize, uses_outer: bool) -> i32 {
    let [p1, p0, q0, q1] = [at - 2 * step, at - step, at, at + step].map(|i| signed(pixels[i]));
    let outer = if uses_outer { small(p1 - q1) } else { 0 };
    let change = small(outer + 3 * (q0 - p0));
    let (a, b) = (small(change + 4) >> 3, small(change + 3) >> 3);
    pixels[at] = unsigned(q0 - a);
    pixels[at - step] = unsigned(p0 + b);
    a
}

fn is_soft(pixels: &[u8], at: usize, step: usize, edge: i32) -> bool {
    2 * differ(pixels[at - step], pixels[at]) + differ(pixels[at - 2 * step], pixels[at + step]) / 2 <= edge
}

fn is_calm(pixels: &[u8], at: usize, step: usize, edge: i32, inner: i32) -> bool {
    let near = |a: usize| differ(pixels[a], pixels[a + step]) <= inner;
    is_soft(pixels, at, step, edge)
        && near(at - 4 * step)
        && near(at - 3 * step)
        && near(at - 2 * step)
        && near(at)
        && near(at + step)
        && near(at + 2 * step)
}

fn is_steep(pixels: &[u8], at: usize, step: usize, limit: i32) -> bool {
    differ(pixels[at - 2 * step], pixels[at - step]) > limit || differ(pixels[at + step], pixels[at]) > limit
}

struct Line {
    at: usize,
    step: usize,
    along: usize,
    length: usize,
}

impl Line {
    fn places(&self) -> impl Iterator<Item = usize> + use<> {
        let (at, along) = (self.at, self.along);
        (0..self.length).map(move |i| at + i * along)
    }

    fn simple(&self, pixels: &mut [u8], edge: i32) {
        for at in self.places() {
            if is_soft(pixels, at, self.step, edge) {
                adjust(pixels, at, self.step, true);
            }
        }
    }

    fn outer(&self, pixels: &mut [u8], limits: &Limits) {
        let step = self.step;
        for at in self.places() {
            if !is_calm(pixels, at, step, limits.edge + 4, limits.inner) {
                continue;
            }
            if is_steep(pixels, at, step, limits.steep) {
                adjust(pixels, at, step, true);
                continue;
            }
            let [p1, p0, q0, q1] = [at - 2 * step, at - step, at, at + step].map(|i| signed(pixels[i]));
            let whole = small(small(p1 - q1) + 3 * (q0 - p0));
            for (far, weight) in [(0, 27), (1, 18), (2, 9)] {
                let change = small((weight * whole + 63) >> 7);
                let (before, after) = (at - (far + 1) * step, at + far * step);
                pixels[after] = unsigned(signed(pixels[after]) - change);
                pixels[before] = unsigned(signed(pixels[before]) + change);
            }
        }
    }

    fn inner(&self, pixels: &mut [u8], limits: &Limits) {
        let step = self.step;
        for at in self.places() {
            if !is_calm(pixels, at, step, limits.edge, limits.inner) {
                continue;
            }
            let is_steep = is_steep(pixels, at, step, limits.steep);
            let change = (adjust(pixels, at, step, is_steep) + 1) >> 1;
            if !is_steep {
                pixels[at + step] = unsigned(signed(pixels[at + step]) - change);
                pixels[at - 2 * step] = unsigned(signed(pixels[at - 2 * step]) + change);
            }
        }
    }
}

fn filter_block(plane: &mut Plane, (column, row): (usize, usize), edge: usize, limits: &Limits, kind: (bool, bool)) {
    let (is_simple, has_inner) = kind;
    let stride = plane.stride;
    let start = row * edge * stride + column * edge;
    let upright = |at: usize| Line {
        at: start + at,
        step: 1,
        along: stride,
        length: edge,
    };
    let level = |at: usize| Line {
        at: start + at * stride,
        step: stride,
        along: 1,
        length: edge,
    };
    let pixels = &mut plane.pixels;
    for (is_outer_there, line) in [(column > 0, &upright as &dyn Fn(usize) -> Line), (row > 0, &level)] {
        if is_outer_there {
            match is_simple {
                true => line(0).simple(pixels, limits.edge + 4),
                false => line(0).outer(pixels, limits),
            }
        }
        for at in (4..edge).step_by(4).filter(|_| has_inner) {
            match is_simple {
                true => line(at).simple(pixels, limits.edge),
                false => line(at).inner(pixels, limits),
            }
        }
    }
}

struct Picture {
    luma: Plane,
    chroma: [Plane; 2],
}

impl Picture {
    fn draw(&mut self, place: (usize, usize), across: usize, block: &Block, residue: Option<&Residue>) {
        let (has_above, has_left) = (place.1 > 0, place.0 > 0);
        let mut area = [0u8; STRIDE * 17];
        self.luma.load_edges(&mut area, place, 16);
        let at = |i: usize, across: usize| (i / across * 4 + 1) * STRIDE + 1 + i % across * 4;
        let add = |area: &mut [u8], coefficients: &[i32; 16], at: usize| {
            if coefficients.iter().any(|c| *c != 0) {
                add_block(coefficients, area, at);
            }
        };
        match block.whole {
            Some(mode) => {
                predict_whole(&mut area, 16, mode, has_above, has_left);
                for (i, coefficients) in residue.iter().flat_map(|r| &r.luma).enumerate() {
                    add(&mut area, coefficients, at(i, 4));
                }
            }
            None => {
                let ahead = self.luma.ahead(place.0, place.1, across);
                for row in [0, 4, 8, 12] {
                    area[row * STRIDE + 17..][..4].copy_from_slice(&ahead);
                }
                for (i, mode) in block.small.iter().enumerate() {
                    predict_small(&mut area, at(i, 4), *mode);
                    if let Some(residue) = residue {
                        add(&mut area, &residue.luma[i], at(i, 4));
                    }
                }
            }
        }
        self.luma.store(&area, place, 16);
        for (i, plane) in self.chroma.iter_mut().enumerate() {
            plane.load_edges(&mut area, place, 8);
            predict_whole(&mut area, 8, block.chroma, has_above, has_left);
            for (at_block, coefficients) in residue.iter().flat_map(|r| &r.chroma[i]).enumerate() {
                add(&mut area, coefficients, at(at_block, 2));
            }
            plane.store(&area, place, 8);
        }
    }

    fn soften(&mut self, is_simple: bool, across: usize, blocks: &[(Limits, bool)]) {
        for (at, (limits, has_inner)) in blocks.iter().enumerate().filter(|(_, b)| b.0.level > 0) {
            let place = (at % across, at / across);
            filter_block(&mut self.luma, place, 16, limits, (is_simple, *has_inner));
            for plane in self.chroma.iter_mut().filter(|_| !is_simple) {
                filter_block(plane, place, 8, limits, (is_simple, *has_inner));
            }
        }
    }

    fn colors(&self, width: usize, height: usize) -> Vec<u32> {
        let mut out = Vec::with_capacity(width * height);
        let (across, down) = (width.div_ceil(2), height.div_ceil(2));
        let mut lines = [vec![0u8; width], vec![0u8; width]];
        for y in 0..height {
            for (line, plane) in lines.iter_mut().zip(&self.chroma) {
                let row = |at: usize| &plane.pixels[at * plane.stride..][..across];
                let far = if y % 2 == 1 {
                    (y / 2 + 1).min(down - 1)
                } else {
                    (y / 2).saturating_sub(1)
                };
                widen(row(y / 2), row(far), line);
            }
            let luma = &self.luma.pixels[y * self.luma.stride..][..width];
            let chroma = lines[0].iter().zip(&lines[1]);
            out.extend(luma.iter().zip(chroma).map(|(y, (u, v))| color(*y, *u, *v)));
        }
        out
    }
}

fn widen(near: &[u8], far: &[u8], out: &mut [u8]) {
    for (x, out) in out.iter_mut().enumerate() {
        let column = x / 2;
        let next = if x % 2 == 1 {
            Some(column + 1)
        } else {
            column.checked_sub(1)
        };
        let (a, c) = (u32::from(near[column]), u32::from(far[column]));
        *out = match next.and_then(|n| Some((*near.get(n)?, *far.get(n)?))) {
            None => ((3 * a + c + 2) >> 2) as u8,
            Some((b, d)) => {
                let (b, d) = (u32::from(b), u32::from(d));
                let middle = (a + b + c + d + 8 + 2 * (b + c)) >> 3;
                ((middle + a) >> 1) as u8
            }
        };
    }
}

fn color(y: u8, u: u8, v: u8) -> u32 {
    let part = |value: u8, scale: i32| (i32::from(value) * scale) >> 8;
    let fit = |value: i32| (value >> 6).clamp(0, 255) as u8;
    let base = part(y, 19077);
    opaque(
        fit(base + part(v, 26149) - 14234),
        fit(base - part(u, 6419) - part(v, 13320) + 8708),
        fit(base + part(u, 33050) - 17685),
    )
}

fn partitions(data: &[u8], count: usize) -> Result<Vec<Coder<'_>>, ImageError> {
    let (sizes, mut rest) = data.split_at_checked(3 * (count - 1)).ok_or(ImageError::Truncated)?;
    let mut out = Vec::with_capacity(count);
    for size in sizes.as_chunks::<3>().0 {
        let size = u32::from_le_bytes([size[0], size[1], size[2], 0]) as usize;
        let (part, after) = rest.split_at(size.min(rest.len()));
        out.push(Coder::new(part));
        rest = after;
    }
    out.push(Coder::new(rest));
    Ok(out)
}

pub fn decode(data: &[u8]) -> Result<Bitmap, ImageError> {
    let (width, height) = size(data)?;
    area(width, height)?;
    let first = (u32::from_le_bytes([data[0], data[1], data[2], 0]) >> 5) as usize;
    let (head, rest) = data[FRAME_TAG..].split_at_checked(first).ok_or(ImageError::Truncated)?;
    let mut coder = Coder::new(head);
    let _color_space_and_clamping = coder.number(2);
    let segments = Segments::read(&mut coder);
    let filter = Filter::read(&mut coder);
    let mut parts = partitions(rest, 1 << coder.number(2))?;
    let steps = read_steps(&mut coder, &segments);
    let _keeps_chances = coder.flag();
    let mut tokens = TOKENS;
    let updates = TOKEN_UPDATES.as_flattened().as_flattened().as_flattened();
    let chances = tokens.as_flattened_mut().as_flattened_mut().as_flattened_mut();
    for (chance, update) in chances.iter_mut().zip(updates) {
        if coder.bit(*update) {
            *chance = coder.number(8) as u8;
        }
    }
    let skip = coder.flag().then(|| coder.number(8) as u8);
    let (across, down) = (width.div_ceil(16) as usize, height.div_ceil(16) as usize);
    let mut picture = Picture {
        luma: Plane::new(across, down, 16),
        chroma: core::array::from_fn(|_| Plane::new(across, down, 8)),
    };
    let mut above = vec![Near::default(); across];
    let mut limits = Vec::with_capacity(across * down);
    for row in 0..down {
        let mut left = Near::default();
        let count = parts.len();
        let part = &mut parts[row % count];
        for (column, above) in above.iter_mut().enumerate() {
            let block = read_modes(&mut coder, &segments, skip, above, &mut left);
            let residue = match block.is_skipped {
                false => Some(read_residue(
                    part,
                    &tokens,
                    &steps[block.segment],
                    &block,
                    above,
                    &mut left,
                )),
                true => {
                    for near in [&mut *above, &mut left] {
                        (near.luma, near.chroma) = Default::default();
                        if block.whole.is_some() {
                            near.second = 0;
                        }
                    }
                    None
                }
            };
            let is_split = block.whole.is_none();
            let has_inner = is_split || residue.as_ref().is_some_and(|r| r.has_any);
            limits.push((filter.limits(&segments, block.segment, is_split), has_inner));
            picture.draw((column, row), across, &block, residue.as_ref());
        }
    }
    picture.soften(filter.is_simple, across, &limits);
    Ok(Bitmap {
        width,
        height,
        pixels: picture.colors(width as usize, height as usize),
    })
}
