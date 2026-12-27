use alloc::vec::Vec;

const BLOCK: usize = 16;
const PARALLEL: usize = 8;
const BATCH: usize = BLOCK * PARALLEL;
const ROUND_CONSTANTS: [u8; 10] = [1, 2, 4, 8, 16, 32, 64, 128, 0x1b, 0x36];

type Planes = [u128; 8];

const fn repeat(lane: u16) -> u128 {
    lane as u128 * 0x0001_0001_0001_0001_0001_0001_0001_0001
}

fn transpose(mut x: u64) -> u64 {
    let t = (x ^ (x >> 7)) & 0x00aa_00aa_00aa_00aa;
    x ^= t ^ (t << 7);
    let t = (x ^ (x >> 14)) & 0x0000_cccc_0000_cccc;
    x ^= t ^ (t << 14);
    let t = (x ^ (x >> 28)) & 0x0000_0000_f0f0_f0f0;
    x ^ t ^ (t << 28)
}

fn slice_bits(bytes: &[u8; BATCH]) -> Planes {
    let mut planes = [0u128; 8];
    for (k, group) in bytes.as_chunks::<8>().0.iter().enumerate() {
        let bits = transpose(u64::from_le_bytes(*group)).to_le_bytes();
        for (plane, byte) in planes.iter_mut().zip(bits) {
            *plane |= u128::from(byte) << (8 * k);
        }
    }
    planes
}

fn join_bits(planes: &Planes) -> [u8; BATCH] {
    let mut bytes = [0u8; BATCH];
    for (k, group) in bytes.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let bits: [u8; 8] = core::array::from_fn(|i| (planes[i] >> (8 * k)) as u8);
        *group = transpose(u64::from_le_bytes(bits)).to_le_bytes();
    }
    bytes
}

fn substitute(q: &mut Planes) {
    let [x7, x6, x5, x4, x3, x2, x1, x0] = *q;
    let y14 = x3 ^ x5;
    let y13 = x0 ^ x6;
    let y9 = x0 ^ x3;
    let y8 = x0 ^ x5;
    let t0 = x1 ^ x2;
    let y1 = t0 ^ x7;
    let y4 = y1 ^ x3;
    let y12 = y13 ^ y14;
    let y2 = y1 ^ x0;
    let y5 = y1 ^ x6;
    let y3 = y5 ^ y8;
    let t1 = x4 ^ y12;
    let y15 = t1 ^ x5;
    let y20 = t1 ^ x1;
    let y6 = y15 ^ x7;
    let y10 = y15 ^ t0;
    let y11 = y20 ^ y9;
    let y7 = x7 ^ y11;
    let y17 = y10 ^ y11;
    let y19 = y10 ^ y8;
    let y16 = t0 ^ y11;
    let y21 = y13 ^ y16;
    let y18 = x0 ^ y16;
    let t2 = y12 & y15;
    let t4 = (y3 & y6) ^ t2;
    let t6 = (y4 & x7) ^ t2;
    let t7 = y13 & y16;
    let t9 = (y5 & y1) ^ t7;
    let t11 = (y2 & y7) ^ t7;
    let t12 = y9 & y11;
    let t14 = (y14 & y17) ^ t12;
    let t16 = (y8 & y10) ^ t12;
    let t21 = t4 ^ t14 ^ y20;
    let t22 = t6 ^ t16 ^ y19;
    let t23 = t9 ^ t14 ^ y21;
    let t24 = t11 ^ t16 ^ y18;
    let t25 = t21 ^ t22;
    let t26 = t21 & t23;
    let t27 = t24 ^ t26;
    let t29 = (t25 & t27) ^ t22;
    let t30 = t23 ^ t24;
    let t31 = t22 ^ t26;
    let t33 = (t31 & t30) ^ t24;
    let t34 = t23 ^ t33;
    let t35 = t27 ^ t33;
    let t36 = t24 & t35;
    let t37 = t36 ^ t34;
    let t38 = t27 ^ t36;
    let t40 = t25 ^ (t29 & t38);
    let t41 = t40 ^ t37;
    let t42 = t29 ^ t33;
    let t43 = t29 ^ t40;
    let t44 = t33 ^ t37;
    let t45 = t42 ^ t41;
    let z0 = t44 & y15;
    let z1 = t37 & y6;
    let z2 = t33 & x7;
    let z3 = t43 & y16;
    let z4 = t40 & y1;
    let z5 = t29 & y7;
    let z6 = t42 & y11;
    let z7 = t45 & y17;
    let z8 = t41 & y10;
    let z9 = t44 & y12;
    let z10 = t37 & y3;
    let z11 = t33 & y4;
    let z12 = t43 & y13;
    let z13 = t40 & y5;
    let z14 = t29 & y2;
    let z15 = t42 & y9;
    let z16 = t45 & y14;
    let z17 = t41 & y8;
    let t46 = z15 ^ z16;
    let t47 = z10 ^ z11;
    let t48 = z5 ^ z13;
    let t49 = z9 ^ z10;
    let t50 = z2 ^ z12;
    let t51 = z2 ^ z5;
    let t52 = z7 ^ z8;
    let t53 = z0 ^ z3;
    let t54 = z6 ^ z7;
    let t55 = z16 ^ z17;
    let t56 = z12 ^ t48;
    let t57 = t50 ^ t53;
    let t58 = z4 ^ t46;
    let t59 = z3 ^ t54;
    let t60 = t46 ^ t57;
    let t61 = z14 ^ t57;
    let t62 = t52 ^ t58;
    let t63 = t49 ^ t58;
    let t64 = z4 ^ t59;
    let t65 = t61 ^ t62;
    let t66 = z1 ^ t63;
    let s0 = t59 ^ t63;
    let s6 = t56 ^ !t62;
    let s7 = t48 ^ !t60;
    let t67 = t64 ^ t65;
    let s3 = t53 ^ t66;
    let s4 = t51 ^ t66;
    let s5 = t47 ^ t65;
    let s1 = t64 ^ !s3;
    let s2 = t55 ^ !t67;
    *q = [s7, s6, s5, s4, s3, s2, s1, s0];
}

fn shift_rows(q: &mut Planes) {
    for x in q {
        *x = *x & repeat(0x1111)
            | (*x >> 4) & repeat(0x0222)
            | (*x << 12) & repeat(0x2000)
            | (*x >> 8) & repeat(0x0044)
            | (*x << 8) & repeat(0x4400)
            | (*x >> 12) & repeat(0x0008)
            | (*x << 4) & repeat(0x8880);
    }
}

fn next_row(x: u128) -> u128 {
    (x >> 1) & repeat(0x7777) | (x << 3) & repeat(0x8888)
}

fn mix_columns(q: &mut Planes) {
    let r = q.map(next_row);
    let sum: Planes = core::array::from_fn(|i| q[i] ^ r[i]);
    let twice = [
        sum[7],
        sum[0] ^ sum[7],
        sum[1],
        sum[2] ^ sum[7],
        sum[3] ^ sum[7],
        sum[4],
        sum[5],
        sum[6],
    ];
    *q = core::array::from_fn(|i| twice[i] ^ r[i] ^ next_row(next_row(sum[i])));
}

fn add_key(q: &mut Planes, key: &Planes) {
    q.iter_mut().zip(key).for_each(|(a, b)| *a ^= b);
}

pub fn substitute_word(word: [u8; 4]) -> [u8; 4] {
    let mut batch = [0u8; BATCH];
    batch[..4].copy_from_slice(&word);
    let mut planes = slice_bits(&batch);
    substitute(&mut planes);
    let out = join_bits(&planes);
    [out[0], out[1], out[2], out[3]]
}

struct Aes {
    keys: Vec<Planes>,
}

impl Aes {
    fn new(key: &[u8]) -> Self {
        let words = key.len() / 4;
        let rounds = words + 6;
        let mut w: Vec<[u8; 4]> = key.as_chunks::<4>().0.to_vec();
        for i in words..4 * (rounds + 1) {
            let mut t = w[i - 1];
            if i % words == 0 {
                t.rotate_left(1);
                t = substitute_word(t);
                t[0] ^= ROUND_CONSTANTS[i / words - 1];
            } else if words > 6 && i % words == 4 {
                t = substitute_word(t);
            }
            let before = w[i - words];
            w.push(core::array::from_fn(|k| before[k] ^ t[k]));
        }
        let keys = w.as_chunks::<4>().0.iter().map(|round| {
            let mut batch = [0u8; BATCH];
            for (i, byte) in batch.iter_mut().enumerate() {
                *byte = round[(i / 4) % 4][i % 4];
            }
            slice_bits(&batch)
        });
        Self { keys: keys.collect() }
    }

    fn encrypt(&self, blocks: &[u8; BATCH]) -> [u8; BATCH] {
        let mut q = slice_bits(blocks);
        let last = self.keys.len() - 1;
        add_key(&mut q, &self.keys[0]);
        for key in &self.keys[1..last] {
            substitute(&mut q);
            shift_rows(&mut q);
            mix_columns(&mut q);
            add_key(&mut q, key);
        }
        substitute(&mut q);
        shift_rows(&mut q);
        add_key(&mut q, &self.keys[last]);
        join_bits(&q)
    }

    fn encrypt_one(&self, block: [u8; BLOCK]) -> [u8; BLOCK] {
        let mut batch = [0u8; BATCH];
        batch[..BLOCK].copy_from_slice(&block);
        let out = self.encrypt(&batch);
        core::array::from_fn(|i| out[i])
    }
}

fn carryless(x: u64, y: u64) -> u64 {
    const HOLES: u64 = 0x1111_1111_1111_1111;
    let split = |v: u64| -> [u64; 4] { core::array::from_fn(|i| v & (HOLES << i)) };
    let (x, y) = (split(x), split(y));
    (0..4).fold(0, |all, k| {
        let z = (0..4).fold(0u64, |z, i| z ^ x[i].wrapping_mul(y[(4 + k - i) % 4]));
        all | z & (HOLES << k)
    })
}

struct Ghash {
    h: [u64; 3],
    reversed: [u64; 3],
    y0: u64,
    y1: u64,
}

impl Ghash {
    fn new(h: [u8; BLOCK]) -> Self {
        let h = u128::from_be_bytes(h);
        let (h1, h0) = ((h >> 64) as u64, h as u64);
        let (h0r, h1r) = (h0.reverse_bits(), h1.reverse_bits());
        Self {
            h: [h0, h1, h0 ^ h1],
            reversed: [h0r, h1r, h0r ^ h1r],
            y0: 0,
            y1: 0,
        }
    }

    fn block(&mut self, block: [u8; BLOCK]) {
        let m = u128::from_be_bytes(block);
        let y1 = self.y1 ^ (m >> 64) as u64;
        let y0 = self.y0 ^ m as u64;
        let (y0r, y1r) = (y0.reverse_bits(), y1.reverse_bits());
        let z0 = carryless(y0, self.h[0]);
        let z1 = carryless(y1, self.h[1]);
        let z2 = carryless(y0 ^ y1, self.h[2]) ^ z0 ^ z1;
        let z0h = carryless(y0r, self.reversed[0]);
        let z1h = carryless(y1r, self.reversed[1]);
        let z2h = carryless(y0r ^ y1r, self.reversed[2]) ^ z0h ^ z1h;
        let half = |z: u64| z.reverse_bits() >> 1;
        let (v0, v1) = (z0, half(z0h) ^ z2);
        let (v2, v3) = (z1 ^ half(z2h), half(z1h));
        let v3 = v3 << 1 | v2 >> 63;
        let v2 = v2 << 1 | v1 >> 63;
        let v1 = v1 << 1 | v0 >> 63;
        let v0 = v0 << 1;
        let down = |v: u64| v ^ v >> 1 ^ v >> 2 ^ v >> 7;
        let up = |v: u64| v << 63 ^ v << 62 ^ v << 57;
        let v2 = v2 ^ down(v0);
        let v1 = v1 ^ up(v0);
        self.y1 = v3 ^ down(v1);
        self.y0 = v2 ^ up(v1);
    }

    fn update(&mut self, data: &[u8]) {
        for chunk in data.chunks(BLOCK) {
            let mut block = [0u8; BLOCK];
            block[..chunk.len()].copy_from_slice(chunk);
            self.block(block);
        }
    }
}

pub struct AesCtr {
    aes: Aes,
    counter: u128,
}

impl AesCtr {
    pub fn new(key: &[u8], counter: [u8; BLOCK]) -> Self {
        Self {
            aes: Aes::new(key),
            counter: u128::from_be_bytes(counter),
        }
    }

    pub fn apply(&mut self, data: &mut [u8]) {
        for chunk in data.chunks_mut(BATCH) {
            let mut batch = [0u8; BATCH];
            for block in batch.as_chunks_mut::<BLOCK>().0 {
                *block = self.counter.to_be_bytes();
                self.counter = self.counter.wrapping_add(1);
            }
            let stream = self.aes.encrypt(&batch);
            chunk.iter_mut().zip(stream).for_each(|(d, k)| *d ^= k);
        }
    }
}

pub struct AesGcm {
    aes: Aes,
    hash_key: [u8; BLOCK],
}

impl AesGcm {
    pub fn new(key: &[u8]) -> Self {
        let aes = Aes::new(key);
        let hash_key = aes.encrypt_one([0; BLOCK]);
        Self { aes, hash_key }
    }

    pub fn apply(&self, nonce: &[u8; 12], data: &mut [u8]) {
        let mut counter = 2u32;
        for chunk in data.chunks_mut(BATCH) {
            let mut batch = [0u8; BATCH];
            for block in batch.as_chunks_mut::<BLOCK>().0 {
                block[..12].copy_from_slice(nonce);
                block[12..].copy_from_slice(&counter.to_be_bytes());
                counter = counter.wrapping_add(1);
            }
            let stream = self.aes.encrypt(&batch);
            chunk.iter_mut().zip(stream).for_each(|(d, k)| *d ^= k);
        }
    }

    pub fn tag(&self, nonce: &[u8; 12], extra: &[u8], sealed: &[u8]) -> [u8; 16] {
        let mut hash = Ghash::new(self.hash_key);
        hash.update(extra);
        hash.update(sealed);
        hash.block(((((extra.len() as u128) * 8) << 64) | ((sealed.len() as u128) * 8)).to_be_bytes());
        let mut first = [0u8; BLOCK];
        first[..12].copy_from_slice(nonce);
        first[15] = 1;
        let mask = u128::from_be_bytes(self.aes.encrypt_one(first));
        ((u128::from(hash.y1) << 64 | u128::from(hash.y0)) ^ mask).to_be_bytes()
    }
}
