use alloc::vec::Vec;

use crate::blake2::{Blake2b, LONGEST_HASH};

const VERSION: u32 = 0x13;
const KIND_ID: u32 = 2;
const WORDS: usize = 128;
const BLOCK_BYTES: usize = WORDS * 8;
const SLICES: usize = 4;
const START_BYTES: usize = 64;
const LEAST_BLOCKS: u32 = 8;
const HALF: usize = LONGEST_HASH / 2;

type Block = [u64; WORDS];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cost {
    pub kibibytes: u32,
    pub passes: u32,
    pub lanes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Argon2Error {
    BadCost,
    NoMemory,
}

#[derive(Clone, Copy, Default)]
pub struct Input<'a> {
    pub password: &'a [u8],
    pub salt: &'a [u8],
    pub secret: &'a [u8],
    pub context: &'a [u8],
}

fn stretch(parts: &[&[u8]], out: &mut [u8]) {
    let length = (out.len() as u32).to_le_bytes();
    let begin = |size| {
        parts
            .iter()
            .fold(Blake2b::new(size).update(&length), |hash, part| hash.update(part))
    };
    if out.len() <= LONGEST_HASH {
        return begin(out.len()).finish(out);
    }
    let mut last = [0; LONGEST_HASH];
    begin(LONGEST_HASH).finish(&mut last);
    let mut rest = out;
    while rest.len() > LONGEST_HASH {
        let (now, later) = rest.split_at_mut(HALF);
        now.copy_from_slice(&last[..HALF]);
        rest = later;
        let size = rest.len().min(LONGEST_HASH);
        let previous = last;
        Blake2b::new(size).update(&previous).finish(&mut last);
    }
    let size = rest.len();
    rest.copy_from_slice(&last[..size]);
}

fn mixed(a: u64, b: u64) -> u64 {
    let product = u64::from(a as u32) * u64::from(b as u32);
    a.wrapping_add(b).wrapping_add(product << 1)
}

fn quarter(v: &mut Block, [a, b, c, d]: [usize; 4]) {
    v[a] = mixed(v[a], v[b]);
    v[d] = (v[d] ^ v[a]).rotate_right(32);
    v[c] = mixed(v[c], v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(24);
    v[a] = mixed(v[a], v[b]);
    v[d] = (v[d] ^ v[a]).rotate_right(16);
    v[c] = mixed(v[c], v[d]);
    v[b] = (v[b] ^ v[c]).rotate_right(63);
}

fn permute(v: &mut Block, at: [usize; 16]) {
    for i in 0..4 {
        quarter(v, [at[i], at[4 + i], at[8 + i], at[12 + i]]);
    }
    for i in 0..4 {
        quarter(
            v,
            [at[i], at[4 + (i + 1) % 4], at[8 + (i + 2) % 4], at[12 + (i + 3) % 4]],
        );
    }
}

fn compress(x: &Block, y: &Block) -> Block {
    let joined: Block = core::array::from_fn(|i| x[i] ^ y[i]);
    let mut v = joined;
    for row in 0..8 {
        permute(&mut v, core::array::from_fn(|i| row * 16 + i));
    }
    for column in 0..8 {
        permute(&mut v, core::array::from_fn(|i| i / 2 * 16 + column * 2 + i % 2));
    }
    core::array::from_fn(|i| v[i] ^ joined[i])
}

struct Memory {
    blocks: Vec<Block>,
    lanes: usize,
    lane: usize,
    segment: usize,
    passes: usize,
}

struct Place {
    pass: usize,
    slice: usize,
    lane: usize,
}

impl Memory {
    fn new(cost: Cost) -> Result<Self, Argon2Error> {
        if cost.lanes == 0 || cost.passes == 0 || cost.kibibytes / LEAST_BLOCKS < cost.lanes {
            return Err(Argon2Error::BadCost);
        }
        let lanes = cost.lanes as usize;
        let segment = cost.kibibytes as usize / (SLICES * lanes);
        let count = segment * SLICES * lanes;
        let mut blocks = Vec::new();
        blocks.try_reserve_exact(count).map_err(|_| Argon2Error::NoMemory)?;
        blocks.resize(count, [0; WORDS]);
        Ok(Self {
            blocks,
            lanes,
            lane: segment * SLICES,
            segment,
            passes: cost.passes as usize,
        })
    }

    fn begin(&mut self, start: &[u8; START_BYTES]) {
        for lane in 0..self.lanes {
            for column in 0..2 {
                let mut bytes = [0; BLOCK_BYTES];
                let (column_word, lane_word) = ((column as u32).to_le_bytes(), (lane as u32).to_le_bytes());
                stretch(&[start, &column_word, &lane_word], &mut bytes);
                let (words, _) = bytes.as_chunks();
                self.blocks[lane * self.lane + column] = core::array::from_fn(|i| u64::from_le_bytes(words[i]));
            }
        }
    }

    fn reference(&self, place: &Place, index: usize, pseudo: u64) -> usize {
        let first_slice = place.pass == 0 && place.slice == 0;
        let lane = match first_slice {
            true => place.lane,
            false => (pseudo >> 32) as usize % self.lanes,
        };
        let finished = match place.pass {
            0 => place.slice * self.segment,
            _ => self.lane - self.segment,
        };
        let area = match (lane == place.lane, index) {
            (true, _) => finished + index - 1,
            (false, 0) => finished - 1,
            (false, _) => finished,
        };
        let low = pseudo & u64::from(u32::MAX);
        let square = (low * low) >> 32;
        let back = ((area as u64 * square) >> 32) as usize;
        let start = match (place.pass, place.slice) {
            (0, _) | (_, 3) => 0,
            (_, slice) => (slice + 1) * self.segment,
        };
        lane * self.lane + (start + area - 1 - back) % self.lane
    }

    fn fill(&mut self, place: &Place) {
        let is_independent = place.pass == 0 && place.slice < SLICES / 2;
        let mut input: Block = [0; WORDS];
        input[..6].copy_from_slice(
            &[
                place.pass,
                place.lane,
                place.slice,
                self.blocks.len(),
                self.passes,
                KIND_ID as usize,
            ]
            .map(|n| n as u64),
        );
        let mut addresses: Block = [0; WORDS];
        let first = if place.pass == 0 && place.slice == 0 { 2 } else { 0 };
        for index in 0..self.segment {
            if is_independent && (index % WORDS == 0 || index == first) {
                input[6] = (index / WORDS) as u64 + 1;
                let zero = [0; WORDS];
                addresses = compress(&zero, &compress(&zero, &input));
            }
            if index < first {
                continue;
            }
            let column = place.slice * self.segment + index;
            let here = place.lane * self.lane + column;
            let previous = place.lane * self.lane + (column + self.lane - 1) % self.lane;
            let pseudo = match is_independent {
                true => addresses[index % WORDS],
                false => self.blocks[previous][0],
            };
            let chosen = self.reference(place, index, pseudo);
            let mut made = compress(&self.blocks[previous], &self.blocks[chosen]);
            if place.pass > 0 {
                made.iter_mut()
                    .zip(&self.blocks[here])
                    .for_each(|(new, old)| *new ^= old);
            }
            self.blocks[here] = made;
        }
    }

    fn finish(self, out: &mut [u8]) {
        let last = (1..=self.lanes)
            .map(|lane| self.blocks[lane * self.lane - 1])
            .fold([0; WORDS], |sum: Block, block| {
                core::array::from_fn(|i| sum[i] ^ block[i])
            });
        stretch(&[last.map(u64::to_le_bytes).as_flattened()], out);
    }
}

fn start(input: &Input, cost: Cost, length: usize) -> [u8; START_BYTES] {
    let numbers = [cost.lanes, length as u32, cost.kibibytes, cost.passes, VERSION, KIND_ID];
    let hash = numbers
        .iter()
        .fold(Blake2b::new(START_BYTES), |hash, n| hash.update(&n.to_le_bytes()));
    let parts = [input.password, input.salt, input.secret, input.context];
    let hash = parts.iter().fold(hash, |hash, part| {
        hash.update(&(part.len() as u32).to_le_bytes()).update(part)
    });
    let mut out = [0; START_BYTES];
    hash.finish(&mut out);
    out
}

pub fn argon2id(input: &Input, cost: Cost, out: &mut [u8]) -> Result<(), Argon2Error> {
    let mut memory = Memory::new(cost)?;
    memory.begin(&start(input, cost, out.len()));
    for pass in 0..memory.passes {
        for slice in 0..SLICES {
            for lane in 0..memory.lanes {
                memory.fill(&Place { pass, slice, lane });
            }
        }
    }
    memory.finish(out);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RFC_COST: Cost = Cost {
        kibibytes: 32,
        passes: 3,
        lanes: 4,
    };

    #[test]
    fn matches_rfc_9106() {
        let input = Input {
            password: &[1; 32],
            salt: &[2; 16],
            secret: &[3; 8],
            context: &[4; 12],
        };
        let mut tag = [0; 32];
        argon2id(&input, RFC_COST, &mut tag).unwrap();
        assert_eq!(
            tag,
            [
                0x0d, 0x64, 0x0d, 0xf5, 0x8d, 0x78, 0x76, 0x6c, 0x08, 0xc0, 0x37, 0xa3, 0x4a, 0x8b, 0x53, 0xc9, 0xd0,
                0x1e, 0xf0, 0x45, 0x2d, 0x75, 0xb6, 0x5e, 0xb5, 0x25, 0x20, 0xe9, 0x6b, 0x01, 0xe6, 0x59,
            ]
        );
    }

    #[test]
    fn matches_the_reference_program() {
        let input = Input {
            password: b"password",
            salt: b"somesalt0000000",
            ..Input::default()
        };
        let cost = Cost {
            kibibytes: 1024,
            passes: 3,
            lanes: 1,
        };
        let mut tag = [0; 32];
        argon2id(&input, cost, &mut tag).unwrap();
        assert_eq!(tag[..8], [0xd9, 0xe2, 0x8a, 0x20, 0x29, 0x70, 0x38, 0x71]);
        assert_eq!(
            tag[24..],
            [0x1e, 0xd4, 0x12, 0x81, 0xd9, 0x0e, 0xad, 0x01, 0x84, 0xdb][2..]
        );
    }

    #[test]
    fn refuses_costs_without_sense() {
        let refused = |kibibytes, passes, lanes| {
            let cost = Cost {
                kibibytes,
                passes,
                lanes,
            };
            argon2id(&Input::default(), cost, &mut [0; 32]) == Err(Argon2Error::BadCost)
        };
        assert!(refused(7, 1, 1) && refused(64, 0, 1) && refused(64, 1, 0) && refused(64, 1, 9));
    }
}
