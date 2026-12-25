const CASTAGNOLI: u32 = 0x82f6_3b78;
const IEEE: u32 = 0xedb8_8320;
const LANES: usize = 8;

type Tables = [[u32; 256]; LANES];

const fn tables(polynomial: u32) -> Tables {
    let mut out = [[0u32; 256]; LANES];
    let mut i = 0;
    while i < 256 {
        let mut value = i as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 != 0 {
                value >> 1 ^ polynomial
            } else {
                value >> 1
            };
            bit += 1;
        }
        out[0][i] = value;
        i += 1;
    }
    let mut lane = 1;
    while lane < LANES {
        let mut i = 0;
        while i < 256 {
            let previous = out[lane - 1][i];
            out[lane][i] = previous >> 8 ^ out[0][(previous & 0xff) as usize];
            i += 1;
        }
        lane += 1;
    }
    out
}

static CASTAGNOLI_TABLES: Tables = tables(CASTAGNOLI);
static IEEE_TABLES: Tables = tables(IEEE);

fn run(tables: &Tables, data: &[u8]) -> u32 {
    let mut crc = !0u32;
    let (words, tail) = data.as_chunks::<LANES>();
    for word in words {
        let mixed = u64::from_le_bytes(*word) ^ u64::from(crc);
        crc = mixed
            .to_le_bytes()
            .iter()
            .zip(tables.iter().rev())
            .fold(0, |sum, (&byte, table)| sum ^ table[usize::from(byte)]);
    }
    for &byte in tail {
        crc = crc >> 8 ^ tables[0][usize::from(crc as u8 ^ byte)];
    }
    !crc
}

#[cfg(target_arch = "x86_64")]
mod instructions {
    use core::arch::x86_64::{__cpuid, _mm_crc32_u8, _mm_crc32_u64};

    const FEATURES: u32 = 1;
    const SSE42: u32 = 1 << 20;

    pub fn present() -> bool {
        __cpuid(FEATURES).ecx & SSE42 != 0
    }

    #[inline]
    #[target_feature(enable = "sse4.2")]
    pub fn word(crc: u32, word: [u8; 8]) -> u32 {
        _mm_crc32_u64(u64::from(crc), u64::from_le_bytes(word)) as u32
    }

    #[inline]
    #[target_feature(enable = "sse4.2")]
    pub fn byte(crc: u32, byte: u8) -> u32 {
        _mm_crc32_u8(crc, byte)
    }
}

#[cfg(target_arch = "aarch64")]
mod instructions {
    use core::arch::aarch64::{__crc32cb, __crc32cd};

    pub const fn present() -> bool {
        cfg!(target_feature = "crc")
    }

    #[inline]
    #[target_feature(enable = "crc")]
    pub fn word(crc: u32, word: [u8; 8]) -> u32 {
        __crc32cd(crc, u64::from_le_bytes(word))
    }

    #[inline]
    #[target_feature(enable = "crc")]
    pub fn byte(crc: u32, byte: u8) -> u32 {
        __crc32cb(crc, byte)
    }
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod hardware {
    use core::sync::atomic::{AtomicU8, Ordering};

    use super::instructions::{byte, present, word};

    const UNKNOWN: u8 = 0;
    const ABSENT: u8 = 1;
    const PRESENT: u8 = 2;
    const WORD: usize = size_of::<u64>();
    const LANE_WORDS: usize = 168;
    const LANE: usize = LANE_WORDS * WORD;

    static SUPPORT: AtomicU8 = AtomicU8::new(UNKNOWN);

    pub fn supported() -> bool {
        let known = match SUPPORT.load(Ordering::Relaxed) {
            UNKNOWN if present() => PRESENT,
            UNKNOWN => ABSENT,
            known => known,
        };
        SUPPORT.store(known, Ordering::Relaxed);
        known == PRESENT
    }

    pub unsafe fn assume_supported() {
        SUPPORT.store(PRESENT, Ordering::Relaxed);
    }

    const fn after_zero_lane(mut crc: u32) -> u32 {
        let mut bits = 0;
        while bits < LANE * u8::BITS as usize {
            crc = if crc & 1 != 0 {
                crc >> 1 ^ super::CASTAGNOLI
            } else {
                crc >> 1
            };
            bits += 1;
        }
        crc
    }

    type Shift = [[u32; 256]; 4];

    const fn shift_table() -> Shift {
        let mut single = [0; 32];
        let mut bit = 0;
        while bit < 32 {
            single[bit] = after_zero_lane(1 << bit);
            bit += 1;
        }
        let mut table = [[0; 256]; 4];
        let mut byte = 0;
        while byte < 4 {
            let mut value = 0;
            while value < 256 {
                let mut bit = 0;
                while bit < 8 {
                    if value >> bit & 1 != 0 {
                        table[byte][value] ^= single[byte * 8 + bit];
                    }
                    bit += 1;
                }
                value += 1;
            }
            byte += 1;
        }
        table
    }

    static SHIFT: Shift = shift_table();

    fn shift(crc: u32) -> u32 {
        crc.to_le_bytes()
            .iter()
            .zip(&SHIFT)
            .fold(0, |sum, (&byte, table)| sum ^ table[usize::from(byte)])
    }

    #[cfg_attr(target_arch = "x86_64", target_feature(enable = "sse4.2"))]
    #[cfg_attr(target_arch = "aarch64", target_feature(enable = "crc"))]
    fn checksum(mut data: &[u8]) -> u32 {
        let mut crc = !0;
        while let Some((group, rest)) = data.split_at_checked(3 * LANE) {
            let (first, others) = group.split_at(LANE);
            let (second, third) = others.split_at(LANE);
            let (mut middle, mut last) = (0, 0);
            let lanes = first.as_chunks::<WORD>().0.iter();
            let lanes = lanes.zip(second.as_chunks::<WORD>().0).zip(third.as_chunks::<WORD>().0);
            for ((a, b), c) in lanes {
                crc = word(crc, *a);
                middle = word(middle, *b);
                last = word(last, *c);
            }
            crc = shift(shift(crc) ^ middle) ^ last;
            data = rest;
        }
        let (words, tail) = data.as_chunks::<WORD>();
        for bytes in words {
            crc = word(crc, *bytes);
        }
        for &value in tail {
            crc = byte(crc, value);
        }
        !crc
    }

    pub fn crc32c(data: &[u8]) -> Option<u32> {
        supported().then(|| unsafe { checksum(data) })
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
mod hardware {
    pub const fn supported() -> bool {
        false
    }

    pub const unsafe fn assume_supported() {}

    pub fn crc32c(_: &[u8]) -> Option<u32> {
        None
    }
}

pub fn is_accelerated() -> bool {
    hardware::supported()
}

pub unsafe fn assume_accelerated() {
    unsafe { hardware::assume_supported() };
}

pub fn crc32c(data: &[u8]) -> u32 {
    hardware::crc32c(data).unwrap_or_else(|| run(&CASTAGNOLI_TABLES, data))
}

pub fn crc32(data: &[u8]) -> u32 {
    run(&IEEE_TABLES, data)
}

#[cfg(test)]
mod tests {
    use super::{CASTAGNOLI_TABLES, crc32, crc32c, run};

    #[test]
    fn known_vectors_match() {
        assert_eq!(crc32c(b"123456789"), 0xe306_9283);
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32c(&[0; 32]), 0x8a91_36aa);
    }

    #[test]
    fn hardware_and_tables_agree_for_every_length_and_offset() {
        let data: alloc::vec::Vec<u8> = (0..9000u32)
            .map(|i| (i.wrapping_mul(0x9e37_79b1) >> 24) as u8)
            .collect();
        for length in (0..200).chain([1343, 1344, 4031, 4032, 4033, 4096, 8191]) {
            for start in [0, 1, 7] {
                let part = &data[start..start + length];
                assert_eq!(crc32c(part), run(&CASTAGNOLI_TABLES, part), "{length} bytes at {start}");
            }
        }
    }
}
