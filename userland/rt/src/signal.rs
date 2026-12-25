use core::sync::atomic::{AtomicUsize, Ordering};

use microhx_sys::abi::CPtr;

const DELIVERING: usize = 1 << (usize::BITS - 1);
const RECHECK: usize = 1 << (usize::BITS - 2);
const DEPTH: usize = !(DELIVERING | RECHECK);

static MAIN: AtomicUsize = AtomicUsize::new(0);
static STATE: AtomicUsize = AtomicUsize::new(0);
static DEFERRED: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn set_main(tcb: CPtr) {
    MAIN.store(tcb, Ordering::Release);
}

pub(crate) fn become_only(tcb: CPtr) {
    match on_main_thread() {
        true => STATE.fetch_and(DEPTH, Ordering::AcqRel),
        false => STATE.swap(0, Ordering::AcqRel),
    };
    set_main(tcb);
}

pub fn main_tcb() -> CPtr {
    MAIN.load(Ordering::Acquire)
}

pub fn on_main_thread() -> bool {
    let main = main_tcb();
    main != 0 && crate::thread::current_tcb() == main
}

pub fn set_deferred_handler(handler: fn()) {
    DEFERRED.store(handler as usize, Ordering::Release);
}

fn run_deferred() {
    let handler = DEFERRED.load(Ordering::Acquire);
    if handler != 0 {
        let handler: fn() = unsafe { core::mem::transmute::<usize, fn()>(handler) };
        handler();
    }
}

pub struct Deferral {
    active: bool,
}

pub fn defer() -> Deferral {
    if !on_main_thread() {
        return Deferral { active: false };
    }
    loop {
        let state = STATE.load(Ordering::Acquire);
        if state & DELIVERING != 0 {
            microhx_sys::yield_now();
            continue;
        }
        if STATE
            .compare_exchange_weak(state, state + 1, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            return Deferral { active: true };
        }
    }
}

impl Drop for Deferral {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        loop {
            let state = STATE.load(Ordering::Acquire);
            let left = state - 1;
            let recheck = left & DEPTH == 0 && left & RECHECK != 0;
            let next = if recheck { left & !RECHECK } else { left };
            if STATE
                .compare_exchange_weak(state, next, Ordering::Release, Ordering::Relaxed)
                .is_ok()
            {
                if recheck {
                    run_deferred();
                }
                return;
            }
        }
    }
}

pub fn begin_interrupt() -> bool {
    loop {
        let state = STATE.load(Ordering::Acquire);
        let (next, free) = match state & DEPTH {
            0 => (state | DELIVERING, true),
            _ => (state | RECHECK, false),
        };
        if STATE
            .compare_exchange_weak(state, next, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            return free;
        }
    }
}

pub fn end_interrupt() {
    STATE.fetch_and(!DELIVERING, Ordering::Release);
}
