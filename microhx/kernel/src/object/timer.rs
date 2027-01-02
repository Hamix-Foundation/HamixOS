use core::ptr::null_mut;

use microhx_abi::Error;
use microhx_abi::object::{MIN_TIMER_PERIOD_US, TIMER_BITS};

use super::notification::{self, Notification};
use super::obj;
use crate::cap::{CapType, Cte, cte};
use crate::smp::{self, MAX_CPUS};
use crate::sync::Global;

#[repr(C)]
pub struct Timer {
    pub ntfn: Cte,
    deadline: u64,
    period: u64,
    expirations: u64,
    child: *mut Timer,
    sibling: *mut Timer,
    prev: *mut Timer,
    cpu: usize,
    armed: bool,
}

const _: () = assert!(core::mem::size_of::<Timer>() <= 1 << TIMER_BITS);

const PASS_TIMERS: usize = 64;

static HEAPS: Global<[*mut Timer; MAX_CPUS]> = Global::new([null_mut(); MAX_CPUS]);
static QUIET_UNTIL: Global<[u64; MAX_CPUS]> = Global::new([0; MAX_CPUS]);

impl Timer {
    pub fn init(&mut self) {
        unsafe { core::ptr::write_bytes(self as *mut Timer as *mut u8, 0, 1 << TIMER_BITS) };
        self.detach_links();
    }

    fn detach_links(&mut self) {
        self.child = null_mut();
        self.sibling = null_mut();
        self.prev = null_mut();
    }

    fn notification(&self) -> Option<&'static mut Notification> {
        let cap = self.ntfn.cap;
        (cap.cap_type() == CapType::Notification).then(|| obj::<Notification>(cap.ptr()))
    }
}

fn meld(a: *mut Timer, b: *mut Timer) -> *mut Timer {
    let (Some(x), Some(y)) = (unsafe { a.as_mut() }, unsafe { b.as_mut() }) else {
        return if a.is_null() { b } else { a };
    };
    let (parent, child) = if y.deadline < x.deadline { (y, x) } else { (x, y) };
    child.prev = parent;
    child.sibling = parent.child;
    if let Some(first) = unsafe { parent.child.as_mut() } {
        first.prev = child;
    }
    parent.child = child;
    parent.sibling = null_mut();
    parent.prev = null_mut();
    parent
}

fn take_sibling(t: &mut Timer) -> *mut Timer {
    let next = t.sibling;
    t.sibling = null_mut();
    t.prev = null_mut();
    next
}

fn merge_pairs(first: *mut Timer) -> *mut Timer {
    let mut melded: *mut Timer = null_mut();
    let mut cur = first;
    while let Some(a) = unsafe { cur.as_mut() } {
        let b = take_sibling(a);
        let pair = match unsafe { b.as_mut() } {
            Some(b) => {
                cur = take_sibling(b);
                meld(a, b)
            }
            None => {
                cur = null_mut();
                a
            }
        };
        unsafe { (*pair).sibling = melded };
        melded = pair;
    }
    let mut root: *mut Timer = null_mut();
    while let Some(m) = unsafe { melded.as_mut() } {
        melded = take_sibling(m);
        root = meld(root, m);
    }
    root
}

fn insert(t: &mut Timer) {
    t.detach_links();
    let heap = &mut HEAPS.get()[t.cpu];
    *heap = meld(*heap, t);
    t.armed = true;
}

fn unlink(t: &mut Timer) {
    if let Some(prev) = unsafe { t.prev.as_mut() } {
        if core::ptr::eq(prev.child, t) {
            prev.child = t.sibling;
        } else {
            prev.sibling = t.sibling;
        }
    }
    if let Some(next) = unsafe { t.sibling.as_mut() } {
        next.prev = t.prev;
    }
}

fn remove(t: &mut Timer) -> bool {
    if !t.armed {
        return false;
    }
    let heap = &mut HEAPS.get()[t.cpu];
    let children = merge_pairs(t.child);
    if core::ptr::eq(*heap, t) {
        *heap = children;
    } else {
        unlink(t);
        *heap = meld(*heap, children);
    }
    t.detach_links();
    t.armed = false;
    true
}

pub fn set_notification(t: &mut Timer, src: *mut Cte, cap: crate::cap::Cap) {
    cte::delete(&mut t.ntfn);
    cte::insert(cap, src, &mut t.ntfn);
}

pub fn arm(t: &mut Timer, deadline: u64, period: u64) -> Result<(), Error> {
    if t.notification().is_none() {
        return Err(Error::IllegalOperation);
    }
    remove(t);
    t.deadline = deadline;
    t.period = period;
    t.expirations = 0;
    t.cpu = smp::cpu_id();
    insert(t);
    Ok(())
}

pub fn cancel(t: &mut Timer) -> bool {
    remove(t)
}

pub struct Reading {
    pub armed: bool,
    pub deadline: u64,
    pub expirations: u64,
}

pub fn read(t: &mut Timer) -> Reading {
    let r = Reading {
        armed: t.armed,
        deadline: t.deadline,
        expirations: t.expirations,
    };
    t.expirations = 0;
    r
}

pub fn finalise(t: &mut Timer) {
    remove(t);
    cte::delete(&mut t.ntfn);
}

pub fn next() -> Option<u64> {
    let cpu = smp::cpu_id();
    unsafe { HEAPS.get()[cpu].as_ref() }.map(|t| t.deadline.max(QUIET_UNTIL.get()[cpu]))
}

fn missed_periods(deadline: u64, period: u64, now: u64) -> u64 {
    (now - deadline) / period
}

pub fn expire(now: u64) {
    let cpu = smp::cpu_id();
    if next().is_none_or(|due| now < due) {
        return;
    }
    for _ in 0..PASS_TIMERS {
        let Some(t) = unsafe { HEAPS.get()[cpu].as_mut() }.filter(|t| t.deadline <= now) else {
            break;
        };
        remove(t);
        if t.period == 0 {
            t.expirations = t.expirations.saturating_add(1);
        } else {
            let missed = missed_periods(t.deadline, t.period, now);
            t.expirations = t.expirations.saturating_add(missed + 1);
            t.deadline += (missed + 1) * t.period;
            insert(t);
        }
        if let Some(n) = t.notification() {
            notification::signal(n, t.ntfn.cap.badge());
        }
    }
    let finished = crate::time::now();
    let as_long_again = finished + finished.saturating_sub(now);
    QUIET_UNTIL.get()[cpu] = as_long_again.max(now + crate::time::from_us(MIN_TIMER_PERIOD_US as u64));
}
