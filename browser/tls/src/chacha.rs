const SIGMA: [u32; 4] = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574];
const BLOCK: usize = 64;
const LOW_44: u64 = 0xfff_ffff_ffff;
const LOW_42: u64 = 0x3ff_ffff_ffff;

pub struct ChaChaPoly {
    key: [u32; 8],
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn long(bytes: &[u8]) -> u64 {
    u64::from(word(bytes)) | u64::from(word(&bytes[4..])) << 32
}

fn quarter(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(7);
}

struct Poly1305 {
    r: [u64; 3],
    h: [u64; 3],
    pad: [u64; 2],
}

impl Poly1305 {
    fn new(key: &[u8]) -> Self {
        let (t0, t1) = (long(key), long(&key[8..]));
        Self {
            r: [
                t0 & 0xffc_0fff_ffff,
                (t0 >> 44 | t1 << 20) & 0xfff_ffc0_ffff,
                (t1 >> 24) & 0x00f_ffff_fc0f,
            ],
            h: [0; 3],
            pad: [long(&key[16..]), long(&key[24..])],
        }
    }

    fn block(&mut self, m: &[u8]) {
        let [r0, r1, r2] = self.r.map(u128::from);
        let (s1, s2) = (r1 * 20, r2 * 20);
        let (t0, t1) = (long(m), long(&m[8..]));
        let h0 = u128::from(self.h[0] + (t0 & LOW_44));
        let h1 = u128::from(self.h[1] + ((t0 >> 44 | t1 << 20) & LOW_44));
        let h2 = u128::from(self.h[2] + ((t1 >> 24) & LOW_42 | 1 << 40));
        let d0 = h0 * r0 + h1 * s2 + h2 * s1;
        let d1 = h0 * r1 + h1 * r0 + h2 * s2 + (d0 >> 44);
        let d2 = h0 * r2 + h1 * r1 + h2 * r0 + (d1 >> 44);
        let low = (d0 as u64 & LOW_44) + (d2 >> 42) as u64 * 5;
        self.h = [low & LOW_44, (d1 as u64 & LOW_44) + (low >> 44), d2 as u64 & LOW_42];
    }

    fn update_padded(&mut self, data: &[u8]) {
        let (blocks, rest) = data.as_chunks::<16>();
        for block in blocks {
            self.block(block);
        }
        if !rest.is_empty() {
            let mut last = [0u8; 16];
            last[..rest.len()].copy_from_slice(rest);
            self.block(&last);
        }
    }

    fn finish(self) -> [u8; 16] {
        let [mut h0, mut h1, mut h2] = self.h;
        for _ in 0..2 {
            h2 += h1 >> 44;
            h1 &= LOW_44;
            h0 += (h2 >> 42) * 5;
            h2 &= LOW_42;
            h1 += h0 >> 44;
            h0 &= LOW_44;
        }
        let g0 = h0 + 5;
        let g1 = h1 + (g0 >> 44);
        let g2 = (h2 + (g1 >> 44)).wrapping_sub(1 << 42);
        let keep = (g2 >> 63).wrapping_neg();
        h0 = h0 & keep | g0 & LOW_44 & !keep;
        h1 = h1 & keep | g1 & LOW_44 & !keep;
        h2 = h2 & keep | g2 & !keep;
        let low = u128::from(h0 | h1 << 44) + u128::from(self.pad[0]);
        let high = (h1 >> 20 | h2 << 24)
            .wrapping_add(self.pad[1])
            .wrapping_add((low >> 64) as u64);
        let mut tag = [0u8; 16];
        tag[..8].copy_from_slice(&(low as u64).to_le_bytes());
        tag[8..].copy_from_slice(&high.to_le_bytes());
        tag
    }
}

impl ChaChaPoly {
    pub fn new(key: &[u8; 32]) -> Self {
        Self {
            key: core::array::from_fn(|i| word(&key[4 * i..])),
        }
    }

    fn block(&self, counter: u32, nonce: &[u8; 12]) -> [u8; BLOCK] {
        let mut initial = [0u32; 16];
        initial[..4].copy_from_slice(&SIGMA);
        initial[4..12].copy_from_slice(&self.key);
        initial[12] = counter;
        for i in 0..3 {
            initial[13 + i] = word(&nonce[4 * i..]);
        }
        let mut s = initial;
        for _ in 0..10 {
            quarter(&mut s, 0, 4, 8, 12);
            quarter(&mut s, 1, 5, 9, 13);
            quarter(&mut s, 2, 6, 10, 14);
            quarter(&mut s, 3, 7, 11, 15);
            quarter(&mut s, 0, 5, 10, 15);
            quarter(&mut s, 1, 6, 11, 12);
            quarter(&mut s, 2, 7, 8, 13);
            quarter(&mut s, 3, 4, 9, 14);
        }
        let mut out = [0u8; BLOCK];
        for (bytes, (a, b)) in out.as_chunks_mut::<4>().0.iter_mut().zip(s.iter().zip(initial)) {
            *bytes = a.wrapping_add(b).to_le_bytes();
        }
        out
    }

    pub fn apply(&self, nonce: &[u8; 12], data: &mut [u8]) {
        for (i, chunk) in data.chunks_mut(BLOCK).enumerate() {
            let stream = self.block(i as u32 + 1, nonce);
            chunk.iter_mut().zip(stream).for_each(|(d, k)| *d ^= k);
        }
    }

    pub fn tag(&self, nonce: &[u8; 12], extra: &[u8], sealed: &[u8]) -> [u8; 16] {
        let mut poly = Poly1305::new(&self.block(0, nonce)[..32]);
        poly.update_padded(extra);
        poly.update_padded(sealed);
        let mut lengths = [0u8; 16];
        lengths[..8].copy_from_slice(&(extra.len() as u64).to_le_bytes());
        lengths[8..].copy_from_slice(&(sealed.len() as u64).to_le_bytes());
        poly.block(&lengths);
        poly.finish()
    }
}
