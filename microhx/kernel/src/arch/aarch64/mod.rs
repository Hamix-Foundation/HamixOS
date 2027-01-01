mod context;
pub mod fpu;
mod gic;
mod its;
pub mod mmu;
pub mod smp;
mod spec;
mod time;
mod trap;
pub mod virt;

pub use context::UserContext;
pub use trap::{idle, return_to_user};

pub fn adopt_instructions() {}

pub fn publish_code(start: usize, bytes: usize) {
    let line = mmu::SMALLEST_CACHE_LINE;
    let lines = || (start & !(line - 1)..start + bytes).step_by(line);
    lines().for_each(|line| unsafe { asm!("dc cvau, {}", in(reg) line, options(nostack)) });
    unsafe { asm!("dsb ish", options(nostack)) };
    lines().for_each(|line| unsafe { asm!("ic ivau, {}", in(reg) line, options(nostack)) });
    unsafe { asm!("dsb ish", "isb", options(nostack)) };
}

use core::arch::{asm, global_asm};

use crate::boot::fdt::Fdt;
use crate::boot::{BootParams, Region};

global_asm!(include_str!("boot.S"));
global_asm!(include_str!("hyp.S"));

pub const NAME: &str = "aarch64";

unsafe extern "C" {
    static kernel_phys_base: usize;
    static boot_l0_hi: u8;
    static boot_lm1_hi: u8;
}

pub fn msi_doorbell() -> Option<usize> {
    its::doorbell()
}

pub mod layout {
    pub const PHYSMAP_BASE: usize = 0xffff_0000_0000_0000;
    pub const KERNEL_VBASE: usize = 0xffff_ffff_8000_0000;
    pub const DEVICE_BASE: usize = 0xffff_ffff_c000_0000;
    pub const DEVICE_END: usize = 0xffff_ffff_ffe0_0000;
    pub fn user_top() -> usize {
        if super::mmu::levels() == 5 { 1 << 52 } else { 1 << 48 }
    }

    pub fn kernel_window_phys() -> usize {
        unsafe { core::ptr::read_volatile(&raw const super::kernel_phys_base) }
    }
}

struct Platform {
    gic: gic::Desc,
    timer_irq: usize,
}

static PLATFORM: crate::sync::Global<Option<Platform>> = crate::sync::Global::new(None);

fn from_fdt(fdt: &Fdt) -> Platform {
    smp::init_psci(fdt);
    if let Some(uart) = crate::drivers::uart::from_fdt(fdt) {
        crate::console::install(uart);
    }
    Platform {
        gic: gic::from_fdt(fdt).expect("no supported interrupt controller in the device tree"),
        timer_irq: time::irq_from_fdt(fdt),
    }
}

fn from_acpi(params: &mut BootParams) -> Platform {
    use crate::boot::acpi::{Acpi, Entries, Fadt, u32_at, u64_at};
    let acpi = params
        .acpi_rsdp
        .and_then(Acpi::new)
        .expect("neither a device tree nor valid acpi tables");
    if let Some(uart) = acpi.find(b"SPCR").and_then(crate::drivers::uart::from_spcr) {
        crate::console::install(uart);
    }
    let fadt = acpi.find(b"FACP").map(Fadt::parse).unwrap_or_default();
    smp::init_psci_acpi(fadt.arm_boot_arch);
    let madt = acpi.find(b"APIC").expect("acpi without a MADT");
    for (kind, e) in Entries::new(madt, 44) {
        if kind == 0x0b
            && e.len() >= 76
            && u32_at(e, 12).unwrap_or(0) & 1 != 0
            && let Some(mpidr) = u64_at(e, 68)
        {
            params.add_cpu(mpidr as usize);
        }
    }
    let timer_irq = acpi.find(b"GTDT").and_then(time::irq_from_gtdt).unwrap_or(27);
    crate::kprintln!(
        "acpi: {} cpus, psci {:#x}, timer gsiv {}",
        params.cpus().len(),
        fadt.arm_boot_arch,
        timer_irq
    );
    Platform {
        gic: gic::from_madt(madt).expect("no supported interrupt controller in the MADT"),
        timer_irq,
    }
}

#[unsafe(no_mangle)]
extern "C" fn aarch64_boot(arg: usize) -> ! {
    if crate::kaslr::randomize(arg).is_some() {
        unsafe { kaslr::aarch64_restart(arg) }
    }
    trap::early(0);
    let mut params = crate::boot::early_params(arg, "linux-image");
    params.boot_cpu = smp::own_mpidr();
    let window = layout::kernel_window_phys() & !((1 << 30) - 1);
    mmu::detect();
    let boot_root = if mmu::levels() == 5 {
        &raw const boot_lm1_hi
    } else {
        &raw const boot_l0_hi
    };
    crate::mem::kspace::init_boot(crate::mem::virt_to_phys(boot_root as usize));
    crate::early_init(&params, Region::new(window, window + (1 << 30)));
    let fdt = params
        .fdt
        .map(|dtb| unsafe { Fdt::from_ptr(crate::mem::phys_to_virt(dtb) as *const u8) }.expect("bad device tree"));
    let platform = match fdt {
        Some(fdt) => from_fdt(&fdt),
        None => from_acpi(&mut params),
    };
    *PLATFORM.get() = Some(platform);
    crate::kmain(params)
}

pub fn init(params: &BootParams) {
    spec::select(params.cmdline);
    trap::init();
    let platform = PLATFORM.get().as_ref().expect("platform");
    let gic = gic::init(platform.gic);
    let irq = platform.timer_irq;
    *time::IRQ_NUM.get() = irq;
    gic::unmask(irq);
    gic::unmask(irq::IPI);
    crate::object::irq::reserve(irq);
    (0..16).for_each(crate::object::irq::reserve);
    time::set(None);
    let el: usize;
    unsafe { asm!("mrs {}, CurrentEL", out(reg) el, options(nostack, nomem)) };
    crate::kprintln!(
        "cpu: EL{}, {}-bit virtual addresses{}, {} with {} lines, tickless generic timer irq {} ({} MHz counter)",
        el >> 2,
        if mmu::levels() == 5 { 52 } else { 48 },
        if mmu::levels() == 5 { " (lpa2)" } else { "" },
        gic,
        gic::count(),
        irq,
        time::frequency() / 1_000_000
    );
    spec::report(trap::bhb_loops());
    idle::probe(params);
}

pub fn phys_limit() -> usize {
    let mmfr0: usize;
    unsafe { asm!("mrs {}, id_aa64mmfr0_el1", out(reg) mmfr0, options(nostack, nomem)) };
    let bits = match mmfr0 & 0xf {
        0 => 32,
        1 => 36,
        2 => 40,
        3 => 42,
        4 => 44,
        6 if mmu::levels() == 5 => 52,
        _ => 48,
    };
    1 << bits
}

pub const KERNEL_ONLY: &[(usize, usize)] = &[];

pub mod ioport {
    pub const SUPPORTED: bool = false;

    pub fn reserve_kernel() {}

    pub fn read(_port: u16, _size: usize) -> u32 {
        0
    }

    pub fn write(_port: u16, _size: usize, _v: u32) {}
}

pub mod features {
    use core::arch::asm;

    use microhx_abi::bootinfo::extra::cpu::{
        ARM_AES, ARM_ATOMICS, ARM_CRC32, ARM_PMULL, ARM_RANDOM, ARM_SHA1, ARM_SHA2, ARM_SHA3, ARM_SHA512,
    };

    const AES: u32 = 4;
    const SHA1: u32 = 8;
    const SHA2: u32 = 12;
    const CRC32: u32 = 16;
    const ATOMICS: u32 = 20;
    const SHA3: u32 = 32;
    const RANDOM: u32 = 60;
    const USER_FEATURES: [(u32, u64, u64); 9] = [
        (AES, 1, ARM_AES),
        (AES, 2, ARM_PMULL),
        (SHA1, 1, ARM_SHA1),
        (SHA2, 1, ARM_SHA2),
        (SHA2, 2, ARM_SHA512),
        (CRC32, 1, ARM_CRC32),
        (ATOMICS, 2, ARM_ATOMICS),
        (SHA3, 1, ARM_SHA3),
        (RANDOM, 1, ARM_RANDOM),
    ];

    fn level(field: u32) -> u64 {
        let isar0: u64;
        unsafe { asm!("mrs {}, id_aa64isar0_el1", out(reg) isar0, options(nostack, nomem)) };
        isar0 >> field & 0xf
    }

    pub fn has_random() -> bool {
        level(RANDOM) != 0
    }

    pub fn for_user() -> u64 {
        USER_FEATURES
            .into_iter()
            .filter(|&(field, needed, _)| level(field) >= needed)
            .fold(0, |all, (_, _, bit)| all | bit)
    }
}

pub mod kaslr {
    use core::arch::asm;

    pub const RELATIVE: u32 = 1027;

    unsafe extern "C" {
        static boot_l2_kern: u8;
        pub fn aarch64_restart(arg: usize) -> !;
    }

    pub fn counter() -> u64 {
        let v: u64;
        unsafe { asm!("isb", "mrs {}, cntpct_el0", out(reg) v, options(nostack, nomem)) };
        v
    }

    pub fn random() -> Option<u64> {
        if !super::features::has_random() {
            return None;
        }
        (0..16).find_map(|_| {
            let (v, ok): (u64, u64);
            unsafe {
                asm!("mrs {v}, s3_3_c2_c4_0", "cset {ok}, ne", v = out(reg) v, ok = out(reg) ok, options(nostack, nomem))
            };
            (ok != 0).then_some(v)
        })
    }

    pub fn map_window(slot: usize, first: usize) {
        let table = &raw const boot_l2_kern as *mut u64;
        unsafe {
            let base = table.add(first).read_volatile();
            (slot..512).for_each(|j| table.add(j).write_volatile(0));
            asm!("dsb ishst", "tlbi vmalle1", "dsb ish", "isb", options(nostack));
            (slot..512).for_each(|j| table.add(j).write_volatile(base + ((j - slot) << 21) as u64));
            asm!("dsb ishst", "isb", options(nostack));
        }
    }
}

pub mod platform {
    use microhx_abi::Error;

    use super::smp::psci;

    const SYSTEM_OFF: usize = 0x8400_0008;
    const SYSTEM_RESET: usize = 0x8400_0009;

    pub fn reset() -> Error {
        psci(SYSTEM_RESET, 0, 0, 0);
        Error::IllegalOperation
    }

    pub fn power_off() -> Error {
        psci(SYSTEM_OFF, 0, 0, 0);
        Error::IllegalOperation
    }
}

pub mod timer {
    pub fn irq() -> usize {
        *super::time::IRQ_NUM.get()
    }

    pub use super::time::{frequency, now, set};
}

pub mod irq {
    use super::gic;

    use microhx_abi::Error;

    use super::its;

    pub const IPI: usize = 0;
    pub const MSI_BASE: usize = 1024;

    pub fn route(_irq: usize) -> Result<(), Error> {
        Ok(())
    }

    pub fn unroute(irq: usize) {
        if irq >= MSI_BASE {
            its::unmap(irq - MSI_BASE);
        }
    }

    pub fn msi(irq: usize, device: usize) -> Result<(usize, usize), Error> {
        if !its::present() {
            return Err(Error::IllegalOperation);
        }
        if !(MSI_BASE..MSI_BASE + its::LPIS).contains(&irq) {
            return Err(Error::RangeError);
        }
        its::map(irq - MSI_BASE, device)
    }

    pub fn count() -> usize {
        gic::count()
    }

    pub fn pending() -> bool {
        let isr: usize;
        unsafe { core::arch::asm!("mrs {}, isr_el1", out(reg) isr, options(nostack, nomem)) };
        isr & (1 << 7) != 0
    }

    pub fn mask(irq: usize) {
        if irq < MSI_BASE {
            gic::mask(irq);
        }
    }

    pub fn unmask(irq: usize) {
        if irq < MSI_BASE {
            gic::unmask(irq);
        }
    }

    pub fn eoi(irq: usize) {
        if irq >= MSI_BASE {
            gic::eoi(its::intid(irq - MSI_BASE));
        } else {
            gic::eoi(irq);
        }
    }

    pub fn dispatch() -> ! {
        crate::entry::lock();
        let intid = gic::ack();
        let irq = match its::lpi_of(intid) {
            Some(lpi) => MSI_BASE + lpi,
            None if intid >= 1020 => crate::sched::exit_kernel(),
            None if intid == super::virt::HYP_TIMER_PPI => {
                gic::eoi(intid);
                crate::sched::exit_kernel()
            }
            None => intid,
        };
        crate::entry::interrupt(irq)
    }
}

pub fn halt() -> ! {
    loop {
        unsafe { asm!("msr daifset, #0xf", "wfi", options(nostack, nomem)) }
    }
}

pub fn shutdown() -> ! {
    unsafe {
        asm!("hvc #0", in("x0") 0x8400_0008usize, options(nostack));
    }
    halt()
}

pub mod gdb {
    use core::arch::asm;

    pub use super::trap::KernelFrame as Frame;

    pub const PC_AFTER_BREAK: usize = 0;
    const SPSR_D: usize = 1 << 9;
    const SPSR_SS: usize = 1 << 21;
    const MDSCR_SS: usize = 1 << 0;
    const MDSCR_KDE: usize = 1 << 13;

    pub fn breakpoint() {
        unsafe { asm!("brk #0", options(nostack)) };
    }

    pub fn break_insn(kind: usize) -> Option<&'static [u8]> {
        (kind == 4).then_some(&[0x00, 0x00, 0x20, 0xd4])
    }

    pub fn insn_len(_f: &Frame) -> usize {
        4
    }

    pub fn reg(f: &Frame, n: usize) -> Option<(u64, usize)> {
        Some(match n {
            0..=30 => (f.x[n] as u64, 8),
            31 => (f.sp as u64, 8),
            32 => (f.pc as u64, 8),
            33 => (f.spsr as u64, 4),
            _ => return None,
        })
    }

    pub fn set_reg(f: &mut Frame, n: usize, v: u64) -> bool {
        match n {
            0..=30 => f.x[n] = v as usize,
            32 => f.pc = v as usize,
            33 => f.spsr = (f.spsr & !0xf000_0000) | (v as usize & 0xf000_0000),
            _ => return false,
        }
        true
    }

    pub fn pc(f: &Frame) -> usize {
        f.pc
    }

    pub fn set_pc(f: &mut Frame, pc: usize) {
        f.pc = pc;
    }

    pub fn set_step(f: &mut Frame, on: bool) -> bool {
        let mut mdscr: usize;
        unsafe { asm!("mrs {}, mdscr_el1", out(reg) mdscr, options(nostack, nomem)) };
        if on {
            unsafe { asm!("msr oslar_el1, xzr", options(nostack)) };
            mdscr |= MDSCR_SS | MDSCR_KDE;
            f.spsr = (f.spsr & !SPSR_D) | SPSR_SS;
        } else {
            mdscr &= !(MDSCR_SS | MDSCR_KDE);
            f.spsr = (f.spsr | SPSR_D) & !SPSR_SS;
        }
        unsafe { asm!("msr mdscr_el1, {}", "isb", in(reg) mdscr, options(nostack)) };
        true
    }
}

pub mod idle {
    use core::arch::asm;

    use super::smp::psci;
    use crate::boot::BootParams;
    use crate::boot::fdt::Fdt;
    use crate::idle::{Kind, State, add};

    const PSCI_VERSION: usize = 0x8400_0000;
    const PSCI_FEATURES: usize = 0x8400_000a;
    const CPU_SUSPEND: usize = 0xc400_0001;

    pub fn probe(params: &BootParams) {
        let version = psci(PSCI_VERSION, 0, 0, 0);
        if version >= 2 {
            let features = if version >= 0x1_0000 {
                psci(PSCI_FEATURES, CPU_SUSPEND, 0, 0)
            } else {
                0
            };
            if features >= 0 {
                let powerdown = if features & 2 != 0 { 1 << 30 } else { 1 << 16 };
                let fdt = params
                    .fdt
                    .and_then(|p| unsafe { Fdt::from_ptr(crate::mem::phys_to_virt(p) as *const u8) });
                let found = fdt.map_or(0, |f| {
                    crate::idle::from_fdt(&f, "arm,idle-state", "arm,psci-suspend-param", |p| {
                        (p & powerdown == 0).then_some(Kind::Deep(p as usize))
                    })
                });
                if found == 0 {
                    add(State {
                        name: "psci-standby",
                        kind: Kind::Deep(0),
                        exit_us: 30,
                        residency_us: 500,
                        stops_timer: false,
                    });
                }
            }
        }
        crate::idle::init("wfi");
    }

    pub fn enable_interrupts() {
        unsafe { asm!("msr daifclr, #2", options(nomem, nostack)) };
    }

    pub fn disable_interrupts() {
        unsafe { asm!("msr daifset, #2", options(nomem, nostack)) };
    }

    pub fn wait() -> ! {
        loop {
            unsafe { asm!("msr daifclr, #2", "wfi", "msr daifset, #2", options(nomem, nostack)) };
        }
    }

    pub fn deep(index: usize, param: usize) -> ! {
        loop {
            disable_interrupts();
            let r = psci(CPU_SUSPEND, param, 0, 0);
            enable_interrupts();
            if r < 0 {
                disable_interrupts();
                crate::idle::disable(index);
                wait()
            }
        }
    }
}

pub const fn energy() -> Option<super::Energy> {
    None
}
