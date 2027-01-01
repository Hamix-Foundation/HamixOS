pub trait Chunk: Copy {
    const BYTES: usize;
    const MASK_BITS_PER_BYTE: u32;
    const CHEAP_UNALIGNED: bool;
    const FULL_MASK: u64 = u64::MAX >> (u64::BITS - Self::BYTES as u32 * Self::MASK_BITS_PER_BYTE);

    unsafe fn load(from: *const u8) -> Self;
    unsafe fn store(self, to: *mut u8);
    fn splat(byte: u8) -> Self;
    fn equal_bytes(self, other: Self) -> Self;
    fn and(self, other: Self) -> Self;
    fn or(self, other: Self) -> Self;
    fn mask(self) -> u64;

    #[inline(always)]
    fn matches(self, other: Self) -> u64 {
        self.equal_bytes(other).mask()
    }

    fn first(mask: u64) -> usize {
        (mask.trailing_zeros() / Self::MASK_BITS_PER_BYTE) as usize
    }

    fn last(mask: u64) -> usize {
        ((u64::BITS - 1 - mask.leading_zeros()) / Self::MASK_BITS_PER_BYTE) as usize
    }

    fn from_byte(at: usize) -> u64 {
        u64::MAX << (at as u32 * Self::MASK_BITS_PER_BYTE)
    }
}

#[derive(Clone, Copy)]
pub struct Word(u64);

const LOW_BITS: u64 = 0x7f7f_7f7f_7f7f_7f7f;
const EACH_BYTE: u64 = 0x0101_0101_0101_0101;

impl Chunk for Word {
    const BYTES: usize = size_of::<u64>();
    const MASK_BITS_PER_BYTE: u32 = u8::BITS;
    const CHEAP_UNALIGNED: bool = false;

    #[inline(always)]
    unsafe fn load(from: *const u8) -> Self {
        Self(unsafe { from.cast::<u64>().read() })
    }

    #[inline(always)]
    unsafe fn store(self, to: *mut u8) {
        unsafe { to.cast::<u64>().write(self.0) }
    }

    #[inline(always)]
    fn splat(byte: u8) -> Self {
        Self(u64::from(byte) * EACH_BYTE)
    }

    #[inline(always)]
    fn equal_bytes(self, other: Self) -> Self {
        let difference = self.0 ^ other.0;
        let high_bits = !(((difference & LOW_BITS) + LOW_BITS) | difference | LOW_BITS);
        Self((high_bits >> 7) * u64::from(u8::MAX))
    }

    #[inline(always)]
    fn and(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    #[inline(always)]
    fn or(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline(always)]
    fn mask(self) -> u64 {
        self.0
    }
}

#[cfg(target_arch = "x86_64")]
mod sse2 {
    use core::arch::x86_64::{
        __m128i, _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8,
        _mm_storeu_si128,
    };

    use super::Chunk;

    #[derive(Clone, Copy)]
    pub struct Sse2(__m128i);

    impl Chunk for Sse2 {
        const BYTES: usize = size_of::<__m128i>();
        const MASK_BITS_PER_BYTE: u32 = 1;
        const CHEAP_UNALIGNED: bool = true;

        #[inline(always)]
        unsafe fn load(from: *const u8) -> Self {
            Self(unsafe { _mm_loadu_si128(from.cast()) })
        }

        #[inline(always)]
        unsafe fn store(self, to: *mut u8) {
            unsafe { _mm_storeu_si128(to.cast(), self.0) }
        }

        #[inline(always)]
        fn splat(byte: u8) -> Self {
            Self(unsafe { _mm_set1_epi8(byte as i8) })
        }

        #[inline(always)]
        fn equal_bytes(self, other: Self) -> Self {
            Self(unsafe { _mm_cmpeq_epi8(self.0, other.0) })
        }

        #[inline(always)]
        fn and(self, other: Self) -> Self {
            Self(unsafe { _mm_and_si128(self.0, other.0) })
        }

        #[inline(always)]
        fn or(self, other: Self) -> Self {
            Self(unsafe { _mm_or_si128(self.0, other.0) })
        }

        #[inline(always)]
        fn mask(self) -> u64 {
            u64::from(unsafe { _mm_movemask_epi8(self.0) } as u32)
        }
    }
}

#[cfg(target_arch = "x86_64")]
pub use sse2::Sse2;

#[cfg(target_arch = "aarch64")]
mod neon {
    use core::arch::aarch64::{
        uint8x16_t, vandq_u8, vceqq_u8, vdupq_n_u8, vget_lane_u64, vld1q_u8, vorrq_u8, vreinterpret_u64_u8,
        vreinterpretq_u16_u8, vshrn_n_u16, vst1q_u8,
    };

    use super::Chunk;

    const NIBBLE: i32 = 4;

    #[derive(Clone, Copy)]
    pub struct Neon(uint8x16_t);

    impl Chunk for Neon {
        const BYTES: usize = size_of::<uint8x16_t>();
        const MASK_BITS_PER_BYTE: u32 = NIBBLE as u32;
        const CHEAP_UNALIGNED: bool = true;

        #[inline(always)]
        unsafe fn load(from: *const u8) -> Self {
            Self(unsafe { vld1q_u8(from) })
        }

        #[inline(always)]
        unsafe fn store(self, to: *mut u8) {
            unsafe { vst1q_u8(to, self.0) }
        }

        #[inline(always)]
        fn splat(byte: u8) -> Self {
            Self(unsafe { vdupq_n_u8(byte) })
        }

        #[inline(always)]
        fn equal_bytes(self, other: Self) -> Self {
            Self(unsafe { vceqq_u8(self.0, other.0) })
        }

        #[inline(always)]
        fn and(self, other: Self) -> Self {
            Self(unsafe { vandq_u8(self.0, other.0) })
        }

        #[inline(always)]
        fn or(self, other: Self) -> Self {
            Self(unsafe { vorrq_u8(self.0, other.0) })
        }

        #[inline(always)]
        fn mask(self) -> u64 {
            unsafe { vget_lane_u64::<0>(vreinterpret_u64_u8(vshrn_n_u16::<NIBBLE>(vreinterpretq_u16_u8(self.0)))) }
        }
    }
}

#[cfg(target_arch = "aarch64")]
pub use neon::Neon;
