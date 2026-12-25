use core::arch::asm;
use core::ffi::c_int;

#[cfg(target_arch = "x86_64")]
mod hw {
    use super::asm;

    pub const INVALID: u32 = 0x01;
    pub const DIVBYZERO: u32 = 0x04;
    pub const OVERFLOW: u32 = 0x08;
    pub const UNDERFLOW: u32 = 0x10;
    pub const INEXACT: u32 = 0x20;
    pub const ALL: u32 = INVALID | 0x02 | DIVBYZERO | OVERFLOW | UNDERFLOW | INEXACT;
    pub const ROUNDINGS: [u32; 4] = [0, 0x400, 0x800, 0xc00];
    const ROUNDING_MASK: u32 = 0xc00;
    const SSE_ROUNDING_SHIFT: u32 = 3;
    const X87_STATUS: usize = 1;
    const X87_WORDS: usize = 7;
    const DEFAULT_CONTROL: u32 = 0x037f;
    const DEFAULT_TAG: u32 = 0xffff;
    const DEFAULT_MXCSR: u32 = 0x1f80;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Env {
        x87: [u32; X87_WORDS],
        mxcsr: u32,
    }

    pub const DEFAULT: Env = Env {
        x87: [DEFAULT_CONTROL, 0, DEFAULT_TAG, 0, 0, 0, 0],
        mxcsr: DEFAULT_MXCSR,
    };

    const TRAP_SHIFT: u32 = 7;

    pub fn traps() -> u32 {
        !(mxcsr() >> TRAP_SHIFT) & ALL
    }

    pub fn set_traps(excepts: u32) {
        let mut control = 0u16;
        unsafe { asm!("fnstcw [{}]", in(reg) &raw mut control, options(nostack)) };
        control = control & !(ALL as u16) | (ALL & !excepts) as u16;
        unsafe { asm!("fnclex", "fldcw [{}]", in(reg) &raw const control, options(nostack)) };
        set_mxcsr(mxcsr() & !(ALL << TRAP_SHIFT) & !excepts | (ALL & !excepts) << TRAP_SHIFT);
    }

    fn mxcsr() -> u32 {
        let mut value = 0u32;
        unsafe { asm!("stmxcsr [{}]", in(reg) &raw mut value, options(nostack)) };
        value
    }

    fn set_mxcsr(value: u32) {
        unsafe { asm!("ldmxcsr [{}]", in(reg) &raw const value, options(nostack)) };
    }

    fn x87_status() -> u32 {
        let status: u16;
        unsafe { asm!("fnstsw ax", out("ax") status, options(nomem, nostack)) };
        u32::from(status)
    }

    pub fn save() -> Env {
        let mut env = DEFAULT;
        unsafe { asm!("fnstenv [{0}]", "fldenv [{0}]", in(reg) env.x87.as_mut_ptr(), options(nostack)) };
        env.mxcsr = mxcsr();
        env
    }

    pub fn restore(env: &Env) {
        let mut writable = env.x87;
        unsafe { asm!("fldenv [{}]", in(reg) writable.as_mut_ptr(), options(nostack)) };
        set_mxcsr(env.mxcsr);
    }

    pub fn flags() -> u32 {
        (x87_status() | mxcsr()) & ALL
    }

    pub fn clear(excepts: u32) {
        let mut env = save();
        env.x87[X87_STATUS] &= !excepts;
        env.mxcsr &= !excepts;
        restore(&env);
    }

    pub fn raise(excepts: u32) {
        set_mxcsr(mxcsr() | excepts);
    }

    pub fn rounding() -> u32 {
        let mut control = 0u16;
        unsafe { asm!("fnstcw [{}]", in(reg) &raw mut control, options(nostack)) };
        u32::from(control) & ROUNDING_MASK
    }

    pub fn set_rounding(mode: u32) {
        let mut control = 0u16;
        unsafe { asm!("fnstcw [{}]", in(reg) &raw mut control, options(nostack)) };
        control = (control & !(ROUNDING_MASK as u16)) | mode as u16;
        unsafe { asm!("fldcw [{}]", in(reg) &raw const control, options(nostack)) };
        let sse_mask = ROUNDING_MASK << SSE_ROUNDING_SHIFT;
        set_mxcsr((mxcsr() & !sse_mask) | mode << SSE_ROUNDING_SHIFT);
    }
}

#[cfg(target_arch = "aarch64")]
mod hw {
    use super::asm;

    pub const INVALID: u32 = 0x01;
    pub const DIVBYZERO: u32 = 0x02;
    pub const OVERFLOW: u32 = 0x04;
    pub const UNDERFLOW: u32 = 0x08;
    pub const INEXACT: u32 = 0x10;
    pub const ALL: u32 = INVALID | DIVBYZERO | OVERFLOW | UNDERFLOW | INEXACT;
    pub const ROUNDINGS: [u32; 4] = [0, 0x80_0000, 0x40_0000, 0xc0_0000];
    const ROUNDING_MASK: u64 = 0xc0_0000;
    const CONTROL_SHIFT: u32 = 32;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Env {
        state: u64,
    }

    pub const DEFAULT: Env = Env { state: 0 };

    const TRAP_SHIFT: u32 = 8;

    pub fn traps() -> u32 {
        (control() >> TRAP_SHIFT) as u32 & ALL
    }

    pub fn set_traps(excepts: u32) {
        let unmasked = u64::from(excepts) << TRAP_SHIFT;
        set_control(control() & !(u64::from(ALL) << TRAP_SHIFT) | unmasked);
    }

    fn control() -> u64 {
        let value: u64;
        unsafe { asm!("mrs {}, fpcr", out(reg) value, options(nomem, nostack)) };
        value
    }

    fn set_control(value: u64) {
        unsafe { asm!("msr fpcr, {}", in(reg) value, options(nomem, nostack)) };
    }

    fn status() -> u64 {
        let value: u64;
        unsafe { asm!("mrs {}, fpsr", out(reg) value, options(nomem, nostack)) };
        value
    }

    fn set_status(value: u64) {
        unsafe { asm!("msr fpsr, {}", in(reg) value, options(nomem, nostack)) };
    }

    pub fn save() -> Env {
        Env {
            state: control() << CONTROL_SHIFT | (status() & 0xffff_ffff),
        }
    }

    pub fn restore(env: &Env) {
        set_control(env.state >> CONTROL_SHIFT);
        set_status(env.state & 0xffff_ffff);
    }

    pub fn flags() -> u32 {
        status() as u32 & ALL
    }

    pub fn clear(excepts: u32) {
        set_status(status() & !u64::from(excepts));
    }

    pub fn raise(excepts: u32) {
        set_status(status() | u64::from(excepts));
    }

    pub fn rounding() -> u32 {
        (control() & ROUNDING_MASK) as u32
    }

    pub fn set_rounding(mode: u32) {
        set_control((control() & !ROUNDING_MASK) | u64::from(mode));
    }
}

#[cfg(target_arch = "riscv64")]
mod hw {
    use super::asm;

    pub const INEXACT: u32 = 0x01;
    pub const UNDERFLOW: u32 = 0x02;
    pub const OVERFLOW: u32 = 0x04;
    pub const DIVBYZERO: u32 = 0x08;
    pub const INVALID: u32 = 0x10;
    pub const ALL: u32 = INVALID | DIVBYZERO | OVERFLOW | UNDERFLOW | INEXACT;
    pub const ROUNDINGS: [u32; 4] = [0, 2, 3, 1];

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Env {
        fcsr: u64,
    }

    pub const DEFAULT: Env = Env { fcsr: 0 };

    pub fn traps() -> u32 {
        0
    }

    pub fn set_traps(_: u32) {}

    pub fn save() -> Env {
        let fcsr: u64;
        unsafe { asm!("frcsr {}", out(reg) fcsr, options(nomem, nostack)) };
        Env { fcsr }
    }

    pub fn restore(env: &Env) {
        unsafe { asm!("fscsr {}", in(reg) env.fcsr, options(nomem, nostack)) };
    }

    pub fn flags() -> u32 {
        let value: u64;
        unsafe { asm!("frflags {}", out(reg) value, options(nomem, nostack)) };
        value as u32 & ALL
    }

    pub fn clear(excepts: u32) {
        unsafe { asm!("csrc fflags, {}", in(reg) u64::from(excepts), options(nomem, nostack)) };
    }

    pub fn raise(excepts: u32) {
        unsafe { asm!("csrs fflags, {}", in(reg) u64::from(excepts), options(nomem, nostack)) };
    }

    pub fn rounding() -> u32 {
        let value: u64;
        unsafe { asm!("frrm {}", out(reg) value, options(nomem, nostack)) };
        value as u32
    }

    pub fn set_rounding(mode: u32) {
        unsafe { asm!("fsrm {}", in(reg) u64::from(mode), options(nomem, nostack)) };
    }
}

pub use hw::Env;

pub const FE_INVALID: c_int = hw::INVALID as c_int;
pub const FE_DIVBYZERO: c_int = hw::DIVBYZERO as c_int;
pub const FE_OVERFLOW: c_int = hw::OVERFLOW as c_int;
pub const FE_UNDERFLOW: c_int = hw::UNDERFLOW as c_int;
pub const FE_INEXACT: c_int = hw::INEXACT as c_int;
pub const FE_ALL_EXCEPT: c_int = hw::ALL as c_int;
pub const FE_TONEAREST: c_int = hw::ROUNDINGS[0] as c_int;
pub const FE_DOWNWARD: c_int = hw::ROUNDINGS[1] as c_int;
pub const FE_UPWARD: c_int = hw::ROUNDINGS[2] as c_int;
pub const FE_TOWARDZERO: c_int = hw::ROUNDINGS[3] as c_int;

#[unsafe(no_mangle)]
pub static __fe_dfl_env: Env = hw::DEFAULT;

fn change_traps(wanted: u32) -> bool {
    if hw::traps() != wanted {
        hw::set_traps(wanted);
    }
    hw::traps() == wanted
}

fn trapping(excepts: c_int, change: impl FnOnce(u32, u32) -> u32) -> c_int {
    let Some(excepts) = exceptions(excepts) else {
        return -1;
    };
    let before = hw::traps();
    match change_traps(change(before, excepts)) {
        true => before as c_int,
        false => {
            hw::set_traps(before);
            -1
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn feenableexcept(excepts: c_int) -> c_int {
    trapping(excepts, |before, excepts| before | excepts)
}

#[unsafe(no_mangle)]
pub extern "C" fn fedisableexcept(excepts: c_int) -> c_int {
    trapping(excepts, |before, excepts| before & !excepts)
}

#[unsafe(no_mangle)]
pub extern "C" fn fegetexcept() -> c_int {
    hw::traps() as c_int
}

fn exceptions(excepts: c_int) -> Option<u32> {
    u32::try_from(excepts).ok().filter(|&e| e & !hw::ALL == 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn feclearexcept(excepts: c_int) -> c_int {
    match exceptions(excepts) {
        Some(e) => {
            hw::clear(e);
            0
        }
        None => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn feraiseexcept(excepts: c_int) -> c_int {
    match exceptions(excepts) {
        Some(e) => {
            hw::raise(e);
            0
        }
        None => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn fetestexcept(excepts: c_int) -> c_int {
    (hw::flags() & excepts as u32) as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fegetexceptflag(out: *mut u16, excepts: c_int) -> c_int {
    match (exceptions(excepts), out.is_null()) {
        (Some(e), false) => {
            unsafe { out.write((hw::flags() & e) as u16) };
            0
        }
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fesetexceptflag(flags: *const u16, excepts: c_int) -> c_int {
    match (exceptions(excepts), flags.is_null()) {
        (Some(e), false) => {
            let wanted = u32::from(unsafe { flags.read() }) & e;
            hw::clear(e & !wanted);
            hw::raise(wanted);
            0
        }
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn fegetround() -> c_int {
    hw::rounding() as c_int
}

#[unsafe(no_mangle)]
pub extern "C" fn fesetround(mode: c_int) -> c_int {
    match hw::ROUNDINGS.iter().find(|&&r| r as c_int == mode) {
        Some(&r) => {
            hw::set_rounding(r);
            0
        }
        None => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fegetenv(out: *mut Env) -> c_int {
    match unsafe { out.as_mut() } {
        Some(slot) => {
            *slot = hw::save();
            0
        }
        None => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fesetenv(env: *const Env) -> c_int {
    match unsafe { env.as_ref() } {
        Some(env) => {
            hw::restore(env);
            0
        }
        None => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn feholdexcept(out: *mut Env) -> c_int {
    match unsafe { out.as_mut() } {
        Some(slot) => {
            *slot = hw::save();
            hw::clear(hw::ALL);
            change_traps(0);
            0
        }
        None => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn feupdateenv(env: *const Env) -> c_int {
    let Some(env) = (unsafe { env.as_ref() }) else {
        return -1;
    };
    let raised = hw::flags();
    hw::restore(env);
    hw::raise(raised);
    0
}
