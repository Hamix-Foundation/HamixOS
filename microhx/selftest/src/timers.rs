use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use microhx_sys::abi::bootinfo::SLOT_CNODE;
use microhx_sys::abi::object::MIN_TIMER_PERIOD_US;
use microhx_sys::abi::{Error, ObjectType, Rights};
use microhx_sys::invoke::*;
use microhx_sys::{counter, println};

use super::{Env, spawn_on};

const BADGE: usize = 0x10;
const PERIODS: u64 = 5;
const PENDING: usize = 0;
const ARM_FAILED: usize = 1;
const FIRED: usize = 2;
const FIRED_EARLY: usize = 3;
const HEAP_TIMERS: usize = 64;
const HEAP_SHUFFLE: usize = 37;
const HEAP_SPAN_MS: u64 = 20;
const HEAP_SLACK_MS: u64 = 3;
const HEAP_LEAD_MS: u64 = 20;
const MISSED_MS: u64 = 5;
const FLOOD_TIMERS: usize = 1024;
const FLOOD_LEAD_MS: u64 = 50;
const FLOOD_MS: u64 = 100;
const STEADY_STEP_US: u64 = 5;
const LEAST_SHARE_PERCENT: u64 = 10;

static TICKS_PER_MS: AtomicU64 = AtomicU64::new(0);
static REMOTE_TIMER: AtomicUsize = AtomicUsize::new(0);
static REMOTE_NTFN: AtomicUsize = AtomicUsize::new(0);
static REMOTE_DONE: AtomicUsize = AtomicUsize::new(0);
static REMOTE_RESULT: AtomicUsize = AtomicUsize::new(PENDING);

fn ms(n: u64) -> u64 {
    n * TICKS_PER_MS.load(Ordering::Relaxed)
}

fn spin(ticks: u64) {
    let end = counter() + ticks;
    while counter() < end {
        core::hint::spin_loop();
    }
}

struct Fixture {
    timer: usize,
    ntfn: usize,
    badged: usize,
}

fn fixture(env: &mut Env) -> Fixture {
    let timer = env.retype(ObjectType::Timer, 0).expect("timer");
    let ntfn = env.retype(ObjectType::Notification, 0).unwrap();
    let badged = env.slot();
    cnode_mint(SLOT_CNODE, badged, 64, SLOT_CNODE, ntfn, 64, Rights::WRITE, BADGE).unwrap();
    Fixture { timer, ntfn, badged }
}

fn refusals(env: &mut Env, f: &Fixture) {
    let r = timer_arm(f.timer, counter() + ms(1), 0);
    check!(r == Err(Error::IllegalOperation), "armed without a notification: {r:?}");
    let r = timer_set_notification(f.timer, f.timer);
    check!(
        r == Err(Error::InvalidCapability),
        "a timer accepted as notification: {r:?}"
    );
    let readonly = env.slot();
    cnode_copy(SLOT_CNODE, readonly, 64, SLOT_CNODE, f.ntfn, 64, Rights::READ).unwrap();
    let r = timer_set_notification(f.timer, readonly);
    check!(
        r == Err(Error::InvalidCapability),
        "notification without write right: {r:?}"
    );
    timer_set_notification(f.timer, f.badged).expect("set notification");
    let r = timer_arm(f.timer, counter(), 1);
    check!(r == Err(Error::RangeError), "period of one tick accepted: {r:?}");
}

fn one_shot(f: &Fixture) {
    let deadline = counter() + ms(2);
    timer_arm(f.timer, deadline, 0).unwrap();
    let badge = microhx_sys::wait(f.ntfn);
    let woke = counter();
    check!(badge == BADGE, "timer signalled badge {badge:#x}");
    check!(woke >= deadline, "woke {} ticks before the deadline", deadline - woke);
    check!(
        timer_cancel(f.timer) == Ok(false),
        "a fired one-shot timer is still armed"
    );
    spin(ms(3));
    check!(microhx_sys::poll(f.ntfn) == 0, "one-shot timer fired twice");
    println!(
        "  one-shot woke {} us after its deadline",
        (woke - deadline) * 1000 / ms(1).max(1)
    );
    timer_arm(f.timer, counter().saturating_sub(ms(1)), 0).unwrap();
    check!(microhx_sys::wait(f.ntfn) == BADGE, "past deadline did not fire");
}

fn cancelled(f: &Fixture) {
    timer_arm(f.timer, counter() + ms(3), 0).unwrap();
    check!(timer_cancel(f.timer) == Ok(true), "armed timer not cancelled");
    spin(ms(6));
    check!(microhx_sys::poll(f.ntfn) == 0, "cancelled timer fired");
}

fn periodic(f: &Fixture) {
    let period = ms(1);
    let first = counter() + period;
    timer_arm(f.timer, first, period).unwrap();
    let mut best = u64::MAX;
    for k in 0..PERIODS {
        microhx_sys::wait(f.ntfn);
        let now = counter();
        let expiry = first + k * period;
        check!(now >= expiry, "wake {k} at {now}, before expiry {expiry}");
        best = best.min((now - expiry) % period);
    }
    println!("  periodic wake at best {} us after expiry", best * 1000 / ms(1));
    check!(timer_cancel(f.timer) == Ok(true), "periodic timer stopped by itself");
    spin(ms(3));
    microhx_sys::poll(f.ntfn);
    spin(ms(3));
    check!(
        microhx_sys::poll(f.ntfn) == 0,
        "periodic timer kept firing after cancel"
    );
}

fn queue_integrity(env: &mut Env, f: &Fixture) {
    let mut far = [0usize; 3];
    for (i, t) in far.iter_mut().enumerate() {
        *t = env.retype(ObjectType::Timer, 0).unwrap();
        timer_set_notification(*t, f.badged).unwrap();
        timer_arm(*t, counter() + ms(1000 * (3 - i as u64)), 0).unwrap();
    }
    cnode_delete(SLOT_CNODE, far[1], 64).expect("delete an armed timer");
    let deadline = counter() + ms(2);
    timer_arm(f.timer, deadline, 0).unwrap();
    microhx_sys::wait(f.ntfn);
    check!(counter() >= deadline, "queue after deleting an armed timer woke early");
    check!(timer_cancel(far[0]) == Ok(true), "far timer lost from the queue");
    check!(timer_cancel(far[2]) == Ok(true), "far timer lost from the queue");
}

fn revoked(f: &Fixture) {
    timer_arm(f.timer, counter() + ms(2), 0).unwrap();
    cnode_revoke(SLOT_CNODE, f.ntfn, 64).expect("revoke the notification");
    spin(ms(5));
    check!(
        microhx_sys::poll(f.ntfn) == 0,
        "timer signalled through a revoked capability"
    );
    let r = timer_arm(f.timer, counter() + ms(1), 0);
    check!(
        r == Err(Error::IllegalOperation),
        "timer kept a revoked notification: {r:?}"
    );
}

fn heap_order(env: &mut Env, f: &Fixture) {
    let step = ms(HEAP_SPAN_MS) / HEAP_TIMERS as u64;
    let mut timers = [0usize; HEAP_TIMERS];
    for t in timers.iter_mut() {
        *t = env.retype(ObjectType::Timer, 0).unwrap();
        timer_set_notification(*t, f.badged).unwrap();
    }
    let base = counter() + ms(HEAP_LEAD_MS);
    let deadlines: [u64; HEAP_TIMERS] = core::array::from_fn(|i| base + (i * HEAP_SHUFFLE % HEAP_TIMERS) as u64 * step);
    for (&t, &d) in timers.iter().zip(&deadlines) {
        timer_arm(t, d, 0).unwrap();
    }
    let cancelled = |i: usize| i.is_multiple_of(3);
    for i in (0..HEAP_TIMERS).filter(|&i| cancelled(i)) {
        check!(timer_cancel(timers[i]) == Ok(true), "timer {i} missing from the heap");
    }
    spin(base + ms(HEAP_SPAN_MS / 2) - counter().min(base + ms(HEAP_SPAN_MS / 2)));
    let before = counter();
    let states = timers.map(|t| timer_read(t).unwrap());
    let after = counter();
    for (i, s) in states.iter().enumerate() {
        let fired = s.expirations == 1 && !s.armed;
        if cancelled(i) {
            check!(!s.armed && s.expirations == 0, "cancelled timer {i}: {s:?}");
        } else if deadlines[i] + ms(HEAP_SLACK_MS) < before {
            check!(
                fired,
                "timer {i} due {} ticks ago did not fire: {s:?}",
                before - deadlines[i]
            );
        } else if deadlines[i] > after {
            check!(
                s.armed && s.expirations == 0,
                "timer {i} fired before its deadline: {s:?}"
            );
        }
    }
    spin(ms(HEAP_SPAN_MS / 2 + HEAP_SLACK_MS));
    for (i, &t) in timers.iter().enumerate() {
        let s = timer_read(t).unwrap();
        check!(!s.armed, "timer {i} still armed after its deadline: {s:?}");
    }
    check!(
        timer_read(timers[1]).unwrap().expirations == 0,
        "reading a timer did not reset its expirations"
    );
    microhx_sys::poll(f.ntfn);
}

fn missed_periods(f: &Fixture) {
    let period = ms(1);
    timer_arm(f.timer, counter() - ms(MISSED_MS), period).unwrap();
    microhx_sys::wait(f.ntfn);
    let s = timer_read(f.timer).unwrap();
    check!(
        s.armed && s.expirations >= MISSED_MS && s.deadline > counter() - period,
        "periodic timer behind by {MISSED_MS} periods: {s:?}"
    );
    timer_cancel(f.timer).unwrap();
    microhx_sys::poll(f.ntfn);
}

fn flood(env: &mut Env, f: &Fixture) {
    let mark = env.next;
    let timers: [usize; FLOOD_TIMERS] = core::array::from_fn(|_| env.retype(ObjectType::Timer, 0).unwrap());
    let period = ms(MIN_TIMER_PERIOD_US as u64).div_ceil(1000);
    let base = counter() + ms(FLOOD_LEAD_MS);
    for &t in &timers {
        timer_set_notification(t, f.badged).unwrap();
        timer_arm(t, base, period).unwrap();
    }
    let end = base + ms(FLOOD_MS);
    let step = ms(STEADY_STEP_US).div_ceil(1000);
    let (mut last, mut ours) = (base, 0);
    spin(base.saturating_sub(counter()));
    while last < end {
        let now = counter();
        if now - last < step {
            ours += now - last;
        }
        last = now;
    }
    let share = ours * 100 / (last - base);
    let silent = timers
        .iter()
        .filter(|&&t| timer_read(t).unwrap().expirations == 0)
        .count();
    for &t in &timers {
        timer_cancel(t).unwrap();
    }
    println!("  {FLOOD_TIMERS} periodic timers left {share}% of the processor");
    check!(share >= LEAST_SHARE_PERCENT, "timers took the processor: {share}% left");
    check!(silent == 0, "{silent} timers never fired");
    env.release(mark);
    microhx_sys::poll(f.ntfn);
}

extern "C" fn remote_timer(_: usize) -> ! {
    let deadline = counter() + ms(2);
    let result = match timer_arm(REMOTE_TIMER.load(Ordering::Relaxed), deadline, 0) {
        Err(_) => ARM_FAILED,
        Ok(()) => {
            microhx_sys::wait(REMOTE_NTFN.load(Ordering::Relaxed));
            if counter() >= deadline { FIRED } else { FIRED_EARLY }
        }
    };
    REMOTE_RESULT.store(result, Ordering::Relaxed);
    microhx_sys::signal(REMOTE_DONE.load(Ordering::Relaxed));
    super::park()
}

fn on_another_cpu(env: &mut Env) {
    let timer = env.retype(ObjectType::Timer, 0).unwrap();
    let ntfn = env.retype(ObjectType::Notification, 0).unwrap();
    let done = env.retype(ObjectType::Notification, 0).unwrap();
    timer_set_notification(timer, ntfn).unwrap();
    REMOTE_TIMER.store(timer, Ordering::Relaxed);
    REMOTE_NTFN.store(ntfn, Ordering::Relaxed);
    REMOTE_DONE.store(done, Ordering::Relaxed);
    REMOTE_RESULT.store(PENDING, Ordering::Relaxed);
    let t = spawn_on(env, remote_timer, 0, 100, 0, 1);
    microhx_sys::wait(done);
    let result = REMOTE_RESULT.load(Ordering::Relaxed);
    check!(result == FIRED, "timer armed on cpu 1 ended with {result}");
    tcb_suspend(t).unwrap();
}

pub fn test_timers(env: &mut Env) {
    TICKS_PER_MS.store((env.bi.counter_frequency as u64 / 1000).max(1), Ordering::Relaxed);
    let mark = env.next;
    let f = fixture(env);
    refusals(env, &f);
    one_shot(&f);
    cancelled(&f);
    periodic(&f);
    queue_integrity(env, &f);
    heap_order(env, &f);
    missed_periods(&f);
    flood(env, &f);
    revoked(&f);
    if env.cpus() > 1 {
        on_another_cpu(env);
    }
    env.release(mark);
}
