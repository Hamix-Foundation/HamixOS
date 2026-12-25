use super::cpu::{cpuid, rdmsr, wrmsr};
use super::io::{inb, outb};
use crate::drivers::mmio::Mmio;
use crate::sync::Global;

const MSR_APIC_BASE: u32 = 0x1b;
const REG_ID: u32 = 0x20;
const REG_EOI: u32 = 0xb0;
const REG_SVR: u32 = 0xf0;
const REG_TPR: u32 = 0x80;
const REG_LVT_TIMER: u32 = 0x320;
const REG_INIT_COUNT: u32 = 0x380;
const REG_CUR_COUNT: u32 = 0x390;
const REG_DIVIDE: u32 = 0x3e0;
const REG_ICR_LOW: u32 = 0x300;
const REG_ICR_HIGH: u32 = 0x310;
const ICR_PENDING: u32 = 1 << 12;

pub const TIMER_VECTOR: usize = 0xef;
pub const SPURIOUS_VECTOR: usize = 0xff;
pub const IPI_VECTOR: usize = 0xf0;

enum Mode {
    X2,
    X1(Mmio),
}

static MODE: Global<Mode> = Global::new(Mode::X2);

fn read(reg: u32) -> u32 {
    match MODE.get() {
        Mode::X2 => rdmsr(0x800 + (reg >> 4)) as u32,
        Mode::X1(m) => m.read32(reg as usize),
    }
}

fn write(reg: u32, v: u32) {
    match MODE.get() {
        Mode::X2 => wrmsr(0x800 + (reg >> 4), v as u64),
        Mode::X1(m) => m.write32(reg as usize, v),
    }
}

fn disable_pic() {
    for (port, v) in [
        (0x20, 0x11),
        (0xa0, 0x11),
        (0x21, 0x20),
        (0xa1, 0x28),
        (0x21, 4),
        (0xa1, 2),
        (0x21, 1),
        (0xa1, 1),
    ] {
        outb(port, v);
    }
    outb(0x21, 0xff);
    outb(0xa1, 0xff);
}

pub fn init() -> bool {
    disable_pic();
    enable()
}

pub fn enable() -> bool {
    let x2 = cpuid(1, 0).ecx & (1 << 21) != 0;
    let base = rdmsr(MSR_APIC_BASE);
    if x2 {
        wrmsr(MSR_APIC_BASE, base | (1 << 11) | (1 << 10));
        *MODE.get() = Mode::X2;
    } else {
        wrmsr(MSR_APIC_BASE, base | (1 << 11));
        if let Mode::X2 = MODE.get() {
            let pa = (base & 0xffff_f000) as usize;
            *MODE.get() = Mode::X1(Mmio(crate::mem::kspace::map_device(pa, 0x1000)));
        }
    }
    write(REG_TPR, 0);
    write(REG_SVR, 0x100 | SPURIOUS_VECTOR as u32);
    x2
}

pub fn boot_id() -> u32 {
    let leaf1 = cpuid(1, 0).ebx >> 24;
    if cpuid(0, 0).eax >= 0xb {
        cpuid(0xb, 0).edx
    } else {
        leaf1
    }
}

pub fn id() -> u32 {
    match MODE.get() {
        Mode::X2 => read(REG_ID),
        Mode::X1(_) => read(REG_ID) >> 24,
    }
}

pub fn pending() -> bool {
    (1..8).any(|i| read(0x200 + i * 0x10) != 0)
}

pub fn eoi() {
    write(REG_EOI, 0);
}

fn pit_wait_10ms() {
    let gate = inb(0x61);
    outb(0x61, (gate & 0xfd) | 1);
    outb(0x43, 0xb0);
    let count: u16 = 11932;
    outb(0x42, count as u8);
    outb(0x42, (count >> 8) as u8);
    let v = inb(0x61) & 0xfe;
    outb(0x61, v);
    outb(0x61, v | 1);
}

fn pit_done() -> bool {
    inb(0x61) & 0x20 != 0
}

struct Calibration {
    tsc_per_10ms: u64,
    lapic_per_10ms: u64,
    deadline: bool,
}

static CAL: Global<Calibration> = Global::new(Calibration {
    tsc_per_10ms: 0,
    lapic_per_10ms: 0,
    deadline: false,
});
const MSR_TSC_DEADLINE: u32 = 0x6e0;

pub fn wait_10ms() {
    pit_wait_10ms();
    while !pit_done() {
        core::hint::spin_loop();
    }
}

pub fn send_icr(dest: u32, low: u32) {
    match MODE.get() {
        Mode::X2 => wrmsr(0x830, (dest as u64) << 32 | low as u64),
        Mode::X1(_) => {
            write(REG_ICR_HIGH, dest << 24);
            write(REG_ICR_LOW, low);
            while read(REG_ICR_LOW) & ICR_PENDING != 0 {
                core::hint::spin_loop();
            }
        }
    }
}

pub fn send_ipi(dest: u32) {
    send_icr(dest, IPI_VECTOR as u32);
}

pub fn rdtsc() -> u64 {
    unsafe { core::arch::x86_64::_rdtsc() }
}

const CALIBRATION_SAMPLES: usize = 5;
const HYPERVISOR_PRESENT: u32 = 1 << 31;
const HYPERVISOR_LEAVES: u32 = 0x4000_0000;
const HYPERVISOR_TIMING: u32 = 0x4000_0010;
const CRYSTAL_LEAF: u32 = 0x15;
const PERIODS_PER_SECOND: u64 = 100;

fn sample_10ms() -> (u64, u64) {
    pit_wait_10ms();
    write(REG_INIT_COUNT, u32::MAX);
    let t0 = rdtsc();
    while !pit_done() {
        core::hint::spin_loop();
    }
    let t1 = rdtsc();
    let lapic = u32::MAX - read(REG_CUR_COUNT);
    write(REG_INIT_COUNT, 0);
    (t1 - t0, u64::from(lapic))
}

fn hypervisor_tsc_hz() -> Option<u64> {
    if cpuid(1, 0).ecx & HYPERVISOR_PRESENT == 0 || cpuid(HYPERVISOR_LEAVES, 0).eax < HYPERVISOR_TIMING {
        return None;
    }
    let khz = u64::from(cpuid(HYPERVISOR_TIMING, 0).eax);
    (khz != 0).then_some(khz * 1000)
}

fn crystal_tsc_hz() -> Option<u64> {
    if cpuid(0, 0).eax < CRYSTAL_LEAF {
        return None;
    }
    let leaf = cpuid(CRYSTAL_LEAF, 0);
    let (denominator, numerator, crystal) = (u64::from(leaf.eax), u64::from(leaf.ebx), u64::from(leaf.ecx));
    (denominator != 0 && numerator != 0 && crystal != 0).then(|| crystal * numerator / denominator)
}

fn calibrate() {
    write(REG_DIVIDE, 0x3);
    write(REG_LVT_TIMER, 1 << 16);
    let (measured_tsc, lapic) = (0..CALIBRATION_SAMPLES)
        .map(|_| sample_10ms())
        .min_by_key(|&(tsc, _)| tsc)
        .unwrap_or((1, 1));
    let reported = hypervisor_tsc_hz()
        .or_else(crystal_tsc_hz)
        .map(|hz| hz / PERIODS_PER_SECOND);
    let c = CAL.get();
    c.tsc_per_10ms = reported.unwrap_or(measured_tsc).max(1);
    c.lapic_per_10ms = lapic.max(1);
    c.deadline = cpuid(1, 0).ecx & (1 << 24) != 0 && !crate::time::legacy();
}

pub fn start_timer() {
    if CAL.get().tsc_per_10ms == 0 {
        calibrate();
    }
    write(REG_DIVIDE, 0x3);
    if CAL.get().deadline {
        write(REG_LVT_TIMER, TIMER_VECTOR as u32 | (2 << 17));
        unsafe { core::arch::asm!("mfence", options(nostack)) };
    } else {
        write(REG_LVT_TIMER, TIMER_VECTOR as u32);
    }
    set_timer(None);
}

pub fn tsc_frequency() -> u64 {
    CAL.get().tsc_per_10ms * 100
}

pub fn timer_kind() -> &'static str {
    if CAL.get().deadline {
        "tsc-deadline"
    } else {
        "lapic one-shot"
    }
}

pub fn set_timer(deadline: Option<u64>) {
    let c = CAL.get();
    if c.deadline {
        wrmsr(MSR_TSC_DEADLINE, deadline.map_or(0, |d| d.max(1)));
        return;
    }
    let count = match deadline {
        None => 0,
        Some(d) => {
            let delta = d.saturating_sub(rdtsc()) as u128;
            (delta * c.lapic_per_10ms as u128 / c.tsc_per_10ms as u128).clamp(1, u32::MAX as u128) as u32
        }
    };
    write(REG_INIT_COUNT, count);
}
