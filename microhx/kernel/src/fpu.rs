use core::ptr::null_mut;

use microhx_abi::trace::{COUNTER_FPU_EAGER, COUNTER_FPU_TRAPS};

use crate::arch::fpu as hw;
use crate::object::tcb::Tcb;
use crate::smp::{self, MAX_CPUS};
use crate::sync::Global;

pub const NO_CPU: usize = usize::MAX;
const EAGER_AFTER: u8 = 4;
const DROP_AFTER: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Adaptive,
    Lazy,
    Eager,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Adaptive => "adaptive",
            Mode::Lazy => "lazy",
            Mode::Eager => "eager",
        }
    }
}

struct Local {
    owner: *mut Tcb,
    since_trap: usize,
}

static LOCAL: Global<[Local; MAX_CPUS]> = Global::new(
    [const {
        Local {
            owner: null_mut(),
            since_trap: 0,
        }
    }; MAX_CPUS],
);
static MODE: Global<Mode> = Global::new(Mode::Adaptive);

fn local() -> &'static mut Local {
    &mut LOCAL.get()[smp::cpu_id()]
}

pub fn configure(cmdline: &str) {
    if !hw::traps_every_access() || hw::leaks_lazy_state() {
        *MODE.get() = Mode::Eager;
    }
    for arg in cmdline.split_ascii_whitespace() {
        match arg.split_once('=') {
            Some(("fpu", "adaptive")) => *MODE.get() = Mode::Adaptive,
            Some(("fpu", "lazy")) => *MODE.get() = Mode::Lazy,
            Some(("fpu", "eager")) => *MODE.get() = Mode::Eager,
            Some(("fpu", v)) => crate::kwarn!("cmdline: unknown fpu mode '{v}'"),
            _ => {}
        }
    }
}

pub fn mode() -> Mode {
    *MODE.get()
}

pub fn init() {
    hw::init();
}

fn wants_eager(t: &Tcb) -> bool {
    match mode() {
        Mode::Adaptive => t.fpu_streak >= EAGER_AFTER,
        Mode::Lazy => false,
        Mode::Eager => true,
    }
}

pub fn prepare(t: &mut Tcb) {
    if mode() == Mode::Adaptive && local().since_trap >= DROP_AFTER {
        if let Some(prev) = unsafe { local().owner.as_mut() } {
            prev.fpu_streak = if prev.fpu_streak >= EAGER_AFTER {
                EAGER_AFTER - 1
            } else {
                0
            };
            release_local();
        }
        local().since_trap = 0;
    }
    if !core::ptr::eq(local().owner, t) && wants_eager(t) {
        take(t);
        crate::trace::bump(COUNTER_FPU_EAGER);
    }
    let l = local();
    l.since_trap = l.since_trap.saturating_add(1);
    let owned = core::ptr::eq(l.owner, t);
    if !owned && (hw::needs_save(&t.ctx) || hw::vector_needs_save(&t.ctx)) {
        t.fpu_dirty = true;
    }
    hw::set_access(&mut t.ctx, owned);
    hw::set_vector_access(&mut t.ctx, owned && t.vector_on);
}

fn vector_area(t: &Tcb) -> Option<*mut u8> {
    let cap = t.vector.cap;
    (!cap.is_null()).then(|| crate::mem::phys_ptr::<u8>(cap.ptr()))
}

fn save_owner(slot: &mut *mut Tcb) {
    if let Some(prev) = unsafe { slot.as_mut() } {
        if prev.fpu_dirty || hw::needs_save(&prev.ctx) {
            hw::save(&mut prev.fpu);
        }
        if prev.vector_on {
            match vector_area(prev) {
                Some(p) if prev.fpu_dirty || hw::vector_needs_save(&prev.ctx) => hw::vector_save(p),
                Some(_) => {}
                None => prev.vector_on = false,
            }
        }
        prev.fpu_dirty = false;
        prev.fpu_cpu = NO_CPU;
    }
    *slot = null_mut();
}

fn take(t: &mut Tcb) {
    let me = smp::cpu_id();
    if t.fpu_cpu != NO_CPU && t.fpu_cpu != me {
        smp::release_fpu(t.fpu_cpu);
    }
    hw::open_kernel();
    let l = local();
    save_owner(&mut l.owner);
    hw::restore(&t.fpu);
    if t.vector_on {
        match vector_area(t) {
            Some(p) => hw::vector_restore(p),
            None => t.vector_on = false,
        }
    }
    l.owner = t;
    t.fpu_cpu = me;
}

pub fn claim(t: &mut Tcb) -> bool {
    if core::ptr::eq(local().owner, t) {
        return false;
    }
    take(t);
    t.fpu_streak = t.fpu_streak.saturating_add(1);
    local().since_trap = 0;
    crate::trace::bump(COUNTER_FPU_TRAPS);
    true
}

pub fn vector_trap(t: &mut Tcb) -> bool {
    if hw::vector_bytes() == 0 || t.vector.cap.is_null() {
        return false;
    }
    let owned = core::ptr::eq(local().owner, t);
    if owned && t.vector_on {
        return false;
    }
    if !owned {
        take(t);
    }
    if !t.vector_on {
        hw::open_kernel();
        hw::vector_init(&mut t.fpu);
        t.vector_on = true;
    }
    true
}

pub fn drop_vector(t: &mut Tcb) {
    if t.vector_on && t.fpu_cpu != NO_CPU {
        if t.fpu_cpu == smp::cpu_id() {
            release_local();
        } else {
            smp::release_fpu(t.fpu_cpu);
        }
    }
    t.vector_on = false;
    crate::cap::cte::delete(&mut t.vector);
}

pub fn release_local() {
    let l = local();
    if !l.owner.is_null() {
        hw::open_kernel();
        save_owner(&mut l.owner);
    }
}

pub fn forget(t: &mut Tcb) {
    if t.fpu_cpu < MAX_CPUS {
        LOCAL.get()[t.fpu_cpu].owner = null_mut();
    }
    t.fpu_cpu = NO_CPU;
}
