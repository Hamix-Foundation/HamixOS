use core::arch::asm;

#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn syscall(n: usize, cptr: usize, info: usize, mr: [usize; 4], reply: usize) -> (usize, usize, [usize; 4]) {
    let (badge, out_info, m0, m1, m2, m3);
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n => _,
            inlateout("rdi") cptr => badge,
            inlateout("rsi") info => out_info,
            inlateout("rdx") mr[0] => m0,
            inlateout("r10") mr[1] => m1,
            inlateout("r8") mr[2] => m2,
            inlateout("r9") mr[3] => m3,
            inlateout("r12") reply => _,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack)
        );
    }
    (badge, out_info, [m0, m1, m2, m3])
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
pub fn syscall(n: usize, cptr: usize, info: usize, mr: [usize; 4], reply: usize) -> (usize, usize, [usize; 4]) {
    let (badge, out_info, m0, m1, m2, m3);
    unsafe {
        asm!(
            "svc #0",
            inlateout("x0") cptr => badge,
            inlateout("x1") info => out_info,
            inlateout("x2") mr[0] => m0,
            inlateout("x3") mr[1] => m1,
            inlateout("x4") mr[2] => m2,
            inlateout("x5") mr[3] => m3,
            inlateout("x6") reply => _,
            inlateout("x7") n => _,
            options(nostack)
        );
    }
    (badge, out_info, [m0, m1, m2, m3])
}

#[cfg(target_arch = "riscv64")]
#[inline(always)]
pub fn syscall(n: usize, cptr: usize, info: usize, mr: [usize; 4], reply: usize) -> (usize, usize, [usize; 4]) {
    let (badge, out_info, m0, m1, m2, m3);
    unsafe {
        asm!(
            "ecall",
            inlateout("a0") cptr => badge,
            inlateout("a1") info => out_info,
            inlateout("a2") mr[0] => m0,
            inlateout("a3") mr[1] => m1,
            inlateout("a4") mr[2] => m2,
            inlateout("a5") mr[3] => m3,
            inlateout("a6") reply => _,
            inlateout("a7") n => _,
            options(nostack)
        );
    }
    (badge, out_info, [m0, m1, m2, m3])
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn counter() -> u64 {
    let (lo, hi): (u32, u32);
    unsafe { asm!("lfence", "rdtsc", out("eax") lo, out("edx") hi, options(nostack, nomem, preserves_flags)) };
    (hi as u64) << 32 | lo as u64
}

#[cfg(target_arch = "aarch64")]
#[inline(always)]
pub fn counter() -> u64 {
    let v: u64;
    unsafe { asm!("isb", "mrs {}, cntvct_el0", out(reg) v, options(nostack, nomem, preserves_flags)) };
    v
}

#[cfg(target_arch = "riscv64")]
#[inline(always)]
pub fn counter() -> u64 {
    let v: u64;
    unsafe { asm!("rdtime {}", out(reg) v, options(nostack, nomem, preserves_flags)) };
    v
}
