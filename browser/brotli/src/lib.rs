#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod bits;
mod codes;
mod dictionary;
mod transforms;

use alloc::vec;
use alloc::vec::Vec;

use bits::Bits;
use codes::Code;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrotliError {
    Truncated,
    Malformed,
    TooLarge,
}

const LITERALS: usize = 256;
const COMMANDS: usize = 704;
const BLOCK_LENGTHS: usize = 26;
const LITERAL_CONTEXTS: usize = 64;
const DISTANCE_CONTEXTS: usize = 4;
const SHORT_DISTANCES: usize = 16;
const WINDOW_GAP: usize = 16;

const BLOCK_LENGTH: [(u32, u32); BLOCK_LENGTHS] = [
    (1, 2),
    (5, 2),
    (9, 2),
    (13, 2),
    (17, 3),
    (25, 3),
    (33, 3),
    (41, 3),
    (49, 4),
    (65, 4),
    (81, 4),
    (97, 4),
    (113, 5),
    (145, 5),
    (177, 5),
    (209, 5),
    (241, 6),
    (305, 6),
    (369, 7),
    (497, 8),
    (753, 9),
    (1265, 10),
    (2289, 11),
    (4337, 12),
    (8433, 13),
    (16625, 24),
];

const INSERT_LENGTH: [(u32, u32); 24] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 1),
    (8, 1),
    (10, 2),
    (14, 2),
    (18, 3),
    (26, 3),
    (34, 4),
    (50, 4),
    (66, 5),
    (98, 5),
    (130, 6),
    (194, 7),
    (322, 8),
    (578, 9),
    (1090, 10),
    (2114, 12),
    (6210, 14),
    (22594, 24),
];

const COPY_LENGTH: [(u32, u32); 24] = [
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 1),
    (12, 1),
    (14, 2),
    (18, 2),
    (22, 3),
    (30, 3),
    (38, 4),
    (54, 4),
    (70, 5),
    (102, 5),
    (134, 6),
    (198, 7),
    (326, 8),
    (582, 9),
    (1094, 10),
    (2118, 24),
];

const COMMAND_CELLS: [(usize, usize); 11] = [
    (0, 0),
    (0, 8),
    (0, 0),
    (0, 8),
    (8, 0),
    (8, 8),
    (0, 16),
    (16, 0),
    (8, 16),
    (16, 8),
    (16, 16),
];

fn window_bits(bits: &mut Bits) -> Result<u32, BrotliError> {
    if !bits.flag()? {
        return Ok(16);
    }
    Ok(match bits.take(3)? as u32 {
        0 => match bits.take(3)? as u32 {
            0 => 17,
            1 => return Err(BrotliError::Malformed),
            n => 8 + n,
        },
        n => 17 + n,
    })
}

fn small_count(bits: &mut Bits) -> Result<usize, BrotliError> {
    if !bits.flag()? {
        return Ok(1);
    }
    let width = bits.take(3)? as u32;
    Ok(bits.take(width)? + (1 << width) + 1)
}

struct Blocks {
    count: usize,
    current: usize,
    before: usize,
    left: u32,
    kinds: Option<Code>,
    lengths: Option<Code>,
}

impl Blocks {
    fn load(bits: &mut Bits) -> Result<Self, BrotliError> {
        let count = small_count(bits)?;
        let mut blocks = Self {
            count,
            current: 0,
            before: 1,
            left: 1 << 24,
            kinds: None,
            lengths: None,
        };
        if count > 1 {
            blocks.kinds = Some(Code::load(bits, count + 2)?);
            let lengths = Code::load(bits, BLOCK_LENGTHS)?;
            blocks.left = Self::length(&lengths, bits)?;
            blocks.lengths = Some(lengths);
        }
        Ok(blocks)
    }

    fn length(code: &Code, bits: &mut Bits) -> Result<u32, BrotliError> {
        let (base, extra) = BLOCK_LENGTH[code.read(bits)?];
        Ok(base + bits.take(extra)? as u32)
    }

    fn advance(&mut self, bits: &mut Bits) -> Result<bool, BrotliError> {
        if self.left > 0 {
            self.left -= 1;
            return Ok(false);
        }
        let (Some(kinds), Some(lengths)) = (&self.kinds, &self.lengths) else {
            return Err(BrotliError::Malformed);
        };
        let next = match kinds.read(bits)? {
            0 => self.before,
            1 => (self.current + 1) % self.count,
            n => n - 2,
        };
        (self.before, self.current) = (self.current, next);
        self.left = Self::length(lengths, bits)?.saturating_sub(1);
        Ok(true)
    }
}

fn context_map(bits: &mut Bits, size: usize) -> Result<(usize, Vec<u8>), BrotliError> {
    let trees = small_count(bits)?;
    let mut map = vec![0u8; size];
    if trees == 1 {
        return Ok((trees, map));
    }
    let longest = match bits.flag()? {
        true => bits.take(4)? + 1,
        false => 0,
    };
    let code = Code::load(bits, trees + longest)?;
    let mut at = 0;
    while at < size {
        match code.read(bits)? {
            0 => at += 1,
            run if run <= longest => {
                let count = (1 << run) + bits.take(run as u32)?;
                at += count;
                if at > size {
                    return Err(BrotliError::Malformed);
                }
            }
            value => {
                map[at] = (value - longest) as u8;
                at += 1;
            }
        }
    }
    if bits.flag()? {
        let mut order: Vec<u8> = (0..=255).collect();
        for value in &mut map {
            let index = usize::from(*value);
            let found = order[index];
            order.copy_within(..index, 1);
            order[0] = found;
            *value = found;
        }
    }
    Ok((trees, map))
}

fn text_class(byte: u8) -> usize {
    match byte {
        b'\t' | b'\n' | b'\r' => 4,
        b' ' => 8,
        b'"' | b'\'' => 16,
        b'%' => 20,
        b'<' | b'(' | b'{' | b'[' => 24,
        b'>' | b')' | b']' | b'}' => 28,
        b',' | b';' | b':' => 32,
        b'.' => 36,
        b'=' => 40,
        b'0'..=b'9' => 44,
        b'A' | b'E' | b'I' | b'O' | b'U' => 48,
        b'A'..=b'Z' => 52,
        b'a' | b'e' | b'i' | b'o' | b'u' => 56,
        b'a'..=b'z' => 60,
        0x21..=0x7e => 12,
        0xc0..=0xff => 2 + usize::from(byte & 1),
        0x80..=0xbf => usize::from(byte & 1),
        _ => 0,
    }
}

const fn text_tail(byte: u8) -> usize {
    match byte {
        b'0'..=b'9' | b'A'..=b'Z' => 2,
        b'a'..=b'z' => 3,
        0x21..=0x7e => 1,
        0xe0..=0xff => 2,
        _ => 0,
    }
}

const fn signed_class(byte: u8) -> usize {
    match byte {
        0 => 0,
        1..=15 => 1,
        16..=63 => 2,
        64..=127 => 3,
        128..=191 => 4,
        192..=239 => 5,
        240..=254 => 6,
        255 => 7,
    }
}

fn literal_context(mode: usize, last: u8, before: u8) -> usize {
    match mode {
        0 => usize::from(last & 63),
        1 => usize::from(last >> 2),
        2 => text_class(last) | text_tail(before),
        _ => signed_class(last) << 3 | signed_class(before),
    }
}

struct Distances {
    ring: [usize; 4],
    at: usize,
    direct: usize,
    postfix: u32,
}

impl Distances {
    fn recent(&self, back: usize) -> usize {
        self.ring[(self.at + 3 - back) % 4]
    }

    fn keep(&mut self, distance: usize) {
        self.ring[self.at] = distance;
        self.at = (self.at + 1) % 4;
    }

    fn read(&self, symbol: usize, bits: &mut Bits) -> Result<usize, BrotliError> {
        if symbol < SHORT_DISTANCES {
            const SHORT: [(usize, isize); SHORT_DISTANCES] = [
                (0, 0),
                (1, 0),
                (2, 0),
                (3, 0),
                (0, -1),
                (0, 1),
                (0, -2),
                (0, 2),
                (0, -3),
                (0, 3),
                (1, -1),
                (1, 1),
                (1, -2),
                (1, 2),
                (1, -3),
                (1, 3),
            ];
            let (back, by) = SHORT[symbol];
            let distance = self.recent(back).checked_add_signed(by);
            return distance.filter(|d| *d > 0).ok_or(BrotliError::Malformed);
        }
        let symbol = symbol - SHORT_DISTANCES;
        if symbol < self.direct {
            return Ok(symbol + 1);
        }
        let symbol = symbol - self.direct;
        let width = 1 + (symbol >> (self.postfix + 1)) as u32;
        let high = symbol >> self.postfix;
        let low = symbol & ((1 << self.postfix) - 1);
        let offset = ((2 + (high & 1)) << width) - 4;
        let extra = bits.take(width)?;
        Ok(((offset + extra) << self.postfix) + low + self.direct + 1)
    }
}

pub fn decompress(data: &[u8], limit: usize) -> Result<Vec<u8>, BrotliError> {
    let mut bits = Bits::new(data);
    let window = (1usize << window_bits(&mut bits)?) - WINDOW_GAP;
    let mut out: Vec<u8> = Vec::with_capacity(data.len().saturating_mul(4).min(limit));
    let mut distances = Distances {
        ring: [16, 15, 11, 4],
        at: 0,
        direct: 0,
        postfix: 0,
    };
    loop {
        let is_last = bits.flag()?;
        if is_last && bits.flag()? {
            return Ok(out);
        }
        let nibbles = bits.take(2)? + 4;
        if nibbles == 7 {
            if bits.flag()? {
                return Err(BrotliError::Malformed);
            }
            let width = bits.take(2)? as u32;
            let skipped = if width == 0 { 0 } else { bits.take(8 * width)? + 1 };
            bits.align()?;
            bits.bytes(skipped)?;
            if is_last {
                return Ok(out);
            }
            continue;
        }
        let length = bits.take(4 * nibbles as u32)? + 1;
        if out.len().saturating_add(length) > limit {
            return Err(BrotliError::TooLarge);
        }
        if !is_last && bits.flag()? {
            bits.align()?;
            out.extend_from_slice(bits.bytes(length)?);
            continue;
        }
        let end = out.len() + length;
        meta_block(&mut bits, &mut out, end, window, &mut distances)?;
        if is_last {
            return Ok(out);
        }
    }
}

fn loaded(bits: &mut Bits, count: usize, alphabet: usize) -> Result<Vec<Code>, BrotliError> {
    (0..count).map(|_| Code::load(bits, alphabet)).collect()
}

fn meta_block(
    bits: &mut Bits,
    out: &mut Vec<u8>,
    end: usize,
    window: usize,
    distances: &mut Distances,
) -> Result<(), BrotliError> {
    let mut literals = Blocks::load(bits)?;
    let mut commands = Blocks::load(bits)?;
    let mut offsets = Blocks::load(bits)?;
    distances.postfix = bits.take(2)? as u32;
    distances.direct = bits.take(4)? << distances.postfix;
    let modes = (0..literals.count).map(|_| bits.take(2));
    let modes = modes.collect::<Result<Vec<_>, _>>()?;
    let (literal_trees, literal_map) = context_map(bits, literals.count * LITERAL_CONTEXTS)?;
    let (distance_trees, distance_map) = context_map(bits, offsets.count * DISTANCE_CONTEXTS)?;
    let literal_codes = loaded(bits, literal_trees, LITERALS)?;
    let command_codes = loaded(bits, commands.count, COMMANDS)?;
    let alphabet = SHORT_DISTANCES + distances.direct + (48 << distances.postfix);
    let distance_codes = loaded(bits, distance_trees, alphabet)?;
    let tree = |map: &[u8], at: usize| usize::from(map[at]);
    while out.len() < end {
        commands.advance(bits)?;
        let command = command_codes[commands.current].read(bits)?;
        let (insert_from, copy_from) = COMMAND_CELLS[command >> 6];
        let (insert, copy) = (insert_from + ((command >> 3) & 7), copy_from + (command & 7));
        let (base, extra) = INSERT_LENGTH[insert];
        let inserted = base as usize + bits.take(extra)?;
        let (base, extra) = COPY_LENGTH[copy];
        let copied = base as usize + bits.take(extra)?;
        if inserted > end - out.len() {
            return Err(BrotliError::Malformed);
        }
        for _ in 0..inserted {
            literals.advance(bits)?;
            let (last, before) = match out.as_slice() {
                [.., before, last] => (*last, *before),
                [last] => (*last, 0),
                _ => (0, 0),
            };
            let context = literal_context(modes[literals.current], last, before);
            let index = tree(&literal_map, literals.current * LITERAL_CONTEXTS + context);
            let code = literal_codes.get(index).ok_or(BrotliError::Malformed)?;
            out.push(code.read(bits)? as u8);
        }
        if out.len() >= end {
            return Ok(());
        }
        let is_repeated = command < 128;
        let distance = match is_repeated {
            true => distances.recent(0),
            false => {
                offsets.advance(bits)?;
                let context = copied.min(5) - 2;
                let index = tree(&distance_map, offsets.current * DISTANCE_CONTEXTS + context);
                let code = distance_codes.get(index).ok_or(BrotliError::Malformed)?;
                let symbol = code.read(bits)?;
                let distance = distances.read(symbol, bits)?;
                if symbol > 0 && distance <= out.len().min(window) {
                    distances.keep(distance);
                }
                distance
            }
        };
        let reach = out.len().min(window);
        if distance <= reach {
            if copied > end - out.len() {
                return Err(BrotliError::Malformed);
            }
            let start = out.len() - distance;
            match distance >= copied {
                true => out.extend_from_within(start..start + copied),
                false => (start..start + copied).for_each(|i| out.push(out[i])),
            }
            continue;
        }
        dictionary::append(copied, distance - reach - 1, out).ok_or(BrotliError::Malformed)?;
        if out.len() > end {
            return Err(BrotliError::Malformed);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
