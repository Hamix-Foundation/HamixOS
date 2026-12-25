use core::arch::asm;

use crate::sync::Global;

pub static IRQ_NUM: Global<usize> = Global::new(27);

pub fn frequency() -> u64 {
    let f: u64;
    unsafe { asm!("mrs {}, cntfrq_el0", out(reg) f, options(nostack, nomem)) };
    f
}

pub fn now() -> u64 {
    let v: u64;
    unsafe { asm!("isb", "mrs {}, cntvct_el0", out(reg) v, options(nostack, nomem)) };
    v
}

pub fn set(deadline: Option<u64>) {
    unsafe {
        match deadline {
            Some(d) => asm!(
                "msr cntv_cval_el0, {}",
                "msr cntv_ctl_el0, {}",
                "isb",
                in(reg) d,
                in(reg) 1usize,
                options(nostack)
            ),
            None => asm!("msr cntv_ctl_el0, xzr", "isb", options(nostack)),
        }
    }
}

pub fn irq_from_gtdt(gtdt: &[u8]) -> Option<usize> {
    crate::boot::acpi::u32_at(gtdt, 64)
        .map(|n| n as usize)
        .filter(|n| (16..32).contains(n))
}

pub fn irq_from_fdt(fdt: &crate::boot::fdt::Fdt) -> usize {
    fdt.find_compatible(&["arm,armv8-timer", "arm,armv7-timer"])
        .and_then(|n| n.prop("interrupts"))
        .and_then(|p| p.u32(2 * 3 + 1))
        .map_or(27, |n| n as usize + 16)
}
