use alloc::vec;
use alloc::vec::Vec;

use crate::InflateError;

const FAST_BITS: u32 = 10;
const MAX_BITS: usize = 15;

pub struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    hold: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    pub const fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            at: 0,
            hold: 0,
            count: 0,
        }
    }

    fn refill(&mut self) {
        while self.count <= 56 {
            let Some(byte) = self.data.get(self.at) else {
                return;
            };
            self.hold |= u64::from(*byte) << self.count;
            self.at += 1;
            self.count += 8;
        }
    }

    pub fn take(&mut self, bits: u32) -> Result<u32, InflateError> {
        if self.count < bits {
            self.refill();
            if self.count < bits {
                return Err(InflateError::Truncated);
            }
        }
        let value = (self.hold & ((1 << bits) - 1)) as u32;
        self.hold >>= bits;
        self.count -= bits;
        Ok(value)
    }

    pub fn align(&mut self) {
        let extra = self.count % 8;
        self.hold >>= extra;
        self.count -= extra;
    }

    pub fn bytes(&mut self, length: usize) -> Result<&'a [u8], InflateError> {
        self.at -= (self.count / 8) as usize;
        self.hold = 0;
        self.count = 0;
        let end = self.at.checked_add(length).ok_or(InflateError::Truncated)?;
        let bytes = self.data.get(self.at..end).ok_or(InflateError::Truncated)?;
        self.at = end;
        Ok(bytes)
    }
}

pub struct Tree {
    fast: Vec<u16>,
    counts: [u16; MAX_BITS + 1],
    symbols: Vec<u16>,
}

impl Tree {
    pub fn new(lengths: &[u8]) -> Result<Self, InflateError> {
        let mut counts = [0u16; MAX_BITS + 1];
        for &length in lengths {
            counts[usize::from(length)] += 1;
        }
        counts[0] = 0;
        let mut left = 1i32;
        for &count in &counts[1..] {
            left = left * 2 - i32::from(count);
            if left < 0 {
                return Err(InflateError::BadCode);
            }
        }
        let mut offsets = [0u16; MAX_BITS + 2];
        let mut next = [0u16; MAX_BITS + 2];
        for i in 1..=MAX_BITS {
            offsets[i + 1] = offsets[i] + counts[i];
            next[i + 1] = (next[i] + counts[i]) << 1;
        }
        let mut symbols = vec![0u16; usize::from(offsets[MAX_BITS + 1])];
        let mut fast = vec![0u16; 1 << FAST_BITS];
        for (symbol, &length) in lengths.iter().enumerate().filter(|(_, l)| **l != 0) {
            let l = usize::from(length);
            symbols[usize::from(offsets[l])] = symbol as u16;
            offsets[l] += 1;
            let code = next[l];
            next[l] += 1;
            if u32::from(length) <= FAST_BITS {
                let reversed = usize::from(code.reverse_bits() >> (16 - l));
                let entry = (symbol as u16) << 4 | u16::from(length);
                fast.iter_mut()
                    .skip(reversed)
                    .step_by(1 << l)
                    .for_each(|slot| *slot = entry);
            }
        }
        Ok(Self { fast, counts, symbols })
    }

    pub fn decode(&self, bits: &mut Bits) -> Result<u16, InflateError> {
        if bits.count < MAX_BITS as u32 {
            bits.refill();
        }
        let entry = self.fast[(bits.hold & ((1 << FAST_BITS) - 1)) as usize];
        let length = u32::from(entry & 15);
        if length != 0 && length <= bits.count {
            bits.hold >>= length;
            bits.count -= length;
            return Ok(entry >> 4);
        }
        self.decode_slowly(bits)
    }

    fn decode_slowly(&self, bits: &mut Bits) -> Result<u16, InflateError> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for length in 1..=MAX_BITS {
            code |= bits.take(1)? as i32;
            let count = i32::from(self.counts[length]);
            if code - count < first {
                return Ok(self.symbols[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(InflateError::BadCode)
    }
}
