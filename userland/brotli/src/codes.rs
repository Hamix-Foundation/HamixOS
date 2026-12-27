use alloc::vec;
use alloc::vec::Vec;

use crate::BrotliError;
use crate::bits::Bits;

const MAX_LENGTH: usize = 15;
const FAST_BITS: u32 = 9;
const LENGTH_ORDER: [usize; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];
const REPEAT_LAST: u16 = 16;
const DEFAULT_LENGTH: u8 = 8;
const FULL: u32 = 1 << MAX_LENGTH;

pub struct Code {
    fast: Vec<(u16, u8)>,
    counts: [u16; MAX_LENGTH + 1],
    symbols: Vec<u16>,
    only: Option<u16>,
}

impl Code {
    fn single(symbol: u16) -> Self {
        Self {
            fast: Vec::new(),
            counts: [0; MAX_LENGTH + 1],
            symbols: Vec::new(),
            only: Some(symbol),
        }
    }

    fn new(lengths: &[u8]) -> Self {
        let mut counts = [0u16; MAX_LENGTH + 1];
        lengths
            .iter()
            .filter(|l| **l > 0)
            .for_each(|l| counts[usize::from(*l)] += 1);
        let mut starts = [0u16; MAX_LENGTH + 2];
        for length in 1..=MAX_LENGTH {
            starts[length + 1] = starts[length] + counts[length];
        }
        let mut symbols = vec![0u16; usize::from(starts[MAX_LENGTH + 1])];
        let mut fast = vec![(0u16, 0u8); 1 << FAST_BITS];
        let mut code = [0u32; MAX_LENGTH + 2];
        for length in 1..=MAX_LENGTH {
            code[length + 1] = (code[length] + u32::from(counts[length])) << 1;
        }
        for (symbol, length) in lengths.iter().enumerate().filter(|(_, l)| **l > 0) {
            let index = usize::from(*length);
            symbols[usize::from(starts[index])] = symbol as u16;
            starts[index] += 1;
            let own = code[index];
            code[index] += 1;
            let length = u32::from(*length);
            if length <= FAST_BITS {
                let reversed = (own.reverse_bits() >> (32 - length)) as usize;
                for slot in (reversed..1 << FAST_BITS).step_by(1 << length) {
                    fast[slot] = (symbol as u16, length as u8);
                }
            }
        }
        Self {
            fast,
            counts,
            symbols,
            only: None,
        }
    }

    pub fn read(&self, bits: &mut Bits) -> Result<usize, BrotliError> {
        if let Some(only) = self.only {
            return Ok(usize::from(only));
        }
        let peeked = bits.peek(MAX_LENGTH as u32);
        let (symbol, length) = self.fast[peeked & ((1 << FAST_BITS) - 1)];
        if length > 0 {
            bits.skip(u32::from(length))?;
            return Ok(usize::from(symbol));
        }
        let (mut code, mut first, mut index) = (0usize, 0usize, 0usize);
        for length in 1..=MAX_LENGTH {
            code |= (peeked >> (length - 1)) & 1;
            let count = usize::from(self.counts[length]);
            if code < first + count {
                bits.skip(length as u32)?;
                return Ok(usize::from(self.symbols[index + code - first]));
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(BrotliError::Malformed)
    }

    pub fn load(bits: &mut Bits, alphabet: usize) -> Result<Self, BrotliError> {
        match bits.take(2)? {
            1 => Self::simple(bits, alphabet),
            skipped => Self::complex(bits, alphabet, skipped),
        }
    }

    fn simple(bits: &mut Bits, alphabet: usize) -> Result<Self, BrotliError> {
        let width = usize::BITS - (alphabet - 1).leading_zeros();
        let count = bits.take(2)? + 1;
        let mut symbols = [0usize; 4];
        for i in 0..count {
            symbols[i] = bits.take(width)?;
            if symbols[i] >= alphabet || symbols[..i].contains(&symbols[i]) {
                return Err(BrotliError::Malformed);
            }
        }
        let shape: &[u8] = match count {
            1 => return Ok(Self::single(symbols[0] as u16)),
            2 => &[1, 1],
            3 => &[1, 2, 2],
            _ if bits.flag()? => &[1, 2, 3, 3],
            _ => &[2, 2, 2, 2],
        };
        let mut lengths = vec![0u8; alphabet];
        for (symbol, length) in symbols.iter().zip(shape) {
            lengths[*symbol] = *length;
        }
        Ok(Self::new(&lengths))
    }

    fn complex(bits: &mut Bits, alphabet: usize, skipped: usize) -> Result<Self, BrotliError> {
        const VALUES: [(u8, u32); 16] = [
            (0, 2),
            (4, 2),
            (3, 2),
            (2, 3),
            (0, 2),
            (4, 2),
            (3, 2),
            (1, 4),
            (0, 2),
            (4, 2),
            (3, 2),
            (2, 3),
            (0, 2),
            (4, 2),
            (3, 2),
            (5, 4),
        ];
        let mut own = [0u8; 18];
        let (mut space, mut used) = (32i32, 0);
        for slot in LENGTH_ORDER.into_iter().skip(skipped) {
            if space <= 0 {
                break;
            }
            let (length, width) = VALUES[bits.peek(4)];
            bits.skip(width)?;
            own[slot] = length;
            if length > 0 {
                space -= 32 >> length;
                used += 1;
            }
        }
        if used != 1 && space != 0 {
            return Err(BrotliError::Malformed);
        }
        let inner = match used {
            1 => Self::single(own.iter().position(|l| *l > 0).unwrap_or(0) as u16),
            _ => Self::new(&own),
        };
        let mut lengths = vec![0u8; alphabet];
        let (mut at, mut space, mut last) = (0, FULL, DEFAULT_LENGTH);
        let (mut repeat, mut repeated) = (0usize, 0u8);
        while at < alphabet && space > 0 {
            let symbol = inner.read(bits)? as u16;
            if symbol < REPEAT_LAST {
                lengths[at] = symbol as u8;
                at += 1;
                repeat = 0;
                if symbol > 0 {
                    last = symbol as u8;
                    space = space.checked_sub(FULL >> symbol).ok_or(BrotliError::Malformed)?;
                }
                continue;
            }
            let (width, length) = if symbol == REPEAT_LAST { (2, last) } else { (3, 0) };
            if repeated != length {
                (repeat, repeated) = (0, length);
            }
            let before = repeat;
            if repeat > 0 {
                repeat = (repeat - 2) << width;
            }
            repeat += bits.take(width)? + 3;
            let more = repeat - before;
            if at + more > alphabet {
                return Err(BrotliError::Malformed);
            }
            lengths[at..at + more].fill(length);
            at += more;
            if length > 0 {
                let taken = (more as u32) << (MAX_LENGTH - usize::from(length));
                space = space.checked_sub(taken).ok_or(BrotliError::Malformed)?;
            }
        }
        match space {
            0 => Ok(Self::new(&lengths)),
            _ => Err(BrotliError::Malformed),
        }
    }
}
