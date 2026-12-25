use crate::sync::Global;

pub struct Preempted;

const CHECK_EVERY: usize = 16;
const LOOKS_PER_SECOND: u64 = 40_000;

struct State {
    work: usize,
    next_look: u64,
    restart: bool,
}

static STATE: Global<State> = Global::new(State {
    work: 0,
    next_look: 0,
    restart: false,
});

pub fn point() -> Result<(), Preempted> {
    let s = STATE.get();
    s.work += 1;
    if s.work < CHECK_EVERY {
        return Ok(());
    }
    s.work = 0;
    if crate::time::now() < s.next_look {
        return Ok(());
    }
    let pending = crate::arch::irq::pending();
    s.next_look = crate::time::now() + crate::time::frequency() / LOOKS_PER_SECOND;
    if !pending {
        return Ok(());
    }
    s.restart = true;
    crate::trace::record(crate::trace::Kind::Preempt, 0);
    Err(Preempted)
}

pub fn take_restart() -> bool {
    core::mem::take(&mut STATE.get().restart)
}
