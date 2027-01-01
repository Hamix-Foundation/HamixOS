use core::ffi::{c_int, c_void};
use core::sync::atomic::{AtomicI32, Ordering};

use hxrt::cputime;
use hxrt::sys::abi::CPtr;

use super::{PthreadT, current, is_main, pthread_join, record};
use crate::errno::{EBUSY, EDEADLK, EINVAL, ESRCH, ETIMEDOUT, Errno};
use crate::futex;
use crate::time::{CLOCK_REALTIME, ClockId, Timespec};

#[unsafe(no_mangle)]
pub extern "C" fn pthread_yield() {
    hxrt::sys::yield_now();
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_main_np() -> c_int {
    c_int::from(is_main(current()))
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_getthreadid_np() -> c_int {
    hxrt::thread::current_tcb() as c_int
}

fn finished(thread: PthreadT) -> Result<bool, c_int> {
    if thread == current() {
        return Err(EDEADLK);
    }
    let target = record(thread).ok_or(ESRCH)?;
    if target.handle.with(|h| h.is_none()) {
        return Err(EINVAL);
    }
    Ok(target.done.load(Ordering::Acquire) != 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_peekjoin_np(thread: PthreadT, _value: *mut *mut c_void) -> c_int {
    match finished(thread) {
        Ok(true) => 0,
        Ok(false) => EBUSY,
        Err(e) => e,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_tryjoin_np(thread: PthreadT, value: *mut *mut c_void) -> c_int {
    match finished(thread) {
        Ok(true) => unsafe { pthread_join(thread, value) },
        Ok(false) => EBUSY,
        Err(e) => e,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_timedjoin_np(
    thread: PthreadT,
    value: *mut *mut c_void,
    until: *const Timespec,
) -> c_int {
    unsafe { join_until(thread, value, CLOCK_REALTIME, until) }
}

pub unsafe fn join_until(thread: PthreadT, value: *mut *mut c_void, clock: ClockId, until: *const Timespec) -> c_int {
    let deadline = match futex::deadline_at(clock, until) {
        Ok(Some(deadline)) => deadline,
        _ => return EINVAL,
    };
    loop {
        match finished(thread) {
            Ok(true) => return unsafe { pthread_join(thread, value) },
            Ok(false) => {}
            Err(e) => return e,
        }
        let Some(target) = record(thread) else {
            return ESRCH;
        };
        if let Err(Errno(ETIMEDOUT)) = futex::wait_until(&target.done, 0, Some(deadline)) {
            return ETIMEDOUT;
        }
    }
}

static CONCURRENCY: AtomicI32 = AtomicI32::new(0);

#[unsafe(no_mangle)]
pub extern "C" fn pthread_getconcurrency() -> c_int {
    CONCURRENCY.load(Ordering::Relaxed)
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_setconcurrency(level: c_int) -> c_int {
    if level < 0 {
        return EINVAL;
    }
    CONCURRENCY.store(level, Ordering::Relaxed);
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_setschedprio(thread: PthreadT, priority: c_int) -> c_int {
    match (
        thread == current() || is_main(thread) || record(thread).is_some(),
        priority,
    ) {
        (false, _) => ESRCH,
        (true, 0) => 0,
        (true, _) => EINVAL,
    }
}

fn scheduling_of(thread: PthreadT) -> Result<CPtr, Errno> {
    if thread == current() {
        return Ok(cputime::current());
    }
    if is_main(thread) {
        return Ok(cputime::first());
    }
    let target = record(thread).ok_or(Errno(ESRCH))?;
    target
        .handle
        .with(|h| h.as_ref().map(|handle| handle.sched()))
        .ok_or(Errno(ESRCH))
}

fn code(result: Result<(), Errno>) -> c_int {
    result.map_or_else(|e| e.0, |()| 0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_getaffinity_np(thread: PthreadT, size: usize, mask: *mut c_void) -> c_int {
    code(scheduling_of(thread).and_then(|sched| crate::sched::read_cpus(sched, size, mask)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_setaffinity_np(thread: PthreadT, size: usize, mask: *const c_void) -> c_int {
    code(scheduling_of(thread).and_then(|sched| crate::sched::set_cpus(sched, size, mask)))
}
