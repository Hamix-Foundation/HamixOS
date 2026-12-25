#[cfg(target_arch = "aarch64")]
pub fn sync_instructions(va: usize, bytes: usize) {
    if bytes == 0 {
        return;
    }
    let ctr: u64;
    unsafe { core::arch::asm!("mrs {}, ctr_el0", out(reg) ctr, options(nomem, nostack)) };
    let data_line = 4usize << ((ctr >> 16) & 0xf);
    let code_line = 4usize << (ctr & 0xf);
    let end = va.saturating_add(bytes);
    let mut at = va & !(data_line - 1);
    while at < end {
        unsafe { core::arch::asm!("dc cvau, {}", in(reg) at, options(nostack)) };
        at += data_line;
    }
    unsafe { core::arch::asm!("dsb ish", options(nostack)) };
    let mut at = va & !(code_line - 1);
    while at < end {
        unsafe { core::arch::asm!("ic ivau, {}", in(reg) at, options(nostack)) };
        at += code_line;
    }
    unsafe { core::arch::asm!("dsb ish", "isb", options(nostack)) };
}

#[cfg(target_arch = "riscv64")]
pub fn sync_instructions(_va: usize, _bytes: usize) {
    unsafe { core::arch::asm!("fence.i", options(nostack)) };
}

#[cfg(target_arch = "x86_64")]
pub fn sync_instructions(_va: usize, _bytes: usize) {
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
}
