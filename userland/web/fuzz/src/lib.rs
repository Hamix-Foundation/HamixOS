#![forbid(unsafe_code)]

use std::panic::{AssertUnwindSafe, catch_unwind};

const TELLING: [&[u8]; 12] = [
    b"\x00",
    b"\xff",
    b"\x7f\xff\xff\xff",
    b"\xff\xff\xff\xff",
    b"\x80\x00\x00\x00",
    b"<",
    b">",
    b"{",
    b"}",
    b"(",
    b"999999999999",
    b"-1",
];
const MOST_CHANGES: usize = 8;
const LONGEST_RUN: usize = 64;

pub struct Noise(u64);

impl Noise {
    pub const fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    pub fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }

    pub fn damage(&mut self, seed: &[u8]) -> Vec<u8> {
        let mut data = seed.to_vec();
        for _ in 0..=self.below(MOST_CHANGES) {
            let at = self.below(data.len() + 1);
            let end = (at + 1 + self.below(LONGEST_RUN)).min(data.len());
            match self.below(7) {
                0 if at < data.len() => data[at] ^= 1 << self.below(8),
                1 if at < data.len() => data[at] = self.below(256) as u8,
                2 => {
                    let telling = TELLING[self.below(TELLING.len())];
                    let end = (at + telling.len()).min(data.len());
                    data.splice(at..end, telling.iter().copied());
                }
                3 if at < data.len() => {
                    data.drain(at..end);
                }
                4 if at < data.len() => {
                    let copy = data[at..end].to_vec();
                    let to = self.below(data.len());
                    data.splice(to..to, copy);
                }
                5 => data.truncate(at),
                _ => data.insert(at, self.below(256) as u8),
            }
        }
        data
    }
}

pub fn survive(name: &str, seeds: &[&[u8]], rounds: usize, mut target: impl FnMut(&[u8])) {
    let mut noise = Noise::new(0x9e37_79b9_7f4a_7c15);
    for round in 0..rounds {
        let data = noise.damage(seeds[round % seeds.len()]);
        if catch_unwind(AssertUnwindSafe(|| target(&data))).is_err() {
            let kept = std::env::temp_dir().join(format!("fuzz-{name}-{round}"));
            let _ = std::fs::write(&kept, &data);
            panic!(
                "{name}: round {round} brought it down, the input is in {}",
                kept.display()
            );
        }
    }
}

#[cfg(test)]
mod tests;
