use core::arch::asm;

#[inline(always)]
pub fn index(i: usize, len: usize) -> usize {
    let mask: usize;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        asm!(
            "cmp {i}, {len}",
            "sbb {m}, {m}",
            i = in(reg) i,
            len = in(reg) len,
            m = lateout(reg) mask,
            options(pure, nomem, nostack)
        )
    };
    #[cfg(target_arch = "aarch64")]
    unsafe {
        asm!(
            "cmp {i}, {len}",
            "csetm {m}, lo",
            "csdb",
            i = in(reg) i,
            len = in(reg) len,
            m = lateout(reg) mask,
            options(nomem, nostack)
        )
    };
    #[cfg(target_arch = "riscv64")]
    unsafe {
        asm!(
            "sltu {m}, {i}, {len}",
            "neg {m}, {m}",
            i = in(reg) i,
            len = in(reg) len,
            m = lateout(reg) mask,
            options(pure, nomem, nostack)
        )
    };
    i & mask
}
