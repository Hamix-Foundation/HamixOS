use core::array::from_fn;

use crate::aes::{self, Aes256, BATCH, BLOCK_BYTES, Blocks};

pub const KEY_BYTES: usize = 2 * aes::KEY_BYTES;
pub const SECTOR: usize = 4096;

const BATCH_BYTES: usize = BATCH * BLOCK_BYTES;
const POLYNOMIAL: u128 = 0x87;

pub struct Xts {
    data: Aes256,
    tweak: Aes256,
}

#[derive(Clone, Copy)]
enum Direction {
    Seal,
    Open,
}

fn next(tweak: u128) -> u128 {
    (tweak << 1) ^ ((tweak >> 127) * POLYNOMIAL)
}

impl Xts {
    pub fn new(key: &[u8; KEY_BYTES]) -> Self {
        let half = |start: usize| from_fn(|i| key[start + i]);
        Self {
            data: Aes256::new(&half(0)),
            tweak: Aes256::new(&half(aes::KEY_BYTES)),
        }
    }

    fn first_tweaks(&self, sectors: [u64; BATCH]) -> [u128; BATCH] {
        let mut blocks: Blocks = sectors.map(|sector| u128::from(sector).to_le_bytes());
        self.tweak.encrypt(&mut blocks);
        blocks.map(u128::from_le_bytes)
    }

    fn sector(&self, mut tweak: u128, data: &mut [u8; SECTOR], direction: Direction) {
        let (batches, _) = data.as_chunks_mut::<BATCH_BYTES>();
        for batch in batches {
            let masks: [u128; BATCH] = from_fn(|_| {
                let mask = tweak;
                tweak = next(tweak);
                mask
            });
            let (parts, _) = batch.as_chunks_mut::<BLOCK_BYTES>();
            let mut blocks: Blocks = from_fn(|i| (u128::from_le_bytes(parts[i]) ^ masks[i]).to_le_bytes());
            match direction {
                Direction::Seal => self.data.encrypt(&mut blocks),
                Direction::Open => self.data.decrypt(&mut blocks),
            }
            for ((part, block), mask) in parts.iter_mut().zip(blocks).zip(masks) {
                *part = (u128::from_le_bytes(block) ^ mask).to_le_bytes();
            }
        }
    }

    fn apply(&self, first: u64, data: &mut [u8], direction: Direction) {
        let (sectors, _) = data.as_chunks_mut::<SECTOR>();
        for (group, sectors) in sectors.chunks_mut(BATCH).enumerate() {
            let start = first.wrapping_add((group * BATCH) as u64);
            let tweaks = self.first_tweaks(from_fn(|i| start.wrapping_add(i as u64)));
            for (sector, tweak) in sectors.iter_mut().zip(tweaks) {
                self.sector(tweak, sector, direction);
            }
        }
    }

    pub fn seal(&self, first: u64, data: &mut [u8]) {
        self.apply(first, data, Direction::Seal);
    }

    pub fn open(&self, first: u64, data: &mut [u8]) {
        self.apply(first, data, Direction::Open);
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    const SECTOR_NUMBER: u64 = 0x01_2345_6789;
    const SEALED_START: [u8; 32] = [
        0xd0, 0x62, 0xca, 0x9a, 0x09, 0x6f, 0x8f, 0x99, 0xd6, 0x8e, 0x26, 0xa8, 0x9e, 0x90, 0x5c, 0x13, 0x6e, 0x55,
        0x50, 0xe8, 0xae, 0xe0, 0x63, 0xd2, 0xde, 0xc9, 0x4e, 0x51, 0xa1, 0x64, 0xe8, 0xaf,
    ];
    const SEALED_END: [u8; 32] = [
        0x7f, 0x21, 0x85, 0xb4, 0xf9, 0x68, 0x81, 0xba, 0x52, 0xb9, 0xb3, 0xe8, 0xe1, 0xf6, 0xbd, 0xb2, 0x20, 0xab,
        0x0e, 0x49, 0xf0, 0xd7, 0x3b, 0x62, 0xe0, 0xab, 0xb7, 0x57, 0x19, 0x79, 0x9a, 0x9f,
    ];

    fn sample(sectors: usize) -> Vec<u8> {
        (0..sectors * SECTOR).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    #[test]
    fn matches_openssl() {
        let xts = Xts::new(&from_fn(|i| i as u8));
        let mut data = sample(1);
        xts.seal(SECTOR_NUMBER, &mut data);
        assert_eq!(data[..32], SEALED_START);
        assert_eq!(data[SECTOR - 32..], SEALED_END);
    }

    #[test]
    fn opens_what_it_sealed() {
        let xts = Xts::new(&from_fn(|i| (i * 3) as u8));
        let start = sample(19);
        let mut data = start.clone();
        xts.seal(5, &mut data);
        let mut one = Vec::from(&start[9 * SECTOR..10 * SECTOR]);
        xts.seal(14, &mut one);
        assert_eq!(data[9 * SECTOR..10 * SECTOR], one);
        xts.open(5, &mut data);
        assert!(data == start);
    }
}
