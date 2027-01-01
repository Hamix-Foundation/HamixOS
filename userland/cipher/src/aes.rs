use alloc::boxed::Box;
use core::array::from_fn;

pub const KEY_BYTES: usize = 32;
pub const BLOCK_BYTES: usize = 16;
pub const BATCH: usize = 8;

const ROUNDS: usize = 14;
const KEY_WORDS: usize = KEY_BYTES / 4;
const SCHEDULE_WORDS: usize = (ROUNDS + 1) * 4;
const BITS: usize = 8;
const GROUP: usize = BITS;

pub type Block = [u8; BLOCK_BYTES];
pub type Blocks = [Block; BATCH];
type RoundKeys = [Block; ROUNDS + 1];

#[derive(Clone, Copy)]
struct Planes([u128; BITS]);

const fn in_blocks(pattern: u16) -> u128 {
    pattern as u128 * (u128::MAX / u16::MAX as u128)
}

const fn transposed(mut x: u64) -> u64 {
    let mut swap = (x ^ x >> 7) & 0x00aa_00aa_00aa_00aa;
    x ^= swap ^ swap << 7;
    swap = (x ^ x >> 14) & 0x0000_cccc_0000_cccc;
    x ^= swap ^ swap << 14;
    swap = (x ^ x >> 28) & 0x0000_0000_f0f0_f0f0;
    x ^ swap ^ swap << 28
}

impl Planes {
    fn of(blocks: &Blocks) -> Self {
        let mut planes = [[0u8; BLOCK_BYTES]; BITS];
        let (groups, _) = blocks.as_flattened().as_chunks::<GROUP>();
        for (at, group) in groups.iter().enumerate() {
            let bits = transposed(u64::from_le_bytes(*group)).to_le_bytes();
            planes.iter_mut().zip(bits).for_each(|(plane, byte)| plane[at] = byte);
        }
        Self(planes.map(u128::from_le_bytes))
    }

    fn blocks(self) -> Blocks {
        let planes = self.0.map(u128::to_le_bytes);
        let mut out = [[0; BLOCK_BYTES]; BATCH];
        let (groups, _) = out.as_flattened_mut().as_chunks_mut::<GROUP>();
        for (at, group) in groups.iter_mut().enumerate() {
            *group = transposed(u64::from_le_bytes(from_fn(|bit| planes[bit][at]))).to_le_bytes();
        }
        out
    }

    fn each(self, change: impl Fn(u128) -> u128) -> Self {
        Self(self.0.map(change))
    }

    fn plus(self, other: Self) -> Self {
        Self(from_fn(|i| self.0[i] ^ other.0[i]))
    }

    fn reduced(mut wide: [u128; 2 * BITS - 1]) -> Self {
        for high in (BITS..wide.len()).rev() {
            for low in [4, 3, 1, 0] {
                wide[high - BITS + low] ^= wide[high];
            }
        }
        Self(from_fn(|i| wide[i]))
    }

    fn times(self, other: Self) -> Self {
        let mut wide = [0; 2 * BITS - 1];
        for (i, a) in self.0.iter().enumerate() {
            for (j, b) in other.0.iter().enumerate() {
                wide[i + j] ^= a & b;
            }
        }
        Self::reduced(wide)
    }

    fn squared(self) -> Self {
        Self::reduced(from_fn(|i| if i % 2 == 0 { self.0[i / 2] } else { 0 }))
    }

    fn inverted(self) -> Self {
        let second = self.squared();
        let third = second.times(self);
        let twelfth = third.squared().squared();
        let fifteenth = twelfth.times(third);
        let high = fifteenth.squared().squared().squared().squared();
        high.times(twelfth).times(second)
    }

    fn combined(self, offsets: &[usize], constant: u8) -> Self {
        Self(from_fn(|i| {
            let sum = offsets.iter().fold(0, |sum, offset| sum ^ self.0[(i + offset) % BITS]);
            match constant >> i & 1 {
                0 => sum,
                _ => !sum,
            }
        }))
    }

    fn substituted(self) -> Self {
        self.inverted().combined(&[0, 4, 5, 6, 7], 0x63)
    }

    fn restored(self) -> Self {
        self.combined(&[2, 5, 7], 0x05).inverted()
    }

    fn shifted(self, distance: impl Fn(usize) -> usize) -> Self {
        self.each(|plane| {
            (0..4).fold(0, |all, row| {
                let bits = plane & in_blocks(0x1111 << row);
                let by = 4 * distance(row);
                let kept = (0xffff_u32 >> by) as u16;
                all | bits >> by & in_blocks(kept) | bits << (16 - by) & in_blocks(!kept)
            })
        })
    }

    fn turned(self, by: u32) -> Self {
        let kept = 0xf >> by;
        let (low, high) = (in_blocks(kept * 0x1111), in_blocks((0xf ^ kept) * 0x1111));
        self.each(|plane| plane >> by & low | plane << (4 - by) & high)
    }

    fn doubled(self) -> Self {
        let p = self.0;
        Self([p[7], p[0] ^ p[7], p[1], p[2] ^ p[7], p[3] ^ p[7], p[4], p[5], p[6]])
    }

    fn mixed(self) -> Self {
        let next = self.turned(1);
        let others = next.plus(self.turned(2)).plus(self.turned(3));
        self.plus(next).doubled().plus(others)
    }

    fn unmixed(self) -> Self {
        self.plus(self.turned(2)).doubled().doubled().plus(self).mixed()
    }

    fn repeated(key: &Block) -> Self {
        Self::of(&[*key; BATCH])
    }
}

fn substituted_word(word: [u8; 4]) -> [u8; 4] {
    let mut blocks = [[0; BLOCK_BYTES]; BATCH];
    blocks[0][..4].copy_from_slice(&word);
    let out = Planes::of(&blocks).substituted().blocks();
    from_fn(|i| out[0][i])
}

fn schedule(key: &[u8; KEY_BYTES]) -> RoundKeys {
    let (given, _) = key.as_chunks::<4>();
    let mut words = [[0u8; 4]; SCHEDULE_WORDS];
    words[..KEY_WORDS].copy_from_slice(given);
    let mut constant = 1u8;
    for i in KEY_WORDS..SCHEDULE_WORDS {
        let mut word = words[i - 1];
        match i % KEY_WORDS {
            0 => {
                word.rotate_left(1);
                word = substituted_word(word);
                word[0] ^= constant;
                constant <<= 1;
            }
            4 => word = substituted_word(word),
            _ => {}
        }
        words[i] = from_fn(|at| word[at] ^ words[i - KEY_WORDS][at]);
    }
    from_fn(|round| from_fn(|i| words[round * 4 + i / 4][i % 4]))
}

struct Portable([Planes; ROUNDS + 1]);

impl Portable {
    fn new(keys: &RoundKeys) -> Self {
        Self(from_fn(|i| Planes::repeated(&keys[i])))
    }

    fn encrypt(&self, blocks: &mut Blocks) {
        let mut state = Planes::of(blocks).plus(self.0[0]);
        for key in &self.0[1..ROUNDS] {
            state = state.substituted().shifted(|row| row).mixed().plus(*key);
        }
        *blocks = state.substituted().shifted(|row| row).plus(self.0[ROUNDS]).blocks();
    }

    fn decrypt(&self, blocks: &mut Blocks) {
        let back = |state: Planes| state.shifted(|row| (4 - row) % 4).restored();
        let mut state = Planes::of(blocks).plus(self.0[ROUNDS]);
        for key in self.0[1..ROUNDS].iter().rev() {
            state = back(state).plus(*key).unmixed();
        }
        *blocks = back(state).plus(self.0[0]).blocks();
    }
}

#[cfg(target_arch = "x86_64")]
mod instructions {
    use core::arch::x86_64::{
        __cpuid, __m128i, _mm_aesdec_si128, _mm_aesdeclast_si128, _mm_aesenc_si128, _mm_aesenclast_si128,
        _mm_loadu_si128, _mm_storeu_si128, _mm_xor_si128,
    };

    use super::{Block, Blocks, ROUNDS, RoundKeys};

    const FEATURES: u32 = 1;
    const AES: u32 = 1 << 25;

    pub fn present() -> bool {
        __cpuid(FEATURES).ecx & AES != 0
    }

    #[inline]
    #[target_feature(enable = "sse2")]
    fn load(block: &Block) -> __m128i {
        unsafe { _mm_loadu_si128(block.as_ptr().cast()) }
    }

    #[inline]
    #[target_feature(enable = "sse2")]
    fn store(block: &mut Block, value: __m128i) {
        unsafe { _mm_storeu_si128(block.as_mut_ptr().cast(), value) }
    }

    #[target_feature(enable = "aes")]
    pub fn encrypt(keys: &RoundKeys, blocks: &mut Blocks) {
        let first = load(&keys[0]);
        let mut state = blocks.each_ref().map(|block| _mm_xor_si128(load(block), first));
        for key in &keys[1..ROUNDS] {
            let key = load(key);
            state = state.map(|s| _mm_aesenc_si128(s, key));
        }
        let last = load(&keys[ROUNDS]);
        for (block, s) in blocks.iter_mut().zip(state) {
            store(block, _mm_aesenclast_si128(s, last));
        }
    }

    #[target_feature(enable = "aes")]
    pub fn decrypt(keys: &RoundKeys, blocks: &mut Blocks) {
        let first = load(&keys[0]);
        let mut state = blocks.each_ref().map(|block| _mm_xor_si128(load(block), first));
        for key in &keys[1..ROUNDS] {
            let key = load(key);
            state = state.map(|s| _mm_aesdec_si128(s, key));
        }
        let last = load(&keys[ROUNDS]);
        for (block, s) in blocks.iter_mut().zip(state) {
            store(block, _mm_aesdeclast_si128(s, last));
        }
    }
}

#[cfg(target_arch = "aarch64")]
mod instructions {
    use core::arch::aarch64::{
        uint8x16_t, vaesdq_u8, vaeseq_u8, vaesimcq_u8, vaesmcq_u8, veorq_u8, vld1q_u8, vst1q_u8,
    };

    use super::{Block, Blocks, ROUNDS, RoundKeys};

    pub const fn present() -> bool {
        cfg!(target_feature = "aes")
    }

    #[inline]
    #[target_feature(enable = "neon")]
    fn load(block: &Block) -> uint8x16_t {
        unsafe { vld1q_u8(block.as_ptr()) }
    }

    #[inline]
    #[target_feature(enable = "neon")]
    fn store(block: &mut Block, value: uint8x16_t) {
        unsafe { vst1q_u8(block.as_mut_ptr(), value) }
    }

    #[target_feature(enable = "aes")]
    pub fn encrypt(keys: &RoundKeys, blocks: &mut Blocks) {
        let mut state = blocks.each_ref().map(|block| load(block));
        for key in &keys[..ROUNDS - 1] {
            let key = load(key);
            state = state.map(|s| vaesmcq_u8(vaeseq_u8(s, key)));
        }
        let (before, last) = (load(&keys[ROUNDS - 1]), load(&keys[ROUNDS]));
        for (block, s) in blocks.iter_mut().zip(state) {
            store(block, veorq_u8(vaeseq_u8(s, before), last));
        }
    }

    #[target_feature(enable = "aes")]
    pub fn decrypt(keys: &RoundKeys, blocks: &mut Blocks) {
        let mut state = blocks.each_ref().map(|block| load(block));
        for key in &keys[..ROUNDS - 1] {
            let key = load(key);
            state = state.map(|s| vaesimcq_u8(vaesdq_u8(s, key)));
        }
        let (before, last) = (load(&keys[ROUNDS - 1]), load(&keys[ROUNDS]));
        for (block, s) in blocks.iter_mut().zip(state) {
            store(block, veorq_u8(vaesdq_u8(s, before), last));
        }
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
mod instructions {
    use super::{Blocks, RoundKeys};

    pub const fn present() -> bool {
        false
    }

    pub unsafe fn encrypt(_: &RoundKeys, _: &mut Blocks) {}

    pub unsafe fn decrypt(_: &RoundKeys, _: &mut Blocks) {}
}

static ASSUMED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub unsafe fn assume_accelerated() {
    ASSUMED.store(true, core::sync::atomic::Ordering::Relaxed);
}

pub fn is_accelerated() -> bool {
    instructions::present() || ASSUMED.load(core::sync::atomic::Ordering::Relaxed)
}

struct Directions {
    forward: RoundKeys,
    backward: RoundKeys,
}

enum Engine {
    Instructions(Box<Directions>),
    Portable(Box<Portable>),
}

pub struct Aes256(Engine);

impl Aes256 {
    pub fn new(key: &[u8; KEY_BYTES]) -> Self {
        let forward = schedule(key);
        match is_accelerated() {
            true => {
                let backward = from_fn(|i| match i {
                    0 | ROUNDS => forward[ROUNDS - i],
                    _ => Planes::repeated(&forward[ROUNDS - i]).unmixed().blocks()[0],
                });
                Self(Engine::Instructions(Box::new(Directions { forward, backward })))
            }
            false => Self::portable(&forward),
        }
    }

    fn portable(keys: &RoundKeys) -> Self {
        Self(Engine::Portable(Box::new(Portable::new(keys))))
    }

    pub fn encrypt(&self, blocks: &mut Blocks) {
        match &self.0 {
            Engine::Instructions(keys) => unsafe { instructions::encrypt(&keys.forward, blocks) },
            Engine::Portable(portable) => portable.encrypt(blocks),
        }
    }

    pub fn decrypt(&self, blocks: &mut Blocks) {
        match &self.0 {
            Engine::Instructions(keys) => unsafe { instructions::decrypt(&keys.backward, blocks) },
            Engine::Portable(portable) => portable.decrypt(blocks),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Block = [
        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
    ];
    const SEALED: Block = [
        0x8e, 0xa2, 0xb7, 0xca, 0x51, 0x67, 0x45, 0xbf, 0xea, 0xfc, 0x49, 0x90, 0x4b, 0x49, 0x60, 0x89,
    ];

    fn ciphers(key: &[u8; KEY_BYTES]) -> [Aes256; 2] {
        [Aes256::new(key), Aes256::portable(&schedule(key))]
    }

    #[test]
    fn matches_fips_197() {
        for cipher in ciphers(&from_fn(|i| i as u8)) {
            let mut blocks = [PLAIN; BATCH];
            cipher.encrypt(&mut blocks);
            assert_eq!(blocks, [SEALED; BATCH]);
            cipher.decrypt(&mut blocks);
            assert_eq!(blocks, [PLAIN; BATCH]);
        }
    }

    #[test]
    fn instructions_and_portable_code_agree() {
        let [fast, portable] = ciphers(&from_fn(|i| (i * 37 + 11) as u8));
        let start: Blocks = from_fn(|b| from_fn(|i| (b * 59 + i * 101) as u8));
        let (mut a, mut b) = (start, start);
        fast.encrypt(&mut a);
        portable.encrypt(&mut b);
        assert_eq!(a, b);
        fast.decrypt(&mut a);
        portable.decrypt(&mut b);
        assert_eq!((a, b), (start, start));
    }
}
