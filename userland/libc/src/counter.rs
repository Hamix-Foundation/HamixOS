use core::ffi::{c_int, c_uint};

use hxproto::Cap;
use hxproto::vfs::{self, Alarm, Client};
use hxrt::time;

use crate::errno::{self, EFAULT, EINVAL, Errno};
use crate::fcntl::{O_CLOEXEC, O_NONBLOCK, O_RDONLY, O_RDWR};
use crate::state::{self, Fd};
use crate::time::{ClockId, TIMER_ABSTIME, is_monotonic, is_realtime};
use crate::timer::{Itimerspec, deadline_of, ticks_of, timespec_of_ticks};

const EFD_SEMAPHORE: c_int = 1;
const COUNT_BYTES: isize = size_of::<u64>() as isize;

fn root() -> Result<Client, Errno> {
    Ok(state::file(state::lock()?.files()?.root))
}

fn install(cap: Cap, access: c_int, flags: c_int) -> Result<c_int, Errno> {
    let cap = vfs::handle(cap).map_err(Errno::from)?.endpoint().0;
    let fd = Fd::new(cap, access | flags & O_NONBLOCK, flags & O_CLOEXEC != 0);
    state::lock()
        .and_then(|mut s| s.insert(0, fd))
        .inspect_err(|_| state::release(cap))
}

fn make_event(initial: c_uint, flags: c_int) -> Result<c_int, Errno> {
    if flags & !(EFD_SEMAPHORE | O_CLOEXEC | O_NONBLOCK) != 0 {
        return Err(Errno(EINVAL));
    }
    let made = root()?.make_counter(u64::from(initial), flags & EFD_SEMAPHORE != 0)?;
    install(made, O_RDWR, flags)
}

#[unsafe(no_mangle)]
pub extern "C" fn eventfd(initial: c_uint, flags: c_int) -> c_int {
    errno::status(make_event(initial, flags))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn eventfd_read(fd: c_int, value: *mut u64) -> c_int {
    match unsafe { crate::unistd::read(fd, value.cast(), size_of::<u64>()) } {
        COUNT_BYTES => 0,
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn eventfd_write(fd: c_int, value: u64) -> c_int {
    match unsafe { crate::unistd::write(fd, (&raw const value).cast(), size_of::<u64>()) } {
        COUNT_BYTES => 0,
        _ => -1,
    }
}

fn make_timer(clock: ClockId, flags: c_int) -> Result<c_int, Errno> {
    let known = is_realtime(clock) || is_monotonic(clock);
    if !known || flags & !(O_CLOEXEC | O_NONBLOCK) != 0 {
        return Err(Errno(EINVAL));
    }
    install(root()?.make_timer(is_realtime(clock))?, O_RDONLY, flags)
}

#[unsafe(no_mangle)]
pub extern "C" fn timerfd_create(clock: ClockId, flags: c_int) -> c_int {
    errno::status(make_timer(clock, flags))
}

fn described(alarm: Alarm) -> Itimerspec {
    let left = match alarm.deadline {
        0 => 0,
        deadline => deadline.saturating_sub(time::ticks()).max(1),
    };
    Itimerspec {
        it_interval: timespec_of_ticks(alarm.period),
        it_value: timespec_of_ticks(left),
    }
}

fn timer_of(fd: c_int) -> Result<Client, Errno> {
    Ok(state::file(state::lock()?.fd(fd)?.file))
}

fn wanted(timer: &Client, flags: c_int, value: &Itimerspec) -> Result<Alarm, Errno> {
    if flags & !TIMER_ABSTIME != 0 {
        return Err(Errno(EINVAL));
    }
    let period = ticks_of(value.it_interval.to_ns()?);
    if value.it_value.to_ns()? == 0 {
        return Ok(Alarm::default());
    }
    let realtime = flags & TIMER_ABSTIME != 0 && timer.alarm()?.1;
    let deadline = deadline_of(realtime, flags, value.it_value)?;
    Ok(Alarm { deadline, period })
}

fn set_time(fd: c_int, flags: c_int, value: *const Itimerspec, old: *mut Itimerspec) -> Result<c_int, Errno> {
    let value = unsafe { value.as_ref() }.ok_or(Errno(EFAULT))?;
    let timer = timer_of(fd)?;
    let previous = timer.set_alarm(wanted(&timer, flags, value)?)?;
    if let Some(old) = unsafe { old.as_mut() } {
        *old = described(previous);
    }
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timerfd_settime(
    fd: c_int,
    flags: c_int,
    value: *const Itimerspec,
    old: *mut Itimerspec,
) -> c_int {
    errno::status(set_time(fd, flags, value, old))
}

fn get_time(fd: c_int, out: *mut Itimerspec) -> Result<c_int, Errno> {
    let out = unsafe { out.as_mut() }.ok_or(Errno(EFAULT))?;
    *out = described(timer_of(fd)?.alarm()?.0);
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timerfd_gettime(fd: c_int, out: *mut Itimerspec) -> c_int {
    errno::status(get_time(fd, out))
}
