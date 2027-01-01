use core::sync::atomic::{AtomicUsize, Ordering};

use microhx_sys::abi::CPtr;

const DELIVERING: usize = 1 << (usize::BITS - 1);
const RECHECK: usize = 1 << (usize::BITS - 2);
const DEPTH: usize = !(DELIVERING | RECHECK);

static MAIN: AtomicUsize = AtomicUsize::new(0);
static STATE: AtomicUsize = AtomicUsize::new(0);
static DEFERRED: AtomicUsize = AtomicUsize::new(0);

#[thread_local]
static OWN: AtomicUsize = AtomicUsize::new(0);

pub fn main_state() -> &'static AtomicUsize {
    &STATE
}

pub fn calling_thread_state() -> &'static AtomicUsize {
    let own = &raw const OWN;
    match on_main_thread() {
        true => &STATE,
        false => unsafe { &*own },
    }
}

pub(crate) fn set_main(tcb: CPtr) {
    MAIN.store(tcb, Ordering::Release);
}

pub(crate) fn become_only(tcb: CPtr) {
    match on_main_thread() {
        true => STATE.fetch_and(DEPTH, Ordering::AcqRel),
        false => STATE.swap(0, Ordering::AcqRel),
    };
    OWN.fetch_and(DEPTH, Ordering::AcqRel);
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
    counter: Option<&'static AtomicUsize>,
}

pub fn defer() -> Deferral {
    if main_tcb() == 0 {
        return Deferral { counter: None };
    }
    let counter = calling_thread_state();
    loop {
        let state = counter.load(Ordering::Acquire);
        if state & DELIVERING != 0 {
            microhx_sys::yield_now();
            continue;
        }
        if counter
            .compare_exchange_weak(state, state + 1, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            return Deferral { counter: Some(counter) };
        }
    }
}

impl Drop for Deferral {
    fn drop(&mut self) {
        let Some(counter) = self.counter else {
            return;
        };
        loop {
            let state = counter.load(Ordering::Acquire);
            let left = state - 1;
            let recheck = left & DEPTH == 0 && left & RECHECK != 0;
            let next = if recheck { left & !RECHECK } else { left };
            if counter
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

pub fn begin_interrupt(counter: &AtomicUsize) -> bool {
    loop {
        let state = counter.load(Ordering::Acquire);
        let (next, free) = match state & DEPTH {
            0 => (state | DELIVERING, true),
            _ => (state | RECHECK, false),
        };
        if counter
            .compare_exchange_weak(state, next, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            return free;
        }
    }
}

pub fn end_interrupt(counter: &AtomicUsize) {
    counter.fetch_and(!DELIVERING, Ordering::Release);
}
