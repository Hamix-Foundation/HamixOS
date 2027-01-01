pub const LONGEST_HASH: usize = 64;

const BLOCK: usize = 128;
const ROUNDS: usize = 12;
const PARAMETERS: u64 = 0x0101_0000;
const START: [u64; 8] = [
    0x6a09_e667_f3bc_c908,
    0xbb67_ae85_84ca_a73b,
    0x3c6e_f372_fe94_f82b,
    0xa54f_f53a_5f1d_36f1,
    0x510e_527f_ade6_82d1,
    0x9b05_688c_2b3e_6c1f,
    0x1f83_d9ab_fb41_bd6b,
    0x5be0_cd19_137e_2179,
];
const ORDER: [[usize; 16]; 10] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
];
const MIXED: [[usize; 4]; 8] = [
    [0, 4, 8, 12],
    [1, 5, 9, 13],
    [2, 6, 10, 14],
    [3, 7, 11, 15],
    [0, 5, 10, 15],
    [1, 6, 11, 12],
    [2, 7, 8, 13],
    [3, 4, 9, 14],
];

pub struct Blake2b {
    state: [u64; 8],
    waiting: [u8; BLOCK],
    held: usize,
    total: u128,
    length: usize,
}

impl Blake2b {
    pub fn new(length: usize) -> Self {
        let length = length.clamp(1, LONGEST_HASH);
        let mut state = START;
        state[0] ^= PARAMETERS | length as u64;
        Self {
            state,
            waiting: [0; BLOCK],
            held: 0,
            total: 0,
            length,
        }
    }

    fn compress(&mut self, is_last: bool) {
        let words: [u64; 16] = core::array::from_fn(|i| {
            self.waiting[i * 8..]
                .first_chunk()
                .copied()
                .map_or(0, u64::from_le_bytes)
        });
        let mut v: [u64; 16] = core::array::from_fn(|i| if i < 8 { self.state[i] } else { START[i - 8] });
        v[12] ^= self.total as u64;
        v[13] ^= (self.total >> 64) as u64;
        if is_last {
            v[14] = !v[14];
        }
        for round in 0..ROUNDS {
            let order = &ORDER[round % ORDER.len()];
            for (i, &[a, b, c, d]) in MIXED.iter().enumerate() {
                v[a] = v[a].wrapping_add(v[b]).wrapping_add(words[order[2 * i]]);
                v[d] = (v[d] ^ v[a]).rotate_right(32);
                v[c] = v[c].wrapping_add(v[d]);
                v[b] = (v[b] ^ v[c]).rotate_right(24);
                v[a] = v[a].wrapping_add(v[b]).wrapping_add(words[order[2 * i + 1]]);
                v[d] = (v[d] ^ v[a]).rotate_right(16);
                v[c] = v[c].wrapping_add(v[d]);
                v[b] = (v[b] ^ v[c]).rotate_right(63);
            }
        }
        for (i, word) in self.state.iter_mut().enumerate() {
            *word ^= v[i] ^ v[i + 8];
        }
    }

    pub fn update(mut self, mut data: &[u8]) -> Self {
        while !data.is_empty() {
            if self.held == BLOCK {
                self.compress(false);
                self.held = 0;
            }
            let (now, later) = data.split_at(data.len().min(BLOCK - self.held));
            self.waiting[self.held..self.held + now.len()].copy_from_slice(now);
            self.held += now.len();
            self.total += now.len() as u128;
            data = later;
        }
        self
    }

    pub fn finish(mut self, out: &mut [u8]) {
        self.waiting[self.held..].fill(0);
        self.compress(true);
        let bytes: [[u8; 8]; 8] = self.state.map(u64::to_le_bytes);
        out.iter_mut()
            .zip(&bytes.as_flattened()[..self.length])
            .for_each(|(out, byte)| *out = *byte);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_rfc_7693() {
        let mut out = [0; LONGEST_HASH];
        Blake2b::new(LONGEST_HASH).update(b"abc").finish(&mut out);
        assert_eq!(out[..8], [0xba, 0x80, 0xa5, 0x3f, 0x98, 0x1c, 0x4d, 0x0d]);
        assert_eq!(
            out[56..],
            [
                0x18, 0xd3, 0x8a, 0xa8, 0xdb, 0xf1, 0x92, 0x5a, 0xb9, 0x23, 0x86, 0xed, 0xd4, 0x00, 0x99, 0x23
            ][8..]
        );
    }

    #[test]
    fn pieces_do_not_matter() {
        let data: [u8; 300] = core::array::from_fn(|i| i as u8);
        let (mut whole, mut parts) = ([0; 32], [0; 32]);
        Blake2b::new(32).update(&data).finish(&mut whole);
        let hash = data.chunks(7).fold(Blake2b::new(32), |hash, part| hash.update(part));
        hash.finish(&mut parts);
        assert_eq!(whole, parts);
    }
}
