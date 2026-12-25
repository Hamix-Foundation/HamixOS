use core::arch::asm;

use super::{fpu, gic, time, trap};
use crate::boot::fdt::Fdt;
use crate::sync::Global;

const PSCI_CPU_ON: usize = 0xc400_0003;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Conduit {
    None,
    Hvc,
    Smc,
}

static CONDUIT: Global<Conduit> = Global::new(Conduit::None);

unsafe extern "C" {
    static mut aarch64_ap_stack: usize;
    fn aarch64_secondary_entry();
}

pub fn own_mpidr() -> usize {
    let v: usize;
    unsafe { asm!("mrs {}, mpidr_el1", out(reg) v, options(nostack, nomem)) };
    v & 0xff_00ff_ffff
}

pub fn init_psci_acpi(arm_boot_arch: u16) {
    use crate::boot::acpi::Fadt;
    *CONDUIT.get() = match (
        arm_boot_arch & Fadt::ARM_PSCI != 0,
        arm_boot_arch & Fadt::ARM_PSCI_HVC != 0,
    ) {
        (true, true) => Conduit::Hvc,
        (true, false) => Conduit::Smc,
        _ => Conduit::None,
    };
}

pub fn init_psci(fdt: &Fdt) {
    let method = fdt
        .find_compatible(&["arm,psci-1.0", "arm,psci-0.2", "arm,psci"])
        .and_then(|n| n.prop("method"))
        .map(|p| p.str());
    *CONDUIT.get() = match method {
        Some("hvc") => Conduit::Hvc,
        Some("smc") => Conduit::Smc,
        _ => Conduit::None,
    };
}

pub fn psci(f: usize, a: usize, b: usize, c: usize) -> isize {
    let r: isize;
    unsafe {
        match *CONDUIT.get() {
            Conduit::Hvc => {
                asm!("hvc #0", inlateout("x0") f => r, in("x1") a, in("x2") b, in("x3") c, options(nostack))
            }
            Conduit::Smc => {
                asm!("smc #0", inlateout("x0") f => r, in("x1") a, in("x2") b, in("x3") c, options(nostack))
            }
            Conduit::None => r = -1,
        }
    }
    r
}

pub fn smccc_workaround_1() -> Option<usize> {
    let conduit = match *CONDUIT.get() {
        Conduit::Hvc => 1,
        Conduit::Smc => 2,
        Conduit::None => return None,
    };
    if psci(0x8400_0000, 0, 0, 0) < 0x1_0000 || psci(0x8400_000a, 0x8000_0000, 0, 0) < 0 {
        return None;
    }
    if psci(0x8000_0000, 0, 0, 0) < 0x1_0001 {
        return None;
    }
    (psci(0x8000_0001, 0x8000_8000, 0, 0) == 0).then_some(conduit)
}

pub fn cpu_id() -> usize {
    trap::cpu_id()
}

pub fn send_ipi(cpu: usize) {
    gic::send_sgi(cpu, super::irq::IPI);
}

pub fn start(index: usize, hw: usize) -> bool {
    unsafe { aarch64_ap_stack = trap::ap_stack_top(index) };
    let entry = crate::mem::virt_to_phys(aarch64_secondary_entry as *const () as usize);
    psci(PSCI_CPU_ON, hw, entry, index) == 0
}

#[unsafe(no_mangle)]
extern "C" fn aarch64_secondary(index: usize) -> ! {
    super::mmu::activate_kernel(crate::mem::kspace::root());
    trap::early(index);
    trap::init();
    gic::init_cpu();
    gic::unmask(*time::IRQ_NUM.get());
    if super::virt::enabled() {
        gic::unmask(super::virt::HYP_TIMER_PPI);
    }
    gic::unmask(super::irq::IPI);
    time::set(None);
    fpu::init();
    crate::smp::secondary_main()
}
