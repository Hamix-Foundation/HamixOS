const BLOCK: usize = 64;
const LENGTH_BYTES: usize = 8;
const STEPS: usize = 80;
const INNER_PAD: u8 = 0x36;
const OUTER_PAD: u8 = 0x5c;
const START: [u32; 5] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];

pub const DIGEST_BYTES: usize = 20;
pub type Digest = [u8; DIGEST_BYTES];

#[derive(Clone)]
struct Sha1 {
    state: [u32; 5],
    block: [u8; BLOCK],
    total: usize,
}

impl Sha1 {
    const fn new() -> Self {
        Self {
            state: START,
            block: [0; BLOCK],
            total: 0,
        }
    }

    fn compress(&mut self) {
        let mut w = [0u32; STEPS];
        for (word, bytes) in w.iter_mut().zip(self.block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for i in 16..STEPS {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = self.state;
        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i / 20 {
                0 => ((b & c) | (!b & d), 0x5a82_7999),
                1 => (b ^ c ^ d, 0x6ed9_eba1),
                2 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc_u32),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let next = a.rotate_left(5).wrapping_add(f).wrapping_add(e);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, next.wrapping_add(k).wrapping_add(*word));
        }
        for (state, value) in self.state.iter_mut().zip([a, b, c, d, e]) {
            *state = state.wrapping_add(value);
        }
    }

    fn push(&mut self, byte: u8) {
        self.block[self.total % BLOCK] = byte;
        self.total += 1;
        if self.total.is_multiple_of(BLOCK) {
            self.compress();
        }
    }

    fn update(&mut self, data: &[u8]) {
        data.iter().for_each(|&byte| self.push(byte));
    }

    fn finish(mut self) -> Digest {
        let bits = (self.total as u64 * 8).to_be_bytes();
        self.push(0x80);
        while self.total % BLOCK != BLOCK - LENGTH_BYTES {
            self.push(0);
        }
        self.update(&bits);
        let mut digest = Digest::default();
        for (out, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            *out = word.to_be_bytes();
        }
        digest
    }
}

pub struct Hmac {
    inner: Sha1,
    outer: Sha1,
}

impl Hmac {
    pub fn new(key: &[u8]) -> Self {
        let mut padded = [0; BLOCK];
        match key.len() <= BLOCK {
            true => padded[..key.len()].copy_from_slice(key),
            false => {
                let mut long = Sha1::new();
                long.update(key);
                padded[..DIGEST_BYTES].copy_from_slice(&long.finish());
            }
        }
        let start = |pad: u8| {
            let mut hash = Sha1::new();
            hash.update(&padded.map(|byte| byte ^ pad));
            hash
        };
        Self {
            inner: start(INNER_PAD),
            outer: start(OUTER_PAD),
        }
    }

    pub fn of(&self, parts: &[&[u8]]) -> Digest {
        let mut inner = self.inner.clone();
        parts.iter().for_each(|part| inner.update(part));
        let mut outer = self.outer.clone();
        outer.update(&inner.finish());
        outer.finish()
    }
}

pub fn stretch(password: &[u8], salt: &[u8], rounds: usize, out: &mut [u8]) {
    let hmac = Hmac::new(password);
    for (chunk, number) in out.chunks_mut(DIGEST_BYTES).zip(1u32..) {
        let mut last = hmac.of(&[salt, &number.to_be_bytes()]);
        let mut sum = last;
        for _ in 1..rounds {
            last = hmac.of(&[&last]);
            sum.iter_mut().zip(last).for_each(|(a, b)| *a ^= b);
        }
        chunk.copy_from_slice(&sum[..chunk.len()]);
    }
}

pub fn expand(key: &[u8], label: &[u8], context: &[u8], out: &mut [u8]) {
    let hmac = Hmac::new(key);
    for (chunk, number) in out.chunks_mut(DIGEST_BYTES).zip(0u8..) {
        chunk.copy_from_slice(&hmac.of(&[label, &[0], context, &[number]])[..chunk.len()]);
    }
}
