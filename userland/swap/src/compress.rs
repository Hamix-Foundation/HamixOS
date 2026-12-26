use crate::store::SEGMENT;

const LEAST_MATCH: usize = 4;
const TAIL: usize = 12;
const TABLE_BITS: u32 = 13;
const SPREAD: u32 = 2_654_435_761;
const NIBBLE: usize = 15;
const BYTE: usize = 255;
const SEARCH_SHIFT: usize = 5;

pub struct Compressor {
    seen: [u16; 1 << TABLE_BITS],
}

struct Output<'a> {
    bytes: &'a mut [u8],
    used: usize,
}

impl Output<'_> {
    fn put(&mut self, data: &[u8]) -> Option<()> {
        let end = self.used + data.len();
        self.bytes.get_mut(self.used..end)?.copy_from_slice(data);
        self.used = end;
        Some(())
    }

    fn length(&mut self, mut rest: usize) -> Option<()> {
        while rest >= BYTE {
            self.put(&[BYTE as u8])?;
            rest -= BYTE;
        }
        self.put(&[rest as u8])
    }

    fn sequence(&mut self, literals: &[u8], found: Option<(usize, usize)>) -> Option<()> {
        let extra = found.map_or(0, |(_, length)| length - LEAST_MATCH);
        let token = literals.len().min(NIBBLE) << 4 | extra.min(NIBBLE);
        self.put(&[token as u8])?;
        if literals.len() >= NIBBLE {
            self.length(literals.len() - NIBBLE)?;
        }
        self.put(literals)?;
        if let Some((distance, _)) = found {
            self.put(&(distance as u16).to_le_bytes())?;
            if extra >= NIBBLE {
                self.length(extra - NIBBLE)?;
            }
        }
        Some(())
    }
}

fn word(data: &[u8], at: usize) -> u32 {
    data[at..].first_chunk().copied().map_or(0, u32::from_le_bytes)
}

fn long_word(data: &[u8], at: usize) -> u64 {
    data[at..].first_chunk().copied().map_or(0, u64::from_le_bytes)
}

fn common(data: &[u8], a: usize, b: usize, limit: usize) -> usize {
    let mut length = 0;
    while b + length + 8 <= limit {
        let difference = long_word(data, a + length) ^ long_word(data, b + length);
        if difference != 0 {
            return length + (difference.trailing_zeros() / 8) as usize;
        }
        length += 8;
    }
    while b + length < limit && data[a + length] == data[b + length] {
        length += 1;
    }
    length
}

impl Default for Compressor {
    fn default() -> Self {
        Self {
            seen: [0; 1 << TABLE_BITS],
        }
    }
}

impl Compressor {
    pub fn compress(&mut self, data: &[u8; SEGMENT], out: &mut [u8]) -> Option<usize> {
        self.seen.fill(0);
        let mut out = Output { bytes: out, used: 0 };
        let limit = SEGMENT - TAIL;
        let (mut at, mut kept) = (1, 0);
        while at < limit {
            let current = word(data, at);
            let slot = (current.wrapping_mul(SPREAD) >> (u32::BITS - TABLE_BITS)) as usize;
            let earlier = usize::from(core::mem::replace(&mut self.seen[slot], at as u16));
            if earlier >= at || word(data, earlier) != current {
                at += 1 + ((at - kept) >> SEARCH_SHIFT);
                continue;
            }
            let length = LEAST_MATCH + common(data, earlier + LEAST_MATCH, at + LEAST_MATCH, limit);
            out.sequence(&data[kept..at], Some((at - earlier, length)))?;
            at += length;
            kept = at;
        }
        out.sequence(&data[kept..], None)?;
        Some(out.used)
    }
}

struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn length(&mut self, nibble: usize) -> Option<usize> {
        let mut length = nibble;
        if nibble == NIBBLE {
            loop {
                let more = usize::from(self.take(1)?[0]);
                length = length.checked_add(more)?;
                if more != BYTE {
                    break;
                }
            }
        }
        Some(length)
    }
}

pub fn decompress(packed: &[u8], out: &mut [u8; SEGMENT]) -> Option<()> {
    let mut input = Input(packed);
    let mut used = 0_usize;
    loop {
        let token = usize::from(input.take(1)?[0]);
        let count = input.length(token >> 4)?;
        let literals = input.take(count)?;
        out.get_mut(used..used.checked_add(count)?)?.copy_from_slice(literals);
        used += count;
        if input.0.is_empty() {
            return (used == SEGMENT).then_some(());
        }
        let distance = usize::from(u16::from_le_bytes(*input.take(2)?.first_chunk()?));
        let length = input.length(token & NIBBLE)?.checked_add(LEAST_MATCH)?;
        let from = used.checked_sub(distance).filter(|_| distance != 0)?;
        let end = used.checked_add(length).filter(|&end| end <= SEGMENT)?;
        if distance >= length {
            out.copy_within(from..from + length, used);
        } else {
            (used..end).for_each(|at| out[at] = out[at - distance]);
        }
        used = end;
    }
}
