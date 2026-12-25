use core::arch::asm;

use microhx_abi::object::vcpu;

use crate::boot::BootParams;
use crate::mem::ptable::{Format, Perm};
use crate::mem::{PAGE_SIZE, phys_ptr};
use crate::virt::Exit;

const HYP_RUN: usize = 0x4d48_0001;
const G_SP: usize = 248;
const G_PC: usize = 256;
const G_PSTATE: usize = 264;
const G_SYS: usize = 272;
const VTTBR: usize = 840;
const VTCR: usize = 848;
const HCR: usize = 856;
const FLUSH: usize = 864;
const ESR: usize = 872;
const FAR: usize = 880;
const HPFAR: usize = 888;
const KIND: usize = 896;

const SCTLR_RES1: u64 = 0x30d0_0800;
const PSTATE_EL1H_MASKED: u64 = 0x3c5;
const HCR_GUEST: u64 = (1 << 31) | (1 << 19) | (1 << 14) | (1 << 13) | (1 << 5) | (1 << 4) | (1 << 3) | (1 << 1) | 1;
const VTCR_BASE: u64 = (1 << 31) | (3 << 12) | (1 << 10) | (1 << 8) | (1 << 6) | 25;

const KIND_SYNC: u64 = 1;
const EC_HVC64: u64 = 0x16;
const EC_IABT_LOW: u64 = 0x20;
const EC_DABT_LOW: u64 = 0x24;

const PTE_VALID: u64 = 3;
const PTE_NORMAL: u64 = 0xf << 2;
const PTE_DEVICE: u64 = 1 << 2;
const PTE_READ: u64 = 1 << 6;
const PTE_WRITE: u64 = 1 << 7;
const PTE_ISH: u64 = 3 << 8;
const PTE_AF: u64 = 1 << 10;
const PTE_XN: u64 = 2 << 53;
const ADDR: u64 = 0x0000_ffff_ffff_f000;

unsafe extern "C" {
    static aarch64_boot_el2: u64;
}

#[repr(C)]
pub struct State {
    area: usize,
}

pub struct Stage2;

impl Format for Stage2 {
    fn table(&self, pa: usize, _level: usize) -> u64 {
        pa as u64 | PTE_VALID
    }

    fn leaf(&self, pa: usize, perm: Perm) -> u64 {
        pa as u64
            | PTE_VALID
            | PTE_AF
            | PTE_READ
            | if perm.device { PTE_DEVICE } else { PTE_NORMAL | PTE_ISH }
            | if perm.write { PTE_WRITE } else { 0 }
            | if perm.exec { 0 } else { PTE_XN }
    }

    fn valid(&self, e: u64) -> bool {
        e & 1 != 0
    }

    fn entry_pa(&self, e: u64) -> usize {
        (e & ADDR) as usize
    }
}

static VTCR_VALUE: crate::sync::Global<u64> = crate::sync::Global::new(0);

pub fn probe(_params: &BootParams) -> Option<&'static str> {
    if unsafe { core::ptr::read_volatile(&raw const aarch64_boot_el2) } == 0 {
        return None;
    }
    let mmfr0: u64;
    unsafe { asm!("mrs {}, id_aa64mmfr0_el1", out(reg) mmfr0, options(nostack, nomem)) };
    *VTCR_VALUE.get() = VTCR_BASE | (mmfr0 & 7).min(5) << 16;
    super::gic::unmask(HYP_TIMER_PPI);
    Some("arm el2 (nvhe world switch), el1 guests, stage 2 with 4 KiB granule")
}

pub const HYP_TIMER_PPI: usize = 26;

pub fn enabled() -> bool {
    unsafe { core::ptr::read_volatile(&raw const aarch64_boot_el2) != 0 }
}

pub fn vmids() -> usize {
    256
}

pub fn space_root(pa: usize) -> usize {
    pa
}

pub fn init_space(_pa: usize) {}

fn word(area: usize, off: usize) -> *mut u64 {
    phys_ptr::<u64>(area + off)
}

pub fn init_state(s: &mut State, pa: usize) {
    s.area = pa;
    unsafe {
        core::ptr::write_bytes(phys_ptr::<u8>(pa), 0, PAGE_SIZE);
        word(pa, G_PSTATE).write(PSTATE_EL1H_MASKED);
        word(pa, G_SYS).write(SCTLR_RES1);
    }
}

pub fn reg(s: &State, i: usize) -> Option<u64> {
    let off = match i {
        0..31 => 8 * i,
        31 => G_SP,
        vcpu::REG_PC => G_PC,
        vcpu::REG_FLAGS => G_PSTATE,
        _ => return None,
    };
    Some(unsafe { word(s.area, off).read() })
}

pub fn set_reg(s: &mut State, i: usize, v: u64) -> bool {
    let (off, v) = match i {
        0..31 => (8 * i, v),
        31 => (G_SP, v),
        vcpu::REG_PC => (G_PC, v),
        vcpu::REG_FLAGS => (G_PSTATE, (v & !0xf) | 5),
        _ => return false,
    };
    unsafe { word(s.area, off).write(v) };
    true
}

fn clean(area: usize) {
    let va = crate::mem::phys_to_virt(area);
    for line in (va..va + PAGE_SIZE).step_by(64) {
        unsafe { asm!("dc civac, {}", in(reg) line, options(nostack)) };
    }
    unsafe { asm!("dsb sy", options(nostack)) };
}

pub fn run(s: &mut State, _pa: usize, root: usize, vmid: usize, fresh: bool) -> Exit {
    let area = s.area;
    unsafe {
        word(area, VTTBR).write(root as u64 | (vmid as u64) << 48);
        word(area, VTCR).write(*VTCR_VALUE.get());
        word(area, HCR).write(HCR_GUEST);
        word(area, FLUSH).write(fresh as u64);
    }
    clean(area);
    unsafe {
        asm!(
            "hvc #0",
            inout("x0") HYP_RUN => _,
            inout("x1") area => _,
            out("x2") _, out("x3") _, out("x4") _, out("x5") _, out("x6") _, out("x7") _,
            out("x8") _, out("x9") _, out("x10") _, out("x11") _, out("x12") _, out("x13") _,
            out("x14") _, out("x15") _, out("x16") _, out("x17") _,
            options(nostack)
        );
    }
    clean(area);
    let r = |off| unsafe { word(area, off).read() };
    let pc = r(G_PC) as usize;
    if r(KIND) != KIND_SYNC {
        return Exit {
            reason: vcpu::EXIT_INTERRUPT,
            a: r(KIND) as usize,
            b: 0,
            c: pc,
        };
    }
    let esr = r(ESR);
    match esr >> 26 {
        EC_HVC64 => Exit {
            reason: vcpu::EXIT_HYPERCALL,
            a: r(0) as usize,
            b: r(8) as usize,
            c: pc - 4,
        },
        ec @ (EC_IABT_LOW | EC_DABT_LOW) if esr & 0x3c == 0x04 || esr & 0x3c == 0x08 || esr & 0x3c == 0x0c => {
            let gpa = ((r(HPFAR) >> 4) << 12) as usize | (r(FAR) as usize & 0xfff);
            Exit {
                reason: vcpu::EXIT_GUEST_FAULT,
                a: gpa,
                b: match ec {
                    EC_IABT_LOW => vcpu::FAULT_EXEC,
                    _ if esr & (1 << 6) != 0 => vcpu::FAULT_WRITE,
                    _ => vcpu::FAULT_READ,
                },
                c: pc,
            }
        }
        _ => Exit {
            reason: vcpu::EXIT_UNHANDLED,
            a: esr as usize,
            b: r(FAR) as usize,
            c: pc,
        },
    }
}
