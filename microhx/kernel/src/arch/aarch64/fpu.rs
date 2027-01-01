use core::arch::asm;

use super::UserContext;
use crate::sync::Global;

const CPACR_FPEN: usize = 3 << 20;
const CPACR_ZEN_EL1: usize = 1 << 16;
const CPACR_ZEN_EL0: usize = 1 << 17;
const ZCR_LEN_512: usize = 3;

#[repr(C, align(16))]
pub struct FpuState {
    q: [u128; 32],
    fpsr: u32,
    fpcr: u32,
}

unsafe extern "C" {
    fn aarch64_fpu_save(s: *mut FpuState);
    fn aarch64_fpu_restore(s: *const FpuState);
    fn aarch64_sve_vl() -> usize;
    fn aarch64_sve_save(area: *mut u8);
    fn aarch64_sve_restore(area: *const u8);
    fn aarch64_sve_zero_predicates();
}

static OPEN: Global<[bool; crate::smp::MAX_CPUS]> = Global::new([true; crate::smp::MAX_CPUS]);
static VOPEN: Global<[bool; crate::smp::MAX_CPUS]> = Global::new([false; crate::smp::MAX_CPUS]);
static VL: Global<usize> = Global::new(0);

fn has_sve() -> bool {
    let pfr0: usize;
    unsafe { asm!("mrs {}, id_aa64pfr0_el1", out(reg) pfr0, options(nostack, nomem)) };
    (pfr0 >> 32) & 0xf != 0
}

fn cpacr(set: usize, clear: usize) {
    let mut v: usize;
    unsafe {
        asm!("mrs {}, cpacr_el1", out(reg) v, options(nostack, nomem));
        v = (v | set) & !clear;
        asm!("msr cpacr_el1, {}", "isb", in(reg) v, options(nostack));
    }
}

pub const fn traps_every_access() -> bool {
    true
}

pub const fn leaks_lazy_state() -> bool {
    false
}

pub fn init() {
    OPEN.get()[crate::smp::cpu_id()] = true;
    VOPEN.get()[crate::smp::cpu_id()] = false;
    if has_sve() {
        cpacr(CPACR_ZEN_EL1 | CPACR_FPEN, CPACR_ZEN_EL0);
        unsafe { asm!("msr s3_0_c1_c2_0, {}", "isb", in(reg) ZCR_LEN_512, options(nostack)) };
        let vl = unsafe { aarch64_sve_vl() };
        let global = VL.get();
        *global = if *global == 0 { vl } else { (*global).min(vl) };
    }
    set_access_hw(false);
}

pub fn describe() -> &'static str {
    if *VL.get() != 0 { "neon, sve" } else { "neon" }
}

fn set_access_hw(on: bool) {
    let open = &mut OPEN.get()[crate::smp::cpu_id()];
    if *open == on {
        return;
    }
    if on {
        cpacr(CPACR_FPEN, 0);
    } else {
        cpacr(0, CPACR_FPEN);
    }
    *open = on;
}

pub fn set_access(_ctx: &mut UserContext, on: bool) {
    set_access_hw(on);
}

pub fn vector_bytes() -> usize {
    let vl = *VL.get();
    32 * vl + 17 * vl / 8
}

pub fn vector_length() -> usize {
    *VL.get()
}

pub fn set_vector_access(_ctx: &mut UserContext, on: bool) {
    if *VL.get() == 0 {
        return;
    }
    let open = &mut VOPEN.get()[crate::smp::cpu_id()];
    if *open == on {
        return;
    }
    if on {
        cpacr(CPACR_ZEN_EL0, 0);
    } else {
        cpacr(0, CPACR_ZEN_EL0);
    }
    *open = on;
}

pub fn vector_needs_save(_ctx: &UserContext) -> bool {
    true
}

pub fn vector_save(area: *mut u8) {
    unsafe { aarch64_sve_save(area) }
}

pub fn vector_restore(area: *mut u8) {
    unsafe { aarch64_sve_restore(area) }
}

pub fn vector_init(fpu: &mut FpuState) {
    save(fpu);
    restore(fpu);
    unsafe { aarch64_sve_zero_predicates() }
}

pub fn open_kernel() {
    set_access_hw(true);
}

pub fn needs_save(_ctx: &UserContext) -> bool {
    true
}

pub fn reset(s: &mut FpuState) {
    s.q = [0; 32];
    s.fpsr = 0;
    s.fpcr = 0;
}

pub fn save(s: &mut FpuState) {
    unsafe { aarch64_fpu_save(s) }
}

pub fn restore(s: &FpuState) {
    unsafe { aarch64_fpu_restore(s) }
}
