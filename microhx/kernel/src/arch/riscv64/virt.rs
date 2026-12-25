use core::arch::{asm, global_asm};

use microhx_abi::object::vcpu;

use crate::boot::BootParams;
use crate::boot::fdt::Fdt;
use crate::mem::ptable::{Format, Perm};
use crate::sync::Global;
use crate::virt::Exit;

const PTE_V: u64 = 1;
const PTE_R: u64 = 1 << 1;
const PTE_W: u64 = 1 << 2;
const PTE_X: u64 = 1 << 3;
const PTE_U: u64 = 1 << 4;
const PTE_A: u64 = 1 << 6;
const PTE_D: u64 = 1 << 7;

const HSTATUS_SPV: u64 = 1 << 7;
const HSTATUS_SPVP: u64 = 1 << 8;
const HSTATUS_VTW: u64 = 1 << 21;
const SSTATUS_SPP: u64 = 1 << 8;
const SSTATUS_SPIE: u64 = 1 << 5;
const SSTATUS_FS: u64 = 3 << 13;
const SSTATUS_VS: u64 = 3 << 9;
const HGATP_SV39X4: u64 = 8 << 60;
const VSSTATUS_RESET: u64 = 2 << 32;

const CAUSE_INTERRUPT: u64 = 1 << 63;
const CAUSE_VS_ECALL: u64 = 10;
const CAUSE_FETCH_GUEST_PAGE_FAULT: u64 = 20;
const CAUSE_LOAD_GUEST_PAGE_FAULT: u64 = 21;
const CAUSE_STORE_GUEST_PAGE_FAULT: u64 = 23;

const VS_CSRS: usize = 8;

#[repr(C)]
pub struct State {
    gpr: [u64; 32],
    pc: u64,
    vs: [u64; VS_CSRS],
    host: [u64; 18],
}

global_asm!(
    ".pushsection .text",
    ".global riscv_guest_run",
    ".align 2",
    "riscv_guest_run:",
    "sd ra, 328(a0)",
    "sd sp, 336(a0)",
    "sd gp, 344(a0)",
    "sd tp, 352(a0)",
    "sd s0, 360(a0)",
    "sd s1, 368(a0)",
    "sd s2, 376(a0)",
    "sd s3, 384(a0)",
    "sd s4, 392(a0)",
    "sd s5, 400(a0)",
    "sd s6, 408(a0)",
    "sd s7, 416(a0)",
    "sd s8, 424(a0)",
    "sd s9, 432(a0)",
    "sd s10, 440(a0)",
    "sd s11, 448(a0)",
    "csrr t0, stvec",
    "sd t0, 456(a0)",
    "csrr t0, sscratch",
    "sd t0, 464(a0)",
    "la t0, riscv_guest_exit",
    "csrw stvec, t0",
    "csrw sscratch, a0",
    "ld x1, 8(a0)",
    "ld x2, 16(a0)",
    "ld x3, 24(a0)",
    "ld x4, 32(a0)",
    "ld x5, 40(a0)",
    "ld x6, 48(a0)",
    "ld x7, 56(a0)",
    "ld x8, 64(a0)",
    "ld x9, 72(a0)",
    "ld x11, 88(a0)",
    "ld x12, 96(a0)",
    "ld x13, 104(a0)",
    "ld x14, 112(a0)",
    "ld x15, 120(a0)",
    "ld x16, 128(a0)",
    "ld x17, 136(a0)",
    "ld x18, 144(a0)",
    "ld x19, 152(a0)",
    "ld x20, 160(a0)",
    "ld x21, 168(a0)",
    "ld x22, 176(a0)",
    "ld x23, 184(a0)",
    "ld x24, 192(a0)",
    "ld x25, 200(a0)",
    "ld x26, 208(a0)",
    "ld x27, 216(a0)",
    "ld x28, 224(a0)",
    "ld x29, 232(a0)",
    "ld x30, 240(a0)",
    "ld x31, 248(a0)",
    "ld x10, 80(a0)",
    "sret",
    ".align 2",
    "riscv_guest_exit:",
    "csrrw a0, sscratch, a0",
    "sd x1, 8(a0)",
    "sd x2, 16(a0)",
    "sd x3, 24(a0)",
    "sd x4, 32(a0)",
    "sd x5, 40(a0)",
    "sd x6, 48(a0)",
    "sd x7, 56(a0)",
    "sd x8, 64(a0)",
    "sd x9, 72(a0)",
    "sd x11, 88(a0)",
    "sd x12, 96(a0)",
    "sd x13, 104(a0)",
    "sd x14, 112(a0)",
    "sd x15, 120(a0)",
    "sd x16, 128(a0)",
    "sd x17, 136(a0)",
    "sd x18, 144(a0)",
    "sd x19, 152(a0)",
    "sd x20, 160(a0)",
    "sd x21, 168(a0)",
    "sd x22, 176(a0)",
    "sd x23, 184(a0)",
    "sd x24, 192(a0)",
    "sd x25, 200(a0)",
    "sd x26, 208(a0)",
    "sd x27, 216(a0)",
    "sd x28, 224(a0)",
    "sd x29, 232(a0)",
    "sd x30, 240(a0)",
    "sd x31, 248(a0)",
    "csrr t0, sscratch",
    "sd t0, 80(a0)",
    "ld t0, 456(a0)",
    "csrw stvec, t0",
    "ld t0, 464(a0)",
    "csrw sscratch, t0",
    "ld ra, 328(a0)",
    "ld sp, 336(a0)",
    "ld gp, 344(a0)",
    "ld tp, 352(a0)",
    "ld s0, 360(a0)",
    "ld s1, 368(a0)",
    "ld s2, 376(a0)",
    "ld s3, 384(a0)",
    "ld s4, 392(a0)",
    "ld s5, 400(a0)",
    "ld s6, 408(a0)",
    "ld s7, 416(a0)",
    "ld s8, 424(a0)",
    "ld s9, 432(a0)",
    "ld s10, 440(a0)",
    "ld s11, 448(a0)",
    "ret",
    ".popsection",
);

unsafe extern "C" {
    fn riscv_guest_run(state: *mut State);
}

const _: () = assert!(core::mem::offset_of!(State, host) == 328);

pub struct Stage2;

impl Format for Stage2 {
    fn table(&self, pa: usize, _level: usize) -> u64 {
        ((pa >> 12) << 10) as u64 | PTE_V
    }

    fn leaf(&self, pa: usize, perm: Perm) -> u64 {
        ((pa >> 12) << 10) as u64
            | PTE_V
            | PTE_R
            | PTE_U
            | PTE_A
            | PTE_D
            | if perm.write { PTE_W } else { 0 }
            | if perm.exec { PTE_X } else { 0 }
    }

    fn valid(&self, e: u64) -> bool {
        e & PTE_V != 0
    }

    fn entry_pa(&self, e: u64) -> usize {
        (((e >> 10) & ((1 << 44) - 1)) << 12) as usize
    }
}

static VMIDS: Global<usize> = Global::new(0);

macro_rules! csr_read {
    ($csr:literal) => {{
        let v: u64;
        unsafe { asm!(concat!("csrr {}, ", $csr), out(reg) v, options(nostack)) };
        v
    }};
}

macro_rules! csr_write {
    ($csr:literal, $v:expr) => {{
        let v: u64 = $v;
        unsafe { asm!(concat!("csrw ", $csr, ", {}"), in(reg) v, options(nostack)) };
    }};
}

pub fn probe(params: &BootParams) -> Option<&'static str> {
    let fdt = unsafe { Fdt::from_ptr(crate::mem::phys_to_virt(params.fdt?) as *const u8) }?;
    if !super::all_harts_have(&fdt, "h") {
        return None;
    }
    csr_write!("0x680", 0x3fff << 44);
    let bits = (csr_read!("0x680") >> 44) & 0x3fff;
    csr_write!("0x680", 0);
    *VMIDS.get() = (bits + 1) as usize;
    csr_write!("0x602", 0);
    csr_write!("0x603", 0);
    csr_write!("0x606", 0);
    Some("riscv h-extension, vs-mode guests, g-stage sv39x4")
}

pub fn vmids() -> usize {
    match *VMIDS.get() {
        n if n < 2 => crate::virt::MAX_SPACES,
        n => n,
    }
}

pub fn space_root(pa: usize) -> usize {
    pa
}

pub fn init_space(_pa: usize) {}

pub fn init_state(s: &mut State, _pa: usize) {
    s.gpr = [0; 32];
    s.pc = 0;
    s.vs = [0; VS_CSRS];
    s.vs[0] = VSSTATUS_RESET;
}

pub fn reg(s: &State, i: usize) -> Option<u64> {
    match i {
        0..32 => Some(s.gpr[i]),
        vcpu::REG_PC => Some(s.pc),
        vcpu::REG_FLAGS => Some(s.vs[0]),
        _ => None,
    }
}

pub fn set_reg(s: &mut State, i: usize, v: u64) -> bool {
    match i {
        0 => {}
        1..32 => s.gpr[i] = v,
        vcpu::REG_PC => s.pc = v,
        vcpu::REG_FLAGS => s.vs[0] = v,
        _ => return false,
    }
    true
}

fn load_vs(vs: &[u64; VS_CSRS]) {
    csr_write!("0x200", vs[0]);
    csr_write!("0x204", vs[1]);
    csr_write!("0x205", vs[2]);
    csr_write!("0x240", vs[3]);
    csr_write!("0x241", vs[4]);
    csr_write!("0x242", vs[5]);
    csr_write!("0x243", vs[6]);
    csr_write!("0x280", vs[7]);
}

fn save_vs(vs: &mut [u64; VS_CSRS]) {
    vs[0] = csr_read!("0x200");
    vs[1] = csr_read!("0x204");
    vs[2] = csr_read!("0x205");
    vs[3] = csr_read!("0x240");
    vs[4] = csr_read!("0x241");
    vs[5] = csr_read!("0x242");
    vs[6] = csr_read!("0x243");
    vs[7] = csr_read!("0x280");
}

pub fn run(s: &mut State, _pa: usize, root: usize, vmid: usize, fresh: bool) -> Exit {
    let tagged = *VMIDS.get() >= 2;
    let tag = if tagged { vmid as u64 } else { 0 };
    let hstatus = csr_read!("0x600");
    let sstatus = csr_read!("sstatus");
    let sepc = csr_read!("sepc");
    csr_write!("0x680", HGATP_SV39X4 | tag << 44 | (root >> 12) as u64);
    if fresh || !tagged {
        unsafe { asm!(".insn r 0x73, 0, 0x31, x0, x0, {}", in(reg) tag, options(nostack)) };
    }
    load_vs(&s.vs);
    csr_write!("0x645", 0);
    csr_write!(
        "0x600",
        (hstatus | HSTATUS_SPV | HSTATUS_SPVP | HSTATUS_VTW) & !(1 << 22)
    );
    csr_write!(
        "sstatus",
        (sstatus | SSTATUS_SPP) & !(SSTATUS_SPIE | SSTATUS_FS | SSTATUS_VS)
    );
    csr_write!("sepc", s.pc);
    unsafe { riscv_guest_run(s) };
    let cause = csr_read!("scause");
    let stval = csr_read!("stval");
    let htval = csr_read!("0x643");
    s.pc = csr_read!("sepc");
    save_vs(&mut s.vs);
    csr_write!("0x680", 0);
    csr_write!("0x600", hstatus);
    csr_write!("sstatus", sstatus);
    csr_write!("sepc", sepc);
    let gpa = ((htval << 2) | (stval & 3)) as usize;
    let pc = s.pc as usize;
    match cause {
        c if c & CAUSE_INTERRUPT != 0 => Exit {
            reason: vcpu::EXIT_INTERRUPT,
            a: (c & !CAUSE_INTERRUPT) as usize,
            b: 0,
            c: pc,
        },
        CAUSE_VS_ECALL => {
            s.pc += 4;
            Exit {
                reason: vcpu::EXIT_HYPERCALL,
                a: s.gpr[10] as usize,
                b: s.gpr[11] as usize,
                c: pc,
            }
        }
        CAUSE_FETCH_GUEST_PAGE_FAULT | CAUSE_LOAD_GUEST_PAGE_FAULT | CAUSE_STORE_GUEST_PAGE_FAULT => Exit {
            reason: vcpu::EXIT_GUEST_FAULT,
            a: gpa,
            b: match cause {
                CAUSE_FETCH_GUEST_PAGE_FAULT => vcpu::FAULT_EXEC,
                CAUSE_LOAD_GUEST_PAGE_FAULT => vcpu::FAULT_READ,
                _ => vcpu::FAULT_WRITE,
            },
            c: pc,
        },
        c => Exit {
            reason: vcpu::EXIT_UNHANDLED,
            a: c as usize,
            b: stval as usize,
            c: pc,
        },
    }
}
