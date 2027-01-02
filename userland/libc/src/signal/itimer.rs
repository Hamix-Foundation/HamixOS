use core::ffi::{c_int, c_uint};
use core::sync::atomic::{AtomicU64, Ordering};

use hxrt::sys::invoke::{timer_arm, timer_cancel, timer_read};
use hxrt::time;

use crate::errno::{EINVAL, Errno};
use crate::time::Timeval;

use super::ensure_running;

pub const ITIMER_REAL: c_int = 0;
pub const ITIMER_VIRTUAL: c_int = 1;
pub const ITIMER_PROF: c_int = 2;

const MICROS: i64 = 1_000_000;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Itimerval {
    pub it_interval: Timeval,
    pub it_value: Timeval,
}

static INTERVAL_TICKS: AtomicU64 = AtomicU64::new(0);

pub(super) fn forget_interval() {
    INTERVAL_TICKS.store(0, Ordering::Release);
}

fn to_ticks(t: Timeval) -> Result<u64, Errno> {
    if t.tv_sec < 0 || !(0..MICROS).contains(&t.tv_usec) {
        return Err(Errno(EINVAL));
    }
    let micros = (t.tv_sec as u128) * MICROS as u128 + t.tv_usec as u128;
    let ticks = (micros * u128::from(time::frequency())).div_ceil(MICROS as u128);
    Ok(u64::try_from(ticks).unwrap_or(u64::MAX))
}

fn to_timeval(ticks: u64) -> Timeval {
    let micros = (u128::from(ticks) * MICROS as u128).div_ceil(u128::from(time::frequency().max(1)));
    let micros = i64::try_from(micros).unwrap_or(i64::MAX);
    Timeval {
        tv_sec: micros / MICROS,
        tv_usec: micros % MICROS,
    }
}

fn read_real() -> Result<Itimerval, Errno> {
    let runtime = ensure_running()?;
    let state = timer_read(runtime.timer).map_err(|_| Errno(EINVAL))?;
    let left = match state.armed {
        true => state.deadline.saturating_sub(time::ticks()).max(1),
        false => 0,
    };
    Ok(Itimerval {
        it_interval: to_timeval(INTERVAL_TICKS.load(Ordering::Acquire)),
        it_value: to_timeval(left),
    })
}

fn arm_real(new: Itimerval) -> Result<Itimerval, Errno> {
    let value = to_ticks(new.it_value)?;
    let interval = time::period_of(to_ticks(new.it_interval)?);
    let old = read_real()?;
    let runtime = ensure_running()?;
    let armed = match value {
        0 => timer_cancel(runtime.timer).map(drop),
        v => timer_arm(runtime.timer, time::ticks().saturating_add(v), interval),
    };
    armed.map_err(|_| Errno(EINVAL))?;
    INTERVAL_TICKS.store(if value == 0 { 0 } else { interval }, Ordering::Release);
    Ok(old)
}

fn real_only(which: c_int) -> Result<(), Errno> {
    match which {
        ITIMER_REAL => Ok(()),
        _ => Err(Errno(EINVAL)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setitimer(which: c_int, new: *const Itimerval, old: *mut Itimerval) -> c_int {
    let done = real_only(which).and_then(|()| {
        let new = unsafe { new.as_ref() }.ok_or(Errno(EINVAL))?;
        arm_real(*new)
    });
    super::status(done.map(|previous| {
        if !old.is_null() {
            unsafe { old.write(previous) }
        }
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getitimer(which: c_int, out: *mut Itimerval) -> c_int {
    let done = real_only(which).and_then(|()| read_real());
    super::status(done.and_then(|current| match out.is_null() {
        true => Err(Errno(EINVAL)),
        false => {
            unsafe { out.write(current) };
            Ok(())
        }
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn ualarm(micros: c_uint, interval: c_uint) -> c_uint {
    let wanted = Itimerval {
        it_interval: microseconds(interval),
        it_value: microseconds(micros),
    };
    match arm_real(wanted) {
        Ok(before) => {
            let left = before.it_value.tv_sec * MICROS_PER_SECOND + before.it_value.tv_usec;
            c_uint::try_from(left).unwrap_or(c_uint::MAX)
        }
        Err(e) => {
            crate::errno::set(e);
            0
        }
    }
}

const MICROS_PER_SECOND: i64 = 1_000_000;

fn microseconds(count: c_uint) -> Timeval {
    Timeval {
        tv_sec: i64::from(count) / MICROS_PER_SECOND,
        tv_usec: i64::from(count) % MICROS_PER_SECOND,
    }
}
