use core::arch::asm;

use super::UserContext;
use crate::sync::Global;

pub const SSTATUS_FS: usize = 3 << 13;
pub const SSTATUS_VS: usize = 3 << 9;
const VS_CLEAN: usize = 2 << 9;
const VS_DIRTY: usize = 3 << 9;
const VECTOR_CSRS: usize = 32;
const FS_CLEAN: usize = 2 << 13;
const FS_DIRTY: usize = 3 << 13;

#[repr(C)]
pub struct FpuState {
    f: [u64; 32],
    fcsr: u64,
}

unsafe extern "C" {
    fn riscv_fpu_save(s: *mut FpuState);
    fn riscv_fpu_restore(s: *const FpuState);
    fn riscv_vector_save(area: *mut u8);
    fn riscv_vector_restore(area: *const u8);
    fn riscv_vector_zero();
}

static VLENB: Global<usize> = Global::new(0);

pub const fn traps_every_access() -> bool {
    true
}

pub const fn leaks_lazy_state() -> bool {
    false
}

pub fn init() {}

pub fn enable_vector() {
    let vlenb: usize;
    unsafe {
        asm!("csrs sstatus, {}", in(reg) VS_CLEAN, options(nostack, nomem));
        asm!("csrr {}, 0xc22", out(reg) vlenb, options(nostack, nomem));
    }
    *VLENB.get() = vlenb;
}

pub fn describe() -> &'static str {
    if *VLENB.get() != 0 { "f/d, v" } else { "f/d" }
}

pub fn vector_bytes() -> usize {
    match *VLENB.get() {
        0 => 0,
        b => VECTOR_CSRS + 32 * b,
    }
}

pub fn vector_length() -> usize {
    *VLENB.get()
}

pub fn set_vector_access(ctx: &mut UserContext, on: bool) {
    if !on {
        ctx.sstatus &= !SSTATUS_VS;
    } else if ctx.sstatus & SSTATUS_VS == 0 {
        ctx.sstatus |= VS_CLEAN;
    }
}

pub fn vector_needs_save(ctx: &UserContext) -> bool {
    ctx.sstatus & SSTATUS_VS == VS_DIRTY
}

pub fn vector_open(ctx: &UserContext) -> bool {
    ctx.sstatus & SSTATUS_VS != 0
}

fn open_vector_kernel() {
    unsafe { asm!("csrs sstatus, {}", in(reg) VS_CLEAN, options(nostack, nomem)) };
}

pub fn vector_save(area: *mut u8) {
    open_vector_kernel();
    unsafe { riscv_vector_save(area) }
}

pub fn vector_restore(area: *mut u8) {
    open_vector_kernel();
    unsafe { riscv_vector_restore(area) }
}

pub fn vector_init(_fpu: &mut FpuState) {
    open_vector_kernel();
    unsafe { riscv_vector_zero() }
}

pub fn set_access(ctx: &mut UserContext, on: bool) {
    if !on {
        ctx.sstatus &= !SSTATUS_FS;
    } else if ctx.sstatus & SSTATUS_FS == 0 {
        ctx.sstatus |= FS_CLEAN;
    }
}

pub fn open_kernel() {
    unsafe { asm!("csrs sstatus, {}", in(reg) FS_CLEAN, options(nostack, nomem)) };
}

pub fn needs_save(ctx: &UserContext) -> bool {
    ctx.sstatus & SSTATUS_FS == FS_DIRTY
}

pub fn is_open(ctx: &UserContext) -> bool {
    ctx.sstatus & SSTATUS_FS != 0
}

pub fn reset(s: &mut FpuState) {
    s.f = [0; 32];
    s.fcsr = 0;
}

pub fn save(s: &mut FpuState) {
    unsafe { riscv_fpu_save(s) }
}

pub fn restore(s: &FpuState) {
    unsafe { riscv_fpu_restore(s) }
}
