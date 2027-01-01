use microhx_sys::abi::bootinfo::extra;

pub use microhx_sys::abi::bootinfo::extra::cpu::{
    ARM_AES, ARM_ATOMICS, ARM_CRC32, ARM_PMULL, ARM_RANDOM, ARM_SHA1, ARM_SHA2, ARM_SHA3, ARM_SHA512,
};

pub fn features() -> u64 {
    if let Some(start) = crate::start_info() {
        return start.cpu_features();
    }
    crate::boot_info()
        .and_then(|boot| microhx_sys::boot_records(boot).record(extra::CPU_FEATURES))
        .and_then(extra::cpu_features)
        .unwrap_or(0)
}

#[cfg(target_arch = "x86_64")]
mod random {
    use core::arch::asm;
    use core::arch::x86_64::__cpuid;

    const FEATURES: u32 = 1;
    const RDRAND: u32 = 1 << 30;

    pub fn available() -> bool {
        __cpuid(FEATURES).ecx & RDRAND != 0
    }

    pub fn draw() -> Option<u64> {
        let value: u64;
        let valid: u8;
        unsafe {
            asm!("rdrand {}", "setc {}", out(reg) value, out(reg_byte) valid, options(nomem, nostack));
        }
        (valid != 0).then_some(value)
    }
}

#[cfg(target_arch = "aarch64")]
mod random {
    use core::arch::asm;

    pub fn available() -> bool {
        super::features() & super::ARM_RANDOM != 0
    }

    pub fn draw() -> Option<u64> {
        let (value, valid): (u64, u64);
        unsafe {
            asm!("mrs {}, s3_3_c2_c4_0", "cset {}, ne", out(reg) value, out(reg) valid, options(nomem, nostack));
        }
        (valid != 0).then_some(value)
    }
}

#[cfg(target_arch = "riscv64")]
mod random {
    pub const fn available() -> bool {
        false
    }

    pub const fn draw() -> Option<u64> {
        None
    }
}

const DRAW_ATTEMPTS: usize = 16;

pub fn random_words<const N: usize>() -> Option<[u64; N]> {
    if !random::available() {
        return None;
    }
    let mut words = [0; N];
    for word in &mut words {
        *word = (0..DRAW_ATTEMPTS).find_map(|_| random::draw())?;
    }
    Some(words)
}
