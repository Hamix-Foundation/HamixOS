use alloc::collections::BTreeSet;
use core::ffi::c_int;
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

use hxrt::sync::Mutex;
use hxrt::sys::abi::Error;
use hxrt::{thread, time};

use crate::parking;

#[repr(C)]
pub struct TimerList {
    expires: u64,
    function: Option<unsafe extern "C" fn(*mut TimerList)>,
    due: u64,
    is_pending: u32,
}

struct Wheel {
    waiting: BTreeSet<(u64, usize)>,
    running: usize,
}

struct Timers {
    wheel: Mutex<Wheel>,
    turn: AtomicU32,
    finished: AtomicU32,
}

static TIMERS: AtomicPtr<Timers> = AtomicPtr::new(core::ptr::null_mut());
const NS_PER_JIFFY: u64 = 1_000_000;

fn address(word: &AtomicU32) -> usize {
    core::ptr::from_ref(word) as usize
}

pub fn open() -> Result<(), Error> {
    let timers: &'static Timers = alloc::boxed::Box::leak(alloc::boxed::Box::new(Timers {
        wheel: Mutex::new(Wheel {
            waiting: BTreeSet::new(),
            running: 0,
        })?,
        turn: AtomicU32::new(0),
        finished: AtomicU32::new(0),
    }));
    TIMERS.store(core::ptr::from_ref(timers).cast_mut(), Ordering::Release);
    thread::spawn(move || timers.run()).map(drop)
}

fn timers() -> Option<&'static Timers> {
    unsafe { TIMERS.load(Ordering::Acquire).as_ref() }
}

impl Timers {
    fn take_due(&self) -> Result<*mut TimerList, Option<u64>> {
        let mut wheel = self.wheel.lock();
        let first = wheel.waiting.first().copied().ok_or(None)?;
        if first.0 > time::monotonic_ns() {
            return Err(Some(first.0));
        }
        wheel.waiting.remove(&first);
        wheel.running = first.1;
        let timer = first.1 as *mut TimerList;
        unsafe { (*timer).is_pending = 0 };
        Ok(timer)
    }

    fn run(&self) {
        loop {
            let seen = self.turn.load(Ordering::SeqCst);
            match self.take_due() {
                Ok(timer) => {
                    if let Some(function) = unsafe { (*timer).function } {
                        unsafe { function(timer) };
                    }
                    self.wheel.lock().running = 0;
                    self.finished.fetch_add(1, Ordering::SeqCst);
                    parking::wake_all(address(&self.finished));
                }
                Err(deadline) => {
                    let is_same = || self.turn.load(Ordering::SeqCst) == seen;
                    parking::park(address(&self.turn), is_same, deadline);
                }
            }
        }
    }

    fn remove(&self, timer: *mut TimerList) -> bool {
        let mut wheel = self.wheel.lock();
        let due = unsafe { (*timer).due };
        unsafe { (*timer).is_pending = 0 };
        wheel.waiting.remove(&(due, timer as usize))
    }

    fn wait_for(&self, timer: *mut TimerList) {
        loop {
            let seen = self.finished.load(Ordering::SeqCst);
            if self.wheel.lock().running != timer as usize {
                return;
            }
            let is_same = || self.finished.load(Ordering::SeqCst) == seen;
            parking::park(address(&self.finished), is_same, None);
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mod_timer(timer: *mut TimerList, expires: u64) -> c_int {
    let Some(timers) = timers() else {
        return 0;
    };
    let was_pending = timers.remove(timer);
    let due = expires.saturating_mul(NS_PER_JIFFY);
    {
        let mut wheel = timers.wheel.lock();
        unsafe {
            (*timer).expires = expires;
            (*timer).due = due;
            (*timer).is_pending = 1;
        }
        wheel.waiting.insert((due, timer as usize));
    }
    timers.turn.fetch_add(1, Ordering::SeqCst);
    parking::wake_all(address(&timers.turn));
    was_pending.into()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timer_delete(timer: *mut TimerList) -> c_int {
    timers().is_some_and(|timers| timers.remove(timer)).into()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timer_delete_sync(timer: *mut TimerList) -> c_int {
    let Some(timers) = timers() else {
        return 0;
    };
    let was_pending = timers.remove(timer);
    timers.wait_for(timer);
    was_pending.into()
}
