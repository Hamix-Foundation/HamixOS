mod acpi;
pub mod bootproto;
mod context;
mod cpu;
mod energy;
pub mod fpu;
pub mod io;
mod ioapic;
mod lapic;
pub mod mmu;
pub mod smp;
mod spec;
mod trap;
pub mod virt;

pub use context::UserContext;
pub use energy::energy;

pub fn msi_doorbell() -> Option<usize> {
    None
}
pub use trap::{idle, return_to_user};

pub fn adopt_instructions() {}

pub fn publish_code(_start: usize, _bytes: usize) {}

use core::arch::{asm, global_asm};

use crate::drivers::ns16550::{Bus, Ns16550};
use crate::drivers::uart::Uart;

global_asm!(include_str!("boot.S"), options(att_syntax));

pub const NAME: &str = "x86_64";

pub mod layout {
    pub const PHYSMAP_BASE: usize = 0xffff_8000_0000_0000;
    pub const KERNEL_VBASE: usize = 0xffff_ffff_8000_0000;
    pub const fn kernel_window_phys() -> usize {
        0
    }
    pub const DEVICE_BASE: usize = 0xffff_ffff_c000_0000;
    pub const DEVICE_END: usize = 0xffff_ffff_ffe0_0000;
    pub fn user_top() -> usize {
        if super::mmu::levels() == 5 { 1 << 56 } else { 1 << 47 }
    }
    pub const EARLY_PHYSMAP_LIMIT: usize = 4 << 30;
}

#[unsafe(no_mangle)]
extern "C" fn x86_64_boot(magic: u32, info: usize) -> ! {
    let cmdline = if magic == microhx_boot::ENTRY_MAGIC {
        ""
    } else {
        bootproto::parse(magic, info).map_or("", |p| p.cmdline)
    };
    if crate::kaslr::randomize_with(cmdline, info).is_some() {
        unsafe { kaslr::x86_64_restart(magic, info) }
    }
    cpu::early(0);
    crate::console::install(Uart::Ns16550(Ns16550::new(Bus::Port(0x3f8)), true));
    mmu::detect();
    let Some(mut params) = bootproto::parse(magic, info) else {
        panic!("unknown boot protocol (magic {magic:#x})");
    };
    params.reserved.add_or_merge(crate::boot::Region::new(0, 0x100000));
    params.boot_cpu = lapic::boot_id() as usize;
    crate::mem::kspace::init_boot(mmu::current_root());
    crate::early_init(&params, crate::boot::Region::new(0, layout::EARLY_PHYSMAP_LIMIT));
    acpi::parse(&mut params);
    crate::kmain(params)
}

pub fn init(params: &crate::boot::BootParams) {
    spec::select(params.cmdline);
    cpu::init();
    trap::init();
    let x2 = lapic::init();
    lapic::start_timer();
    let (ioapics, pins) = ioapic::init(lapic::id());
    crate::kprintln!(
        "irq: {ioapics} ioapic(s) with {pins} pins, msi vectors {}..{}",
        irq::MSI_BASE,
        irq::count()
    );
    let (smep, smap) = cpu::features();
    let invariant = cpu::cpuid(0x8000_0000, 0).eax >= 0x8000_0007 && cpu::cpuid(0x8000_0007, 0).edx & (1 << 8) != 0;
    crate::kprintln!(
        "cpu: {} apic {}, {}-level paging{}, tickless {} timer, tsc ~{} MHz{}{}, smep {}, smap {}",
        if x2 { "x2apic" } else { "xapic" },
        lapic::id(),
        mmu::levels(),
        if mmu::kpti() { ", kpti" } else { "" },
        lapic::timer_kind(),
        lapic::tsc_frequency() / 1_000_000,
        if invariant { " invariant" } else { "" },
        if cpu::chooses_frequency() {
            ", frequency set by hardware"
        } else {
            ""
        },
        smep,
        smap
    );
    spec::report();
    idle::probe();
}

pub fn phys_limit() -> usize {
    let bits = if cpu::cpuid(0x8000_0000, 0).eax >= 0x8000_0008 {
        cpu::cpuid(0x8000_0008, 0).eax & 0xff
    } else {
        36
    };
    1 << bits.min(46)
}

pub const KERNEL_ONLY: &[(usize, usize)] = &[(0xfec0_0000, 0xfec0_1000), (0xfee0_0000, 0xfef0_0000)];

pub mod ioport {
    use super::io;

    pub const SUPPORTED: bool = true;

    pub fn reserve_kernel() {
        use crate::object::ioport::reserve;
        reserve(0x20, 0x21);
        reserve(0xa0, 0xa1);
        reserve(0x40, 0x43);
        reserve(0x61, 0x61);
        reserve(0xf4, 0xf7);
        reserve(0x3f8, 0x3ff);
    }

    pub fn read(port: u16, size: usize) -> u32 {
        match size {
            1 => io::inb(port) as u32,
            2 => io::inw(port) as u32,
            _ => io::inl(port),
        }
    }

    pub fn write(port: u16, size: usize, v: u32) {
        match size {
            1 => io::outb(port, v as u8),
            2 => io::outw(port, v as u16),
            _ => io::outl(port, v),
        }
    }
}

pub mod features {
    pub const fn for_user() -> u64 {
        0
    }
}

pub mod kaslr {
    use core::arch::asm;
    use core::arch::x86_64::{__cpuid, __cpuid_count, _rdrand64_step, _rdseed64_step};

    pub const RELATIVE: u32 = 8;

    unsafe extern "C" {
        static boot_pd_kern: u8;
        pub fn x86_64_restart(magic: u32, info: usize) -> !;
    }

    pub fn counter() -> u64 {
        super::lapic::rdtsc()
    }

    #[target_feature(enable = "rdseed")]
    unsafe fn seed() -> Option<u64> {
        let mut v = 0;
        (0..64).find_map(|_| (_rdseed64_step(&mut v) == 1).then_some(v))
    }

    #[target_feature(enable = "rdrand")]
    unsafe fn rand() -> Option<u64> {
        let mut v = 0;
        (0..16).find_map(|_| (_rdrand64_step(&mut v) == 1).then_some(v))
    }

    pub fn random() -> Option<u64> {
        if __cpuid(0).eax >= 7
            && __cpuid_count(7, 0).ebx & (1 << 18) != 0
            && let Some(v) = unsafe { seed() }
        {
            return Some(v);
        }
        if __cpuid(1).ecx & (1 << 30) != 0 {
            return unsafe { rand() };
        }
        None
    }

    fn flush() {
        unsafe { asm!("mov {t}, cr3", "mov cr3, {t}", t = out(reg) _, options(nostack)) };
    }

    pub fn map_window(slot: usize, first: usize) {
        let table = &raw const boot_pd_kern as *mut u64;
        unsafe {
            let base = table.add(first).read_volatile();
            (slot..512).for_each(|j| table.add(j).write_volatile(0));
            flush();
            (slot..512).for_each(|j| table.add(j).write_volatile(base + ((j - slot) << 21) as u64));
            flush();
        }
    }
}

pub mod platform {
    use core::arch::asm;

    use microhx_abi::Error;

    use super::io;
    use crate::boot::acpi::ResetRegister;

    const RESET_CONTROL: u16 = 0xcf9;
    const RESET_CONTROL_SYSTEM: u8 = 0x02;
    const RESET_CONTROL_FULL: u8 = 0x06;
    const KBC_COMMAND: u16 = 0x64;
    const KBC_PULSE_RESET: u8 = 0xfe;
    const SETTLE_SPINS: usize = 1 << 20;

    fn settle() {
        (0..SETTLE_SPINS).for_each(|_| core::hint::spin_loop());
    }

    fn acpi_reset() {
        if let Some(r) = super::acpi::reset_register()
            && r.space == ResetRegister::SYSTEM_IO
            && let Ok(port) = u16::try_from(r.address)
        {
            io::outb(port, r.value);
            settle();
        }
    }

    fn triple_fault() -> ! {
        let empty = [0u16; 5];
        unsafe { asm!("lidt [{}]", "int3", in(reg) empty.as_ptr(), options(nostack)) };
        super::halt()
    }

    pub fn reset() -> Error {
        acpi_reset();
        io::outb(RESET_CONTROL, RESET_CONTROL_SYSTEM);
        io::outb(RESET_CONTROL, RESET_CONTROL_FULL);
        settle();
        io::outb(KBC_COMMAND, KBC_PULSE_RESET);
        settle();
        triple_fault()
    }

    pub fn power_off() -> Error {
        Error::IllegalOperation
    }
}

pub mod timer {
    pub fn irq() -> usize {
        super::lapic::TIMER_VECTOR - 32
    }

    pub fn now() -> u64 {
        super::lapic::rdtsc()
    }

    pub fn frequency() -> u64 {
        super::lapic::tsc_frequency()
    }

    pub fn set(deadline: Option<u64>) {
        super::lapic::set_timer(deadline);
    }
}

pub mod irq {
    use microhx_abi::Error;

    use super::ioapic;

    pub const IPI: usize = super::lapic::IPI_VECTOR - 32;
    pub const MSI_BASE: usize = 64;

    pub fn count() -> usize {
        super::lapic::TIMER_VECTOR - 32
    }

    pub fn route(irq: usize) -> Result<(), Error> {
        if irq >= MSI_BASE {
            return Err(Error::IllegalOperation);
        }
        ioapic::route(irq, (irq + 32) as u8)
    }

    pub fn unroute(irq: usize) {
        if irq < MSI_BASE {
            ioapic::unroute(irq);
        }
    }

    pub fn msi(irq: usize, _device: usize) -> Result<(usize, usize), Error> {
        if !super::acpi::msi_supported() {
            return Err(Error::IllegalOperation);
        }
        if !(MSI_BASE..count()).contains(&irq) {
            return Err(Error::RangeError);
        }
        let dest = crate::smp::hw_id(0);
        Ok((0xfee0_0000 | (dest & 0xff) << 12, irq + 32))
    }

    pub fn mask(irq: usize) {
        if irq < MSI_BASE {
            ioapic::mask(irq);
        }
    }

    pub fn unmask(irq: usize) {
        if irq < MSI_BASE {
            ioapic::unmask(irq);
        }
    }

    pub fn eoi(_irq: usize) {
        super::lapic::eoi();
    }

    pub fn pending() -> bool {
        super::lapic::pending()
    }
}

pub fn halt() -> ! {
    loop {
        unsafe { asm!("cli; hlt", options(nostack, nomem)) }
    }
}

pub fn shutdown() -> ! {
    io::outb(0xf4, 0x10);
    io::outl(0x604, 0x2000);
    halt()
}

pub mod gdb {
    pub use super::trap::KernelFrame as Frame;

    pub const PC_AFTER_BREAK: usize = 1;
    const TF: usize = 1 << 8;
    const GPR: [usize; 16] = [14, 13, 12, 11, 10, 9, 8, usize::MAX, 7, 6, 5, 4, 3, 2, 1, 0];

    pub fn breakpoint() {
        unsafe { core::arch::asm!("int3", options(nostack)) };
    }

    pub fn break_insn(kind: usize) -> Option<&'static [u8]> {
        (kind == 1).then_some(&[0xcc])
    }

    pub fn insn_len(_f: &Frame) -> usize {
        0
    }

    pub fn reg(f: &Frame, n: usize) -> Option<(u64, usize)> {
        Some(match n {
            7 => (f.rsp as u64, 8),
            0..=15 => (f.regs[GPR[n]] as u64, 8),
            16 => (f.rip as u64, 8),
            17 => (f.rflags as u64, 4),
            18 => (f.cs as u64, 4),
            19 => (f.ss as u64, 4),
            20..=23 => (0, 4),
            _ => return None,
        })
    }

    pub fn set_reg(f: &mut Frame, n: usize, v: u64) -> bool {
        let v = v as usize;
        match n {
            7 => f.rsp = v,
            0..=15 => f.regs[GPR[n]] = v,
            16 => f.rip = v,
            17 => f.rflags = (f.rflags & !0xcd5) | (v & 0xcd5),
            _ => return false,
        }
        true
    }

    pub fn pc(f: &Frame) -> usize {
        f.rip
    }

    pub fn set_pc(f: &mut Frame, pc: usize) {
        f.rip = pc;
    }

    pub fn set_step(f: &mut Frame, on: bool) -> bool {
        if on {
            f.rflags |= TF;
        } else {
            f.rflags &= !TF;
        }
        true
    }
}

pub mod idle {
    use core::arch::asm;

    use super::cpu::cpuid;
    use crate::idle::{Kind, State, add};
    use crate::smp::MAX_CPUS;
    use crate::sync::Global;

    #[repr(C, align(64))]
    struct Line([u64; 8]);

    static LINES: Global<[Line; MAX_CPUS]> = Global::new([const { Line([0; 8]) }; MAX_CPUS]);

    const NAMES: [&str; 8] = ["C0", "C1", "C2", "C3", "C4", "C5", "C6", "C7"];
    const EXIT_US: [u32; 8] = [0, 1, 20, 80, 120, 150, 200, 250];
    const RESIDENCY_US: [u32; 8] = [0, 2, 80, 300, 450, 600, 800, 1000];

    pub fn probe() {
        let max = cpuid(0, 0).eax;
        let monitor = cpuid(1, 0).ecx & (1 << 3) != 0;
        if monitor && max >= 5 {
            let leaf = cpuid(5, 0);
            let arat = max >= 6 && cpuid(6, 0).eax & (1 << 2) != 0;
            if leaf.ecx & 3 == 3 {
                for c in 2..8 {
                    if (leaf.edx >> (4 * c)) & 0xf == 0 {
                        continue;
                    }
                    add(State {
                        name: NAMES[c],
                        kind: Kind::Deep((c - 1) << 4),
                        exit_us: EXIT_US[c],
                        residency_us: RESIDENCY_US[c],
                        stops_timer: c >= 3 && !arat,
                    });
                }
            }
        }
        crate::idle::init("hlt");
    }

    pub fn enable_interrupts() {
        unsafe { asm!("sti", options(nomem, nostack)) };
    }

    pub fn disable_interrupts() {
        unsafe { asm!("cli", options(nomem, nostack)) };
    }

    pub fn wait() -> ! {
        loop {
            unsafe { asm!("sti", "hlt", "cli", options(nomem, nostack)) };
        }
    }

    pub fn deep(_index: usize, hint: usize) -> ! {
        let line = &raw const LINES.get()[crate::smp::cpu_id()] as usize;
        loop {
            unsafe {
                asm!("monitor", in("rax") line, in("ecx") 0, in("edx") 0, options(nostack));
                asm!("sti", "mwait", "cli", in("eax") hint as u32, in("ecx") 0, options(nostack));
            }
        }
    }
}
