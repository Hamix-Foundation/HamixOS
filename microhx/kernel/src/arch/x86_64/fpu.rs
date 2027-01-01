use core::arch::asm;

use super::UserContext;
use super::cpu;
use crate::sync::Global;

const CR0_MP: usize = 1 << 1;
const CR0_EM: usize = 1 << 2;
const CR0_TS: usize = 1 << 3;
const CR0_NE: usize = 1 << 5;
const CR4_OSFXSR: usize = 1 << 9;
const CR4_OSXMMEXCPT: usize = 1 << 10;
const CR4_OSXSAVE: usize = 1 << 18;
const XCR0_WANTED: u64 = 0b111;
const CPUID_HYPERVISOR: u32 = 1 << 31;
const HYPERVISOR_LEAF: u32 = 0x4000_0000;
const TCG_SIGNATURE: [u32; 3] = [
    u32::from_le_bytes(*b"TCGT"),
    u32::from_le_bytes(*b"CGTC"),
    u32::from_le_bytes(*b"GTCG"),
];
const INTEL_SIGNATURE: [u32; 3] = [
    u32::from_le_bytes(*b"Genu"),
    u32::from_le_bytes(*b"ineI"),
    u32::from_le_bytes(*b"ntel"),
];
const CPUID_ARCH_CAPABILITIES: u32 = 1 << 29;
const MSR_ARCH_CAPABILITIES: u32 = 0x10a;
const CAP_RDCL_NO: u64 = 1;
const FCW_DEFAULT: u16 = 0x037f;
const MXCSR_DEFAULT: u32 = 0x1f80;

#[repr(C, align(64))]
pub struct FpuState([u8; 832]);

struct Hw {
    xsave: bool,
    mask: u64,
}

static HW: Global<Hw> = Global::new(Hw { xsave: false, mask: 0 });
static OPEN: Global<[bool; crate::smp::MAX_CPUS]> = Global::new([true; crate::smp::MAX_CPUS]);

fn open() -> &'static mut bool {
    &mut OPEN.get()[crate::smp::cpu_id()]
}

fn cr0() -> usize {
    let v: usize;
    unsafe { asm!("mov {}, cr0", out(reg) v, options(nostack, nomem)) };
    v
}

fn set_cr0(v: usize) {
    unsafe { asm!("mov cr0, {}", in(reg) v, options(nostack)) };
}

fn cr4() -> usize {
    let v: usize;
    unsafe { asm!("mov {}, cr4", out(reg) v, options(nostack, nomem)) };
    v
}

fn set_cr4(v: usize) {
    unsafe { asm!("mov cr4, {}", in(reg) v, options(nostack)) };
}

pub fn traps_every_access() -> bool {
    let hypervisor = cpu::cpuid(1, 0).ecx & CPUID_HYPERVISOR != 0;
    let signature = cpu::cpuid(HYPERVISOR_LEAF, 0);
    !(hypervisor && [signature.ebx, signature.ecx, signature.edx] == TCG_SIGNATURE)
}

pub fn leaks_lazy_state() -> bool {
    let vendor = cpu::cpuid(0, 0);
    if [vendor.ebx, vendor.edx, vendor.ecx] != INTEL_SIGNATURE {
        return false;
    }
    let reports = cpu::cpuid(7, 0).edx & CPUID_ARCH_CAPABILITIES != 0;
    !(reports && cpu::rdmsr(MSR_ARCH_CAPABILITIES) & CAP_RDCL_NO != 0)
}

pub fn init() {
    let f1 = cpu::cpuid(1, 0);
    assert!(f1.edx & (1 << 24) != 0, "cpu has no fxsave");
    let hw = HW.get();
    hw.xsave = f1.ecx & (1 << 26) != 0;
    set_cr0((cr0() & !CR0_EM) | CR0_MP | CR0_NE);
    let mut cr4 = cr4() | CR4_OSFXSR | CR4_OSXMMEXCPT;
    if hw.xsave {
        cr4 |= CR4_OSXSAVE;
    }
    set_cr4(cr4);
    if hw.xsave {
        let d = cpu::cpuid(0xd, 0);
        hw.mask = ((d.edx as u64) << 32 | d.eax as u64) & XCR0_WANTED;
        unsafe {
            asm!("xsetbv", in("ecx") 0, in("eax") hw.mask as u32, in("edx") (hw.mask >> 32) as u32, options(nostack))
        };
        let size = cpu::cpuid(0xd, 0).ebx as usize;
        assert!(size <= core::mem::size_of::<FpuState>(), "xsave area of {size} bytes");
    }
    *open() = true;
    set_access_hw(false);
}

pub fn describe() -> &'static str {
    let hw = HW.get();
    match (hw.xsave, hw.mask & 4 != 0) {
        (true, true) => "xsave avx",
        (true, false) => "xsave sse",
        _ => "fxsave",
    }
}

fn set_access_hw(on: bool) {
    let open = open();
    if *open == on {
        return;
    }
    if on {
        unsafe { asm!("clts", options(nostack, nomem)) };
    } else {
        set_cr0(cr0() | CR0_TS);
    }
    *open = on;
}

pub fn set_access(_ctx: &mut UserContext, on: bool) {
    set_access_hw(on);
}

pub fn open_kernel() {
    set_access_hw(true);
}

pub fn needs_save(_ctx: &UserContext) -> bool {
    true
}

pub fn reset(s: &mut FpuState) {
    s.0.fill(0);
    s.0[0..2].copy_from_slice(&FCW_DEFAULT.to_le_bytes());
    s.0[24..28].copy_from_slice(&MXCSR_DEFAULT.to_le_bytes());
}

pub fn save(s: &mut FpuState) {
    let hw = HW.get();
    let p = s.0.as_mut_ptr();
    unsafe {
        if hw.xsave {
            asm!("xsave64 [{}]", in(reg) p, in("eax") hw.mask as u32, in("edx") (hw.mask >> 32) as u32, options(nostack));
        } else {
            asm!("fxsave64 [{}]", in(reg) p, options(nostack));
        }
    }
}

pub fn restore(s: &FpuState) {
    let hw = HW.get();
    let p = s.0.as_ptr();
    unsafe {
        if hw.xsave {
            asm!("xrstor64 [{}]", in(reg) p, in("eax") hw.mask as u32, in("edx") (hw.mask >> 32) as u32, options(nostack));
        } else {
            asm!("fxrstor64 [{}]", in(reg) p, options(nostack));
        }
    }
}

pub fn vector_bytes() -> usize {
    0
}

pub fn vector_length() -> usize {
    0
}

pub fn set_vector_access(_ctx: &mut UserContext, _on: bool) {}

pub fn vector_needs_save(_ctx: &UserContext) -> bool {
    false
}

pub fn vector_save(_area: *mut u8) {}

pub fn vector_restore(_area: *mut u8) {}

pub fn vector_init(_fpu: &mut FpuState) {}
