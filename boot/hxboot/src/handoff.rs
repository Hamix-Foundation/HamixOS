use core::arch::asm;

use crate::uefi::Error;

#[cfg(target_arch = "x86_64")]
pub const ARCH: &str = "x86_64";
#[cfg(target_arch = "aarch64")]
pub const ARCH: &str = "aarch64";
#[cfg(target_arch = "riscv64")]
pub const ARCH: &str = "riscv64";

#[cfg(not(target_arch = "riscv64"))]
pub fn boot_cpu() -> Result<usize, Error> {
    Ok(0)
}

#[cfg(target_arch = "riscv64")]
pub fn boot_cpu() -> Result<usize, Error> {
    let proto = crate::uefi::locate::<crate::efi::RiscvBoot>(&crate::efi::RISCV_BOOT)
        .ok_or(Error::Missing("RISCV_EFI_BOOT_PROTOCOL"))?;
    let mut hart = 0usize;
    crate::uefi::check(unsafe { ((*proto).get_boot_hartid)(proto, &mut hart) }, "GetBootHartId")?;
    Ok(hart)
}

#[cfg(target_arch = "x86_64")]
pub fn jump(entry: u64, block: u64, _boot_cpu: usize, _ranges: &[(u64, usize)]) -> ! {
    unsafe {
        asm!(
            "cli",
            "cld",
            "jmp {entry}",
            entry = in(reg) entry,
            in("rdi") block,
            options(noreturn)
        )
    }
}

#[cfg(target_arch = "aarch64")]
pub fn write_back(base: u64, len: usize) {
    let ctr: u64;
    unsafe { asm!("mrs {}, ctr_el0", out(reg) ctr, options(nostack, nomem)) };
    let line = 4u64 << ((ctr >> 16) & 0xf);
    let mut addr = base & !(line - 1);
    let end = base + len as u64;
    while addr < end {
        unsafe { asm!("dc civac, {}", in(reg) addr, options(nostack)) };
        addr += line;
    }
    unsafe { asm!("dsb sy", options(nostack)) };
}

#[cfg(target_arch = "aarch64")]
pub fn jump(entry: u64, block: u64, _boot_cpu: usize, ranges: &[(u64, usize)]) -> ! {
    unsafe { asm!("msr daifset, #0xf", options(nostack, nomem)) };
    ranges.iter().for_each(|&(base, len)| write_back(base, len));
    unsafe {
        asm!(
            "dsb sy",
            "mrs x9, CurrentEL",
            "lsr x9, x9, #2",
            "cmp x9, #2",
            "b.ne 1f",
            "mrs x9, sctlr_el2",
            "bic x9, x9, #1",
            "bic x9, x9, #4",
            "msr sctlr_el2, x9",
            "isb",
            "b 2f",
            "1:",
            "mrs x9, sctlr_el1",
            "bic x9, x9, #1",
            "bic x9, x9, #4",
            "msr sctlr_el1, x9",
            "isb",
            "2:",
            "ic iallu",
            "dsb sy",
            "isb",
            "br x4",
            in("x0") block,
            in("x1") 0u64,
            in("x2") 0u64,
            in("x3") 0u64,
            in("x4") entry,
            options(noreturn)
        )
    }
}

#[cfg(target_arch = "riscv64")]
pub fn jump(entry: u64, block: u64, boot_cpu: usize, _ranges: &[(u64, usize)]) -> ! {
    unsafe {
        asm!(
            "csrci sstatus, 2",
            "csrw sie, zero",
            "fence.i",
            "jr {entry}",
            entry = in(reg) entry,
            in("a0") boot_cpu,
            in("a1") block,
            options(noreturn)
        )
    }
}
