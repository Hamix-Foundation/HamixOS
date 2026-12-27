use alloc::vec;
use alloc::vec::Vec;

use super::bits::Bits;
use super::tables::NEAR;
use crate::{Bitmap, ImageError, area, premultiplied};

const SIGNATURE: u8 = 0x2f;
const LITERALS: usize = 256;
const LENGTHS: usize = 24;
const DISTANCES: usize = 40;
const LENGTH_ORDER: [usize; 19] = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
const MAX_LENGTH: usize = 15;
const QUICK_BITS: u32 = 8;
const MAX_ENTRIES: usize = 1 << 24;
const HASH: u32 = 0x1e35_a7bd;
const BLACK: u32 = 0xff00_0000;

type Decoded<T> = Result<T, ImageError>;

pub fn size(data: &[u8]) -> Decoded<(u32, u32)> {
    let [SIGNATURE, a, b, c, d, ..] = *data else {
        return Err(ImageError::Malformed);
    };
    let bits = u32::from_le_bytes([a, b, c, d]);
    Ok(((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1))
}

pub fn decode(data: &[u8]) -> Decoded<Bitmap> {
    let (width, height) = size(data)?;
    let has_alpha = data[4] >> 4 & 1 == 1;
    let mut pixels = decode_plain(&data[5..], width, height)?;
    for pixel in &mut pixels {
        let [b, g, r, a] = pixel.to_le_bytes();
        *pixel = premultiplied(r, g, b, if has_alpha { a } else { 0xff });
    }
    Ok(Bitmap { width, height, pixels })
}

struct Code {
    quick: Vec<(u16, u8)>,
    counts: [u16; MAX_LENGTH + 1],
    symbols: Vec<u16>,
    quick_bits: u32,
}

impl Code {
    fn new(lengths: &[u8]) -> Decoded<Self> {
        let mut counts = [0u16; MAX_LENGTH + 1];
        for length in lengths {
            counts[usize::from(*length)] += 1;
        }
        counts[0] = 0;
        let used: u16 = counts.iter().sum();
        if used <= 1 {
            let only = lengths.iter().position(|l| *l > 0).unwrap_or(0);
            return Ok(Self::single(only as u16));
        }
        let filled: u32 = (1..=MAX_LENGTH).map(|l| u32::from(counts[l]) << (MAX_LENGTH - l)).sum();
        if filled != 1 << MAX_LENGTH {
            return Err(ImageError::Malformed);
        }
        let mut starts = [0u16; MAX_LENGTH + 2];
        for length in 1..=MAX_LENGTH {
            starts[length + 1] = starts[length] + counts[length];
        }
        let mut symbols = vec![0u16; usize::from(used)];
        for (symbol, length) in lengths.iter().enumerate().filter(|(_, l)| **l > 0) {
            let place = &mut starts[usize::from(*length)];
            symbols[usize::from(*place)] = symbol as u16;
            *place += 1;
        }
        let longest = counts.iter().rposition(|c| *c > 0).unwrap_or(0) as u32;
        let quick_bits = longest.min(QUICK_BITS);
        let mut quick = vec![(0u16, 0u8); 1 << quick_bits];
        let (mut code, mut next) = (0u32, 0usize);
        for length in 1..=quick_bits {
            for _ in 0..counts[length as usize] {
                let from = code.reverse_bits() >> (32 - length);
                for at in (from as usize..quick.len()).step_by(1 << length) {
                    quick[at] = (symbols[next], length as u8);
                }
                code += 1;
                next += 1;
            }
            code <<= 1;
        }
        Ok(Self {
            quick,
            counts,
            symbols,
            quick_bits,
        })
    }

    fn single(symbol: u16) -> Self {
        Self {
            quick: vec![(symbol, 0)],
            counts: [0; MAX_LENGTH + 1],
            symbols: Vec::new(),
            quick_bits: 0,
        }
    }

    const fn entries(&self) -> usize {
        self.quick.len() + self.symbols.len()
    }

    #[inline]
    fn symbol(&self, bits: &mut Bits) -> usize {
        let hold = bits.peek();
        let (symbol, length) = self.quick[hold as usize & ((1 << self.quick_bits) - 1)];
        if length > 0 || self.quick_bits == 0 {
            bits.skip(u32::from(length));
            return usize::from(symbol);
        }
        let (mut code, mut first, mut index) = (0u32, 0u32, 0u32);
        for length in 1..=MAX_LENGTH {
            code |= (hold >> (length - 1)) as u32 & 1;
            let count = u32::from(self.counts[length]);
            if code < first + count {
                bits.skip(length as u32);
                return usize::from(self.symbols[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        0
    }
}

struct Group {
    green: Code,
    red: Code,
    blue: Code,
    alpha: Code,
    distance: Code,
}

fn read_lengths(bits: &mut Bits, size: usize) -> Decoded<Vec<u8>> {
    let mut lengths = vec![0u8; size];
    if bits.read(1) == 1 {
        let is_pair = bits.read(1) == 1;
        let width = if bits.read(1) == 1 { 8 } else { 1 };
        let first = bits.read(width) as usize;
        *lengths.get_mut(first).ok_or(ImageError::Malformed)? = 1;
        if is_pair {
            let second = bits.read(8) as usize;
            *lengths.get_mut(second).ok_or(ImageError::Malformed)? = 1;
        }
        return Ok(lengths);
    }
    let count = 4 + bits.read(4) as usize;
    let mut own = [0u8; 19];
    for place in &LENGTH_ORDER[..count] {
        own[*place] = bits.read(3) as u8;
    }
    let mut left = size;
    if bits.read(1) == 1 {
        let width = 2 + 2 * bits.read(3);
        left = 2 + bits.read(width) as usize;
        if left > size {
            return Err(ImageError::Malformed);
        }
    }
    let code = Code::new(&own)?;
    let (mut at, mut previous) = (0, 8);
    while at < size && left > 0 {
        left -= 1;
        bits.fill();
        let (value, times) = match code.symbol(bits) {
            16 => (previous, 3 + bits.read(2) as usize),
            17 => (0, 3 + bits.read(3) as usize),
            18 => (0, 11 + bits.read(7) as usize),
            literal => (literal as u8, 1),
        };
        if value > 0 {
            previous = value;
        }
        lengths
            .get_mut(at..at + times)
            .ok_or(ImageError::Malformed)?
            .fill(value);
        at += times;
    }
    match bits.is_over() {
        true => Err(ImageError::Truncated),
        false => Ok(lengths),
    }
}

fn read_group(bits: &mut Bits, cache: usize) -> Decoded<Group> {
    let mut code = |size| Code::new(&read_lengths(bits, size)?);
    Ok(Group {
        green: code(LITERALS + LENGTHS + cache)?,
        red: code(LITERALS)?,
        blue: code(LITERALS)?,
        alpha: code(LITERALS)?,
        distance: code(DISTANCES)?,
    })
}

fn long_number(bits: &mut Bits, prefix: usize) -> usize {
    if prefix < 4 {
        return prefix + 1;
    }
    let extra = (prefix as u32 - 2) >> 1;
    let base = (2 + (prefix & 1)) << extra;
    base + bits.read(extra) as usize + 1
}

fn distance_of(code: usize, width: usize) -> usize {
    match NEAR.get(code - 1) {
        Some((x, y)) => (isize::from(*x) + isize::from(*y) * width as isize).max(1) as usize,
        None => code - NEAR.len(),
    }
}

struct Blocks {
    shift: u32,
    width: usize,
    values: Vec<u32>,
}

impl Blocks {
    fn read(bits: &mut Bits, width: usize, height: usize) -> Decoded<Self> {
        let shift = bits.read(3) + 2;
        let across = width.div_ceil(1 << shift);
        let values = read_image(bits, across, height.div_ceil(1 << shift), false)?;
        Ok(Self {
            shift,
            width: across,
            values,
        })
    }

    fn at(&self, x: usize, y: usize) -> u32 {
        self.values[(y >> self.shift) * self.width + (x >> self.shift)]
    }
}

fn read_image(bits: &mut Bits, width: usize, height: usize, is_main: bool) -> Decoded<Vec<u32>> {
    let cache_bits = if bits.read(1) == 1 { bits.read(4) } else { 0 };
    if cache_bits > 11 {
        return Err(ImageError::Malformed);
    }
    let cache_size = if cache_bits > 0 { 1usize << cache_bits } else { 0 };
    let blocks = match is_main && bits.read(1) == 1 {
        true => Some(Blocks::read(bits, width, height)?),
        false => None,
    };
    let group_of = |value: u32| (value >> 8 & 0xffff) as usize;
    let last = blocks
        .iter()
        .flat_map(|b| &b.values)
        .map(|v| group_of(*v))
        .max()
        .unwrap_or(0);
    let mut groups = Vec::new();
    let mut entries = 0;
    for _ in 0..=last {
        let group = read_group(bits, cache_size)?;
        entries += group.green.entries() + group.red.entries() + group.blue.entries();
        entries += group.alpha.entries() + group.distance.entries();
        if entries > MAX_ENTRIES {
            return Err(ImageError::TooLarge);
        }
        groups.push(group);
    }
    let mut cache = vec![0u32; cache_size.max(1)];
    let remember = |cache: &mut Vec<u32>, color: u32| {
        if cache_bits > 0 {
            cache[(HASH.wrapping_mul(color) >> (32 - cache_bits)) as usize] = color;
        }
    };
    let total = width * height;
    let mut out: Vec<u32> = Vec::with_capacity(total);
    let mut group = &groups[0];
    let step = blocks.as_ref().map_or(usize::MAX, |b| 1 << b.shift);
    let (mut x, mut y, mut next_block) = (0usize, 0usize, 0usize);
    while out.len() < total {
        if x >= next_block
            && let Some(blocks) = &blocks
        {
            group = &groups[group_of(blocks.at(x, y))];
            next_block = (x / step + 1) * step;
        }
        bits.fill();
        let symbol = group.green.symbol(bits);
        let run = match symbol.checked_sub(LITERALS) {
            None => {
                let red = group.red.symbol(bits) as u32;
                let blue = group.blue.symbol(bits) as u32;
                bits.fill();
                let alpha = group.alpha.symbol(bits) as u32;
                let color = alpha << 24 | red << 16 | (symbol as u32) << 8 | blue;
                remember(&mut cache, color);
                out.push(color);
                1
            }
            Some(prefix) if prefix < LENGTHS => {
                let length = long_number(bits, prefix).min(total - out.len());
                bits.fill();
                let prefix = group.distance.symbol(bits);
                let code = long_number(bits, prefix);
                let distance = distance_of(code, width);
                let from = out.len().checked_sub(distance).ok_or(ImageError::Malformed)?;
                for at in from..from + length {
                    let color = out[at];
                    remember(&mut cache, color);
                    out.push(color);
                }
                length
            }
            Some(index) => {
                let color = *cache.get(index - LENGTHS).ok_or(ImageError::Malformed)?;
                remember(&mut cache, color);
                out.push(color);
                1
            }
        };
        x += run;
        if x >= width {
            (y, x) = (y + x / width, x % width);
            next_block = 0;
        } else if run > 1 {
            next_block = 0;
        }
        if bits.is_over() {
            return Err(ImageError::Truncated);
        }
    }
    Ok(out)
}

enum Transform {
    Predict(Blocks),
    Mix(Blocks),
    AddGreen,
    Table(Vec<u32>, u32, usize),
}

const fn add(a: u32, b: u32) -> u32 {
    let high = (a & 0xff00_ff00).wrapping_add(b & 0xff00_ff00) & 0xff00_ff00;
    let low = (a & 0x00ff_00ff).wrapping_add(b & 0x00ff_00ff) & 0x00ff_00ff;
    high | low
}

const fn average(a: u32, b: u32) -> u32 {
    (((a ^ b) & 0xfefe_fefe) >> 1) + (a & b)
}

fn by_channel(change: impl Fn(usize) -> i32) -> u32 {
    u32::from_le_bytes(core::array::from_fn(|i| change(i).clamp(0, 255) as u8))
}

fn guess(mode: u32, left: u32, above: u32, corner: u32, ahead: u32) -> u32 {
    let (l, t, c) = (left.to_le_bytes(), above.to_le_bytes(), corner.to_le_bytes());
    match mode {
        1 => left,
        2 => above,
        3 => ahead,
        4 => corner,
        5 => average(average(left, ahead), above),
        6 => average(left, corner),
        7 => average(left, above),
        8 => average(corner, above),
        9 => average(above, ahead),
        10 => average(average(left, corner), average(above, ahead)),
        11 => {
            let far = |a: [u8; 4]| (0..4).map(|i| u32::from(a[i].abs_diff(c[i]))).sum::<u32>();
            if far(t) < far(l) { left } else { above }
        }
        12 => by_channel(|i| i32::from(l[i]) + i32::from(t[i]) - i32::from(c[i])),
        13 => {
            let middle = average(left, above).to_le_bytes();
            by_channel(|i| {
                let middle = i32::from(middle[i]);
                middle + (middle - i32::from(c[i])) / 2
            })
        }
        _ => BLACK,
    }
}

fn predict(pixels: &mut [u32], width: usize, blocks: &Blocks) {
    for at in 0..pixels.len() {
        let (x, y) = (at % width, at / width);
        let guessed = match (x, y) {
            (0, 0) => BLACK,
            (_, 0) => pixels[at - 1],
            (0, _) => pixels[at - width],
            _ => {
                let mode = blocks.at(x, y) >> 8 & 0xf;
                let above = at - width;
                guess(
                    mode,
                    pixels[at - 1],
                    pixels[above],
                    pixels[above - 1],
                    pixels[above + 1],
                )
            }
        };
        pixels[at] = add(pixels[at], guessed);
    }
}

fn mix(pixels: &mut [u32], width: usize, blocks: &Blocks) {
    let delta = |scale: u8, channel: u8| ((i32::from(scale as i8) * i32::from(channel as i8)) >> 5) as u8;
    for (at, pixel) in pixels.iter_mut().enumerate() {
        let [green_to_red, green_to_blue, red_to_blue, _] = blocks.at(at % width, at / width).to_le_bytes();
        let [blue, green, red, alpha] = pixel.to_le_bytes();
        let red = red.wrapping_add(delta(green_to_red, green));
        let blue = blue
            .wrapping_add(delta(green_to_blue, green))
            .wrapping_add(delta(red_to_blue, red));
        *pixel = u32::from_le_bytes([blue, green, red, alpha]);
    }
}

fn look_up(pixels: &[u32], table: &[u32], shift: u32, width: usize) -> Vec<u32> {
    let packed = width.div_ceil(1 << shift);
    let depth = 8 >> shift;
    let mask = (1u32 << depth) - 1;
    let mut out = Vec::with_capacity(pixels.len() / packed.max(1) * width);
    for row in pixels.chunks_exact(packed) {
        out.extend((0..width).map(|x| {
            let green = row[x >> shift] >> 8 & 0xff;
            let place = x as u32 & ((1 << shift) - 1);
            let index = green >> (place * depth) & mask;
            table.get(index as usize).copied().unwrap_or(0)
        }));
    }
    out
}

pub fn decode_plain(data: &[u8], width: u32, height: u32) -> Decoded<Vec<u32>> {
    area(width, height)?;
    let (full, height) = (width as usize, height as usize);
    let mut width = full;
    let mut bits = Bits::new(data);
    let mut transforms: Vec<(Transform, usize)> = Vec::new();
    let mut seen = 0u8;
    while bits.read(1) == 1 {
        let kind = bits.read(2);
        if seen >> kind & 1 == 1 {
            return Err(ImageError::Malformed);
        }
        seen |= 1 << kind;
        let before = width;
        let transform = match kind {
            0 => Transform::Predict(Blocks::read(&mut bits, width, height)?),
            1 => Transform::Mix(Blocks::read(&mut bits, width, height)?),
            2 => Transform::AddGreen,
            _ => {
                let count = bits.read(8) as usize + 1;
                let mut table = read_image(&mut bits, count, 1, false)?;
                for at in 1..count {
                    table[at] = add(table[at], table[at - 1]);
                }
                let shift = match count {
                    ..=2 => 3,
                    3..=4 => 2,
                    5..=16 => 1,
                    _ => 0,
                };
                width = width.div_ceil(1 << shift);
                Transform::Table(table, shift, before)
            }
        };
        transforms.push((transform, before));
    }
    let mut pixels = read_image(&mut bits, width, height, true)?;
    for (transform, width) in transforms.iter().rev() {
        match transform {
            Transform::Predict(blocks) => predict(&mut pixels, *width, blocks),
            Transform::Mix(blocks) => mix(&mut pixels, *width, blocks),
            Transform::AddGreen => {
                for pixel in &mut pixels {
                    let green = *pixel >> 8 & 0xff;
                    *pixel = add(*pixel, green << 16 | green);
                }
            }
            Transform::Table(table, shift, width) => pixels = look_up(&pixels, table, *shift, *width),
        }
    }
    Ok(pixels)
}
