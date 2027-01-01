mod acpi;
mod aia;
mod context;
pub mod fpu;
pub mod mmu;
mod plic;
pub mod sbi;
pub mod smp;
mod trap;
pub mod virt;

pub use context::UserContext;
pub use trap::{idle, return_to_user};

pub fn adopt_instructions() {
    unsafe { core::arch::asm!("fence.i", options(nostack)) };
}

pub fn publish_code(_start: usize, _bytes: usize) {
    adopt_instructions();
}

use core::arch::{asm, global_asm};

use crate::boot::fdt::Fdt;
use crate::boot::{BootParams, Region};
use crate::drivers::uart::Uart;

global_asm!(include_str!("boot.S"));

pub const NAME: &str = "riscv64";

unsafe extern "C" {
    static kernel_phys_base: usize;
    static boot_root: u8;
}

pub fn msi_doorbell() -> Option<usize> {
    aia::doorbell()
}

pub mod layout {
    pub const PHYSMAP_BASE: usize = 0xffff_ffc0_0000_0000;
    pub const KERNEL_VBASE: usize = 0xffff_ffff_8000_0000;
    pub const DEVICE_BASE: usize = 0xffff_ffff_c000_0000;
    pub const DEVICE_END: usize = 0xffff_ffff_ffe0_0000;

    pub fn user_top() -> usize {
        1 << (9 * super::mmu::levels() + 11)
    }

    pub fn kernel_window_phys() -> usize {
        unsafe { core::ptr::read_volatile(&raw const super::kernel_phys_base) }
    }
}

#[derive(Clone, Copy)]
enum Intc {
    Plic(plic::Desc),
    Aplic(aia::Desc),
}

struct Described(Option<Intc>);

impl core::fmt::Display for Described {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self.0 {
            Some(Intc::Plic(p)) => write!(f, "PLIC with {} sources (context {})", p.sources, p.context),
            Some(Intc::Aplic(a)) => match a.mode {
                aia::Mode::Direct { idc } => write!(f, "APLIC with {} sources (direct, idc {idc})", a.sources),
                aia::Mode::Msi { file, ids, .. } => {
                    write!(
                        f,
                        "APLIC with {} sources (msi), IMSIC {ids} ids at {file:#x}",
                        a.sources
                    )
                }
            },
            None => f.write_str("no interrupt controller"),
        }
    }
}

struct Platform {
    intc: Option<Intc>,
    timebase: Option<u64>,
    sstc: bool,
    vector: bool,
}

static PLATFORM: crate::sync::Global<Option<Platform>> = crate::sync::Global::new(None);

fn all_harts_have(fdt: &Fdt, ext: &str) -> bool {
    let mut harts = 0;
    let mut with = 0;
    fdt.walk(|n, parents| {
        if parents.last() == Some(&"cpus") && n.name.starts_with("cpu@") {
            harts += 1;
            let listed = n
                .prop("riscv,isa-extensions")
                .is_some_and(|p| p.strings().any(|e| e == ext));
            let in_isa = n.prop("riscv,isa").is_some_and(|p| acpi::isa_has(p.str(), ext));
            if listed || in_isa {
                with += 1;
            }
        }
        true
    });
    harts > 0 && harts == with
}

fn from_fdt(fdt: &Fdt, hart: usize) -> Platform {
    if let Some(uart) = crate::drivers::uart::from_fdt(fdt) {
        crate::console::install(uart);
    }
    Platform {
        intc: aia::from_fdt(fdt, plic::hart_intc(fdt, hart))
            .map(Intc::Aplic)
            .or_else(|| plic::from_fdt(fdt, hart).map(Intc::Plic)),
        timebase: fdt.timebase_frequency(),
        sstc: all_harts_have(fdt, "sstc"),
        vector: all_harts_have(fdt, "v"),
    }
}

#[unsafe(no_mangle)]
extern "C" fn riscv64_boot(hart: usize, arg: usize) -> ! {
    if crate::kaslr::randomize(arg).is_some() {
        unsafe { kaslr::riscv_restart(hart, arg) }
    }
    trap::early(0);
    crate::console::install(Uart::Sbi);
    let mut params = crate::boot::early_params(arg, "sbi");
    params.boot_cpu = hart;
    let window = layout::kernel_window_phys() & !((1 << 30) - 1);
    crate::mem::kspace::init_boot(crate::mem::virt_to_phys(&raw const boot_root as usize));
    crate::early_init(&params, Region::new(window, window + (1 << 30)));
    let fdt = params
        .fdt
        .map(|dtb| unsafe { Fdt::from_ptr(crate::mem::phys_to_virt(dtb) as *const u8) }.expect("bad device tree"));
    let platform = match fdt {
        Some(fdt) => from_fdt(&fdt, hart),
        None => acpi::parse(&mut params),
    };
    *PLATFORM.get() = Some(platform);
    crate::kmain(params)
}

pub fn init(params: &BootParams) {
    trap::init();
    let platform = PLATFORM.get().as_ref().expect("platform");
    let intc = platform.intc;
    irq::init(intc);
    let freq = platform.timebase.unwrap_or(10_000_000);
    timer::init(platform.sstc, freq);
    if platform.vector {
        fpu::enable_vector();
    }
    crate::kprintln!(
        "cpu: hart {}, {} paging, {}, tickless {} timer ({} MHz timebase)",
        params.boot_cpu,
        mmu::name(),
        Described(intc),
        if timer::sstc() { "sstc" } else { "sbi" },
        freq / 1_000_000
    );
    idle::probe(params);
}

pub fn phys_limit() -> usize {
    1 << 40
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
    pub const fn for_user() -> u64 {
        0
    }
}

pub mod kaslr {
    use core::arch::asm;

    pub const RELATIVE: u32 = 3;

    unsafe extern "C" {
        static boot_l1_kern: u8;
        pub fn riscv_restart(hart: usize, arg: usize) -> !;
    }

    pub fn counter() -> u64 {
        let v: u64;
        unsafe { asm!("rdtime {}", out(reg) v, options(nostack, nomem)) };
        v
    }

    const TRAPPED: u64 = u64::MAX;
    const OPST_SHIFT: u64 = 30;
    const OPST_MASK: u64 = 0b11;
    const OPST_ES16: u64 = 0b10;
    const OPST_DEAD: u64 = 0b11;
    const ENTROPY_MASK: u64 = 0xffff;
    const ENTROPY_BITS: u32 = 16;
    const SEED_POLLS: usize = 4096;

    fn read_seed() -> u64 {
        let mut v = TRAPPED;
        unsafe {
            asm!(
                "csrrci {sstatus}, sstatus, 2",
                "la {handler}, 2f",
                "csrrw {handler}, stvec, {handler}",
                "csrrw {v}, 0x015, x0",
                ".balign 4",
                "2:",
                "csrw stvec, {handler}",
                "csrw sstatus, {sstatus}",
                v = inout(reg) v,
                handler = out(reg) _,
                sstatus = out(reg) _,
                options(nostack),
            )
        };
        v
    }

    fn entropy16() -> Option<u64> {
        for _ in 0..SEED_POLLS {
            let v = read_seed();
            if v == TRAPPED {
                return None;
            }
            match (v >> OPST_SHIFT) & OPST_MASK {
                OPST_ES16 => return Some(v & ENTROPY_MASK),
                OPST_DEAD => return None,
                _ => core::hint::spin_loop(),
            }
        }
        None
    }

    pub fn random() -> Option<u64> {
        (0..u64::BITS / ENTROPY_BITS).try_fold(0, |acc, _| Some(acc << ENTROPY_BITS | entropy16()?))
    }

    pub fn map_window(slot: usize, first: usize) {
        let table = &raw const boot_l1_kern as *mut u64;
        unsafe {
            let base = table.add(first).read_volatile();
            (slot..512).for_each(|j| table.add(j).write_volatile(0));
            asm!("sfence.vma", options(nostack));
            (slot..512).for_each(|j| table.add(j).write_volatile(base + ((j - slot) << 19) as u64));
            asm!("sfence.vma", options(nostack));
        }
    }
}

pub mod platform {
    use microhx_abi::Error;

    use super::sbi;

    pub fn reset() -> Error {
        sbi::system_reset(sbi::RESET_COLD_REBOOT);
        Error::IllegalOperation
    }

    pub fn power_off() -> Error {
        sbi::system_reset(sbi::RESET_SHUTDOWN);
        Error::IllegalOperation
    }
}

pub mod timer {
    use crate::sync::Global;

    static FREQ: Global<u64> = Global::new(10_000_000);
    static SSTC: Global<bool> = Global::new(false);

    pub fn init(sstc: bool, freq: u64) {
        *FREQ.get() = freq;
        *SSTC.get() = sstc && !crate::time::legacy();
        set(None);
    }

    pub fn start_local() {
        set(None);
    }

    pub fn sstc() -> bool {
        *SSTC.get()
    }

    pub fn irq() -> usize {
        0
    }

    pub fn now() -> u64 {
        let t: u64;
        unsafe { core::arch::asm!("rdtime {}", out(reg) t, options(nostack, nomem)) };
        t
    }

    pub fn frequency() -> u64 {
        *FREQ.get()
    }

    pub fn set(deadline: Option<u64>) {
        let v = deadline.unwrap_or(u64::MAX);
        if *SSTC.get() {
            unsafe { core::arch::asm!("csrw 0x14d, {}", in(reg) v, options(nostack, nomem)) };
        } else {
            super::sbi::set_timer(v);
        }
    }
}

pub mod irq {
    use super::{Intc, aia, plic};
    use crate::sync::Global;

    pub const IPI: usize = usize::MAX;

    static KIND: Global<Option<Intc>> = Global::new(None);

    pub(super) fn init(intc: Option<Intc>) {
        match intc {
            Some(Intc::Plic(p)) => plic::init(p),
            Some(Intc::Aplic(a)) => aia::init(a),
            None => {}
        }
        *KIND.get() = intc;
    }

    fn aplic() -> bool {
        matches!(*KIND.get(), Some(Intc::Aplic(_)))
    }

    pub fn route(irq: usize) -> Result<(), microhx_abi::Error> {
        if aia::is_msi(irq) {
            return Err(microhx_abi::Error::IllegalOperation);
        }
        Ok(())
    }

    pub fn unroute(_irq: usize) {}

    pub fn pending() -> bool {
        let (sip, sie): (usize, usize);
        unsafe {
            core::arch::asm!("csrr {}, sip", "csrr {}, sie", out(reg) sip, out(reg) sie, options(nostack, nomem))
        };
        sip & sie != 0
    }

    pub fn msi(irq: usize, _device: usize) -> Result<(usize, usize), microhx_abi::Error> {
        aia::msi(irq)
    }

    pub fn count() -> usize {
        if aplic() { aia::count() } else { plic::count() }
    }

    pub fn mask(irq: usize) {
        if aplic() { aia::mask(irq) } else { plic::mask(irq) }
    }

    pub fn unmask(irq: usize) {
        if aplic() { aia::unmask(irq) } else { plic::unmask(irq) }
    }

    pub fn eoi(irq: usize) {
        if irq == IPI || aplic() {
            return;
        }
        plic::complete(irq);
    }

    pub fn dispatch() -> ! {
        crate::entry::lock();
        let irq = if aplic() { aia::claim() } else { plic::claim() };
        match irq {
            0 => crate::sched::exit_kernel(),
            irq => crate::entry::interrupt(irq),
        }
    }
}

pub fn halt() -> ! {
    loop {
        unsafe { asm!("csrci sstatus, 2", "wfi", options(nostack, nomem)) }
    }
}

pub fn shutdown() -> ! {
    sbi::shutdown()
}

pub mod gdb {
    use core::arch::asm;

    pub use super::trap::KernelFrame as Frame;

    pub const PC_AFTER_BREAK: usize = 0;

    pub fn breakpoint() {
        unsafe {
            asm!(
                ".option push",
                ".option norvc",
                "ebreak",
                ".option pop",
                options(nostack)
            )
        };
    }

    pub fn break_insn(kind: usize) -> Option<&'static [u8]> {
        match kind {
            2 => Some(&[0x02, 0x90]),
            4 => Some(&[0x73, 0x00, 0x10, 0x00]),
            _ => None,
        }
    }

    pub fn insn_len(f: &Frame) -> usize {
        let low = unsafe { (f.pc as *const u16).read_volatile() };
        if low & 3 == 3 { 4 } else { 2 }
    }

    pub fn reg(f: &Frame, n: usize) -> Option<(u64, usize)> {
        Some(match n {
            0 => (0, 8),
            1..=31 => (f.x[n] as u64, 8),
            32 => (f.pc as u64, 8),
            _ => return None,
        })
    }

    pub fn set_reg(f: &mut Frame, n: usize, v: u64) -> bool {
        match n {
            1 | 3..=31 => f.x[n] = v as usize,
            32 => f.pc = v as usize,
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

    pub fn set_step(_f: &mut Frame, _on: bool) -> bool {
        false
    }
}

pub mod idle {
    use core::arch::asm;

    use super::sbi;
    use crate::boot::BootParams;
    use crate::boot::fdt::Fdt;
    use crate::idle::{Kind, State, add};

    const HART_SUSPEND: usize = 3;
    const NON_RETENTIVE: u32 = 0x8000_0000;

    pub fn probe(params: &BootParams) {
        let spec = sbi::call(sbi::EXT_BASE, 0, 0, 0, 0).value;
        if spec >= 3 && sbi::probe(sbi::EXT_HSM) {
            let fdt = params
                .fdt
                .and_then(|p| unsafe { Fdt::from_ptr(crate::mem::phys_to_virt(p) as *const u8) });
            let found = fdt.map_or(0, |f| {
                crate::idle::from_fdt(&f, "riscv,idle-state", "riscv,sbi-suspend-param", |p| {
                    (p & NON_RETENTIVE == 0).then_some(Kind::Deep(p as usize))
                })
            });
            if found == 0 {
                add(State {
                    name: "sbi-retentive",
                    kind: Kind::Deep(0),
                    exit_us: 30,
                    residency_us: 500,
                    stops_timer: false,
                });
            }
        }
        crate::idle::init("wfi");
    }

    pub fn enable_interrupts() {
        unsafe { asm!("csrsi sstatus, 2", options(nomem, nostack)) };
    }

    pub fn disable_interrupts() {
        unsafe { asm!("csrci sstatus, 2", options(nomem, nostack)) };
    }

    pub fn wait() -> ! {
        loop {
            unsafe { asm!("csrsi sstatus, 2", "wfi", "csrci sstatus, 2", options(nomem, nostack)) };
        }
    }

    pub fn deep(index: usize, param: usize) -> ! {
        loop {
            disable_interrupts();
            let r = sbi::call(sbi::EXT_HSM, HART_SUSPEND, param, 0, 0);
            enable_interrupts();
            if r.error != 0 {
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
