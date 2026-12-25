use core::ffi::{c_int, c_short, c_uint};

use hxproto::Cap;
use hxproto::vfs::{READY_ERROR, READY_HANGUP, READY_PEER, READY_READ, READY_WRITE};
use hxrt::sys::abi::CPtr;

use crate::errno::{self, EFAULT, EINTR, EINVAL, Errno};
use crate::interrupt::{self, Attention};
use crate::park::{self, Wake};
use crate::signal::SigSet;
use crate::state;
use crate::time::Timespec;

pub const POLLIN: c_short = 0x1;
pub const POLLPRI: c_short = 0x2;
pub const POLLOUT: c_short = 0x4;
pub const POLLERR: c_short = 0x8;
pub const POLLHUP: c_short = 0x10;
pub const POLLNVAL: c_short = 0x20;
pub const POLLRDNORM: c_short = 0x40;
pub const POLLWRNORM: c_short = POLLOUT;
const READABLE: c_short = POLLIN | POLLRDNORM;
const WRITABLE: c_short = POLLOUT | POLLWRNORM;
const NANOS_PER_MILLI: u64 = 1_000_000;

#[repr(C)]
pub struct PollFd {
    pub fd: c_int,
    pub events: c_short,
    pub revents: c_short,
}

fn wanted(events: c_short) -> u16 {
    let read = if events & READABLE != 0 { READY_READ } else { 0 };
    let write = if events & WRITABLE != 0 { READY_WRITE } else { 0 };
    read | write
}

fn reported(events: c_short, ready: u16) -> c_short {
    let read = if ready & READY_READ != 0 { events & READABLE } else { 0 };
    let write = if ready & READY_WRITE != 0 { events & WRITABLE } else { 0 };
    let error = if ready & READY_ERROR != 0 { POLLERR } else { 0 };
    let hangup = if ready & READY_HANGUP != 0 { POLLHUP } else { 0 };
    read | write | error | hangup
}

fn query(entry: &PollFd, watcher: Option<CPtr>) -> c_short {
    if entry.fd < 0 {
        return 0;
    }
    let Ok(fd) = state::lock().and_then(|s| s.fd(entry.fd)) else {
        return POLLNVAL;
    };
    if let Some(queue) = fd.queue {
        let readable = entry.events & READABLE != 0 && crate::event::poll(queue, watcher);
        return reported(entry.events, if readable { READY_READ } else { 0 });
    }
    match state::file(fd.file).poll(wanted(entry.events), watcher.map(Cap::Slot)) {
        Ok(ready) => reported(entry.events, ready),
        Err(_) => POLLERR,
    }
}

fn scan(entries: &mut [PollFd], watcher: Option<CPtr>) -> c_int {
    let mut ready = 0;
    for entry in entries.iter_mut() {
        entry.revents = query(entry, watcher);
        ready += c_int::from(entry.revents != 0);
    }
    ready
}

fn queue_timers(entries: &[PollFd]) -> Option<u64> {
    let queue = |entry: &PollFd| state::lock().ok()?.fd(entry.fd).ok()?.queue;
    let watched = entries.iter().filter(|e| e.fd >= 0 && e.events & READABLE != 0);
    watched.filter_map(queue).filter_map(crate::event::next_timer).min()
}

struct Sleeping(CPtr);

impl Drop for Sleeping {
    fn drop(&mut self) {
        crate::event::stop_sleeping(self.0);
    }
}

pub(crate) fn wait_for(entries: &mut [PollFd], timeout_ms: c_int) -> Result<c_int, Errno> {
    let deadline = u64::try_from(timeout_ms)
        .ok()
        .map(|ms| park::deadline_after_ns(ms.saturating_mul(NANOS_PER_MILLI)));
    wait_until(entries, deadline, timeout_ms == 0, None)
}

pub(crate) fn wait_until(
    entries: &mut [PollFd],
    deadline: Option<u64>,
    immediate: bool,
    signals_since: Option<u64>,
) -> Result<c_int, Errno> {
    let before = signals_since.unwrap_or_else(interrupt::caught);
    loop {
        let ready = scan(entries, None);
        if ready > 0 || immediate {
            return Ok(ready);
        }
        let parker = park::current()?;
        crate::pthread::prepare_cancellable_wait();
        let _attention = Attention::on(parker.signal);
        let _sleeping = Sleeping(parker.waker);
        let ready = scan(entries, Some(parker.waker));
        if ready > 0 {
            return Ok(ready);
        }
        if interrupt::since(before) {
            return Err(Errno(EINTR));
        }
        let timer = queue_timers(entries);
        let wake_at = deadline.into_iter().chain(timer).min();
        let expired = matches!(parker.sleep(wake_at)?, Wake::Expired);
        if expired && deadline.is_some_and(|d| hxrt::time::ticks() >= d) {
            return Ok(scan(entries, None));
        }
    }
}

pub(crate) fn wait_for_peer(file: CPtr) -> Result<(), Errno> {
    let met = |watcher: Option<CPtr>| -> Result<bool, Errno> {
        Ok(state::file(file).poll(READY_PEER, watcher.map(Cap::Slot))? & READY_PEER != 0)
    };
    loop {
        let parker = park::current()?;
        if met(Some(parker.waker))? {
            return Ok(());
        }
        if let Wake::Interrupted = parker.sleep(None)? {
            return Err(Errno(EINTR));
        }
    }
}

unsafe fn entries_of<'a>(fds: *mut PollFd, count: c_uint) -> Result<&'a mut [PollFd], Errno> {
    match (fds.is_null(), count as usize) {
        (_, 0) => Ok(&mut [][..]),
        (true, _) => Err(Errno(EFAULT)),
        (false, n) if n > state::OPEN_MAX => Err(Errno(EINVAL)),
        (false, n) => Ok(unsafe { core::slice::from_raw_parts_mut(fds, n) }),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn poll(fds: *mut PollFd, count: c_uint, timeout_ms: c_int) -> c_int {
    crate::pthread::testcancel();
    errno::status(unsafe { entries_of(fds, count) }.and_then(|entries| wait_for(entries, timeout_ms)))
}

pub(crate) fn deadline_of(timeout: Option<&Timespec>) -> Result<Option<u64>, Errno> {
    timeout
        .map(|t| {
            let ns = u64::try_from(t.to_ns()?).map_err(|_| Errno(EINVAL))?;
            Ok(park::deadline_after_ns(ns))
        })
        .transpose()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ppoll(
    fds: *mut PollFd,
    count: c_uint,
    timeout: *const Timespec,
    mask: *const SigSet,
) -> c_int {
    crate::pthread::testcancel();
    let polled = (|| {
        let entries = unsafe { entries_of(fds, count) }?;
        let timeout = unsafe { timeout.as_ref() };
        let deadline = deadline_of(timeout)?;
        let immediate = timeout.is_some_and(|t| t.tv_sec == 0 && t.tv_nsec == 0);
        crate::signal::with_mask(unsafe { mask.as_ref() }, |since| {
            wait_until(entries, deadline, immediate, since)
        })
    })();
    errno::status(polled)
}
