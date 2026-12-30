pub const LANES: usize = 4;
pub type Pixels = [u32; LANES];

#[cfg(target_feature = "sse2")]
mod vector {
    use core::arch::x86_64::{
        __m128i, _mm_add_epi8, _mm_add_epi16, _mm_cvtsi32_si128, _mm_cvtsi128_si64, _mm_mullo_epi16, _mm_or_si128,
        _mm_packus_epi16, _mm_set_epi32, _mm_set1_epi16, _mm_set1_epi32, _mm_setzero_si128, _mm_slli_epi32,
        _mm_srli_epi16, _mm_srli_epi32, _mm_unpackhi_epi8, _mm_unpackhi_epi64, _mm_unpacklo_epi8, _mm_unpacklo_epi16,
        _mm_xor_si128,
    };

    use super::Pixels;

    #[derive(Clone, Copy)]
    pub struct Four(__m128i);

    impl Four {
        #[inline(always)]
        pub fn load(pixels: &Pixels) -> Self {
            unsafe {
                let [a, b, c, d] = pixels.map(u32::cast_signed);
                Self(_mm_set_epi32(d, c, b, a))
            }
        }

        #[inline(always)]
        pub fn all(pixel: u32) -> Self {
            unsafe { Self(_mm_set1_epi32(pixel.cast_signed())) }
        }

        #[inline(always)]
        pub fn store(self, pixels: &mut Pixels) {
            unsafe {
                let low = _mm_cvtsi128_si64(self.0) as u64;
                let high = _mm_cvtsi128_si64(_mm_unpackhi_epi64(self.0, self.0)) as u64;
                *pixels = [low as u32, (low >> 32) as u32, high as u32, (high >> 32) as u32];
            }
        }

        #[inline(always)]
        fn spread(self) -> Self {
            unsafe {
                let pair = _mm_or_si128(self.0, _mm_slli_epi32::<8>(self.0));
                Self(_mm_or_si128(pair, _mm_slli_epi32::<16>(pair)))
            }
        }

        #[inline(always)]
        pub fn covers(covers: [u8; super::LANES]) -> Self {
            unsafe {
                let bytes = _mm_cvtsi32_si128(i32::from_le_bytes(covers));
                let pairs = _mm_unpacklo_epi8(bytes, bytes);
                Self(_mm_unpacklo_epi16(pairs, pairs))
            }
        }

        #[inline(always)]
        pub fn openness(self) -> Self {
            unsafe {
                let alpha = Self(_mm_srli_epi32::<24>(self.0)).spread();
                Self(_mm_xor_si128(alpha.0, _mm_set1_epi32(-1)))
            }
        }

        #[inline(always)]
        pub fn scale(self, by: Self) -> Self {
            unsafe {
                let zero = _mm_setzero_si128();
                let part = |a: __m128i, b: __m128i| {
                    let product = _mm_add_epi16(_mm_mullo_epi16(a, b), _mm_set1_epi16(0x80));
                    _mm_srli_epi16::<8>(_mm_add_epi16(product, _mm_srli_epi16::<8>(product)))
                };
                let low = part(_mm_unpacklo_epi8(self.0, zero), _mm_unpacklo_epi8(by.0, zero));
                let high = part(_mm_unpackhi_epi8(self.0, zero), _mm_unpackhi_epi8(by.0, zero));
                Self(_mm_packus_epi16(low, high))
            }
        }

        #[inline(always)]
        pub fn mix(self, other: Self, weight: u16) -> Self {
            unsafe {
                let zero = _mm_setzero_si128();
                let near = _mm_set1_epi16((256 - weight).cast_signed());
                let far = _mm_set1_epi16(weight.cast_signed());
                let part = |a: __m128i, b: __m128i| {
                    let sum = _mm_add_epi16(_mm_mullo_epi16(a, near), _mm_mullo_epi16(b, far));
                    _mm_srli_epi16::<8>(_mm_add_epi16(sum, _mm_set1_epi16(0x80)))
                };
                let low = part(_mm_unpacklo_epi8(self.0, zero), _mm_unpacklo_epi8(other.0, zero));
                let high = part(_mm_unpackhi_epi8(self.0, zero), _mm_unpackhi_epi8(other.0, zero));
                Self(_mm_packus_epi16(low, high))
            }
        }

        #[inline(always)]
        pub fn plus(self, other: Self) -> Self {
            unsafe { Self(_mm_add_epi8(self.0, other.0)) }
        }
    }
}

#[cfg(not(target_feature = "sse2"))]
mod vector {
    use super::{LANES, Pixels};

    const BYTES: usize = 4 * LANES;

    #[derive(Clone, Copy)]
    pub struct Four([u8; BYTES]);

    impl Four {
        #[inline(always)]
        pub fn load(pixels: &Pixels) -> Self {
            let mut bytes = [0; BYTES];
            for (four, pixel) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
                *four = pixel.to_le_bytes();
            }
            Self(bytes)
        }

        #[inline(always)]
        pub fn all(pixel: u32) -> Self {
            Self::load(&[pixel; LANES])
        }

        #[inline(always)]
        pub fn store(self, pixels: &mut Pixels) {
            for (pixel, four) in pixels.iter_mut().zip(self.0.as_chunks::<4>().0) {
                *pixel = u32::from_le_bytes(*four);
            }
        }

        #[inline(always)]
        pub fn covers(covers: [u8; LANES]) -> Self {
            Self::load(&covers.map(|c| u32::from_le_bytes([c; 4])))
        }

        #[inline(always)]
        pub fn openness(self) -> Self {
            Self(core::array::from_fn(|i| 255 - self.0[i | 3]))
        }

        #[inline(always)]
        pub fn scale(self, by: Self) -> Self {
            Self(core::array::from_fn(|i| {
                let product = u16::from(self.0[i]) * u16::from(by.0[i]) + 0x80;
                ((product + (product >> 8)) >> 8) as u8
            }))
        }

        #[inline(always)]
        pub fn mix(self, other: Self, weight: u16) -> Self {
            Self(core::array::from_fn(|i| {
                let sum = u16::from(self.0[i]) * (256 - weight) + u16::from(other.0[i]) * weight;
                ((sum + 0x80) >> 8) as u8
            }))
        }

        #[inline(always)]
        pub fn plus(self, other: Self) -> Self {
            Self(core::array::from_fn(|i| self.0[i].wrapping_add(other.0[i])))
        }
    }
}

pub use vector::Four;
