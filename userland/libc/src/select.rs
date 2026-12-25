use alloc::vec::Vec;
use core::ffi::c_int;

use crate::errno::{self, EBADF, EINVAL, ENOMEM, Errno};
use crate::poll::{POLLERR, POLLHUP, POLLIN, POLLNVAL, POLLOUT, PollFd, deadline_of, wait_for, wait_until};
use crate::signal::SigSet;
use crate::time::{Timespec, Timeval};

pub const FD_SETSIZE: usize = 1024;
const WORD_BITS: usize = u64::BITS as usize;
const MICROS_PER_MILLI: i64 = 1000;
const MILLIS_PER_SECOND: i64 = 1000;

#[repr(C)]
pub struct FdSet {
    bits: [u64; FD_SETSIZE / WORD_BITS],
}

impl FdSet {
    fn has(&self, fd: usize) -> bool {
        self.bits[fd / WORD_BITS] & (1 << (fd % WORD_BITS)) != 0
    }

    fn put(&mut self, fd: usize) {
        self.bits[fd / WORD_BITS] |= 1 << (fd % WORD_BITS);
    }

    fn clear(&mut self) {
        self.bits = [0; FD_SETSIZE / WORD_BITS];
    }
}

struct Sets<'a> {
    read: Option<&'a mut FdSet>,
    write: Option<&'a mut FdSet>,
    error: Option<&'a mut FdSet>,
}

fn member(set: &Option<&mut FdSet>, fd: usize) -> bool {
    set.as_ref().is_some_and(|s| s.has(fd))
}

fn timeout_ms(timeout: Option<&Timeval>) -> Result<c_int, Errno> {
    let Some(t) = timeout else {
        return Ok(-1);
    };
    if t.tv_sec < 0 || !(0..1_000_000).contains(&t.tv_usec) {
        return Err(Errno(EINVAL));
    }
    let ms = t
        .tv_sec
        .saturating_mul(MILLIS_PER_SECOND)
        .saturating_add((t.tv_usec + MICROS_PER_MILLI - 1) / MICROS_PER_MILLI);
    Ok(c_int::try_from(ms).unwrap_or(c_int::MAX))
}

fn entries(sets: &Sets, count: usize) -> Result<Vec<PollFd>, Errno> {
    let mut out = Vec::new();
    for fd in 0..count {
        let events =
            if member(&sets.read, fd) { POLLIN } else { 0 } | if member(&sets.write, fd) { POLLOUT } else { 0 };
        if events == 0 && !member(&sets.error, fd) {
            continue;
        }
        out.try_reserve(1).map_err(|_| Errno(ENOMEM))?;
        out.push(PollFd {
            fd: fd as c_int,
            events,
            revents: 0,
        });
    }
    Ok(out)
}

fn report(sets: &mut Sets, polled: &[PollFd]) -> Result<c_int, Errno> {
    if polled.iter().any(|p| p.revents & POLLNVAL != 0) {
        return Err(Errno(EBADF));
    }
    for set in [&mut sets.read, &mut sets.write, &mut sets.error].into_iter().flatten() {
        set.clear();
    }
    let mut ready = 0;
    for p in polled {
        let fd = p.fd as usize;
        let marks = [
            (
                &mut sets.read,
                p.revents & (POLLIN | POLLHUP | POLLERR) != 0 && p.events & POLLIN != 0,
            ),
            (
                &mut sets.write,
                p.revents & (POLLOUT | POLLERR) != 0 && p.events & POLLOUT != 0,
            ),
            (&mut sets.error, p.revents & POLLERR != 0),
        ];
        for (set, on) in marks {
            if let (Some(s), true) = (set.as_mut(), on) {
                s.put(fd);
                ready += 1;
            }
        }
    }
    Ok(ready)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn select(
    count: c_int,
    read: *mut FdSet,
    write: *mut FdSet,
    error: *mut FdSet,
    timeout: *mut Timeval,
) -> c_int {
    crate::pthread::testcancel();
    let chosen = (|| {
        let count = usize::try_from(count)
            .ok()
            .filter(|&n| n <= FD_SETSIZE)
            .ok_or(Errno(EINVAL))?;
        let wait = timeout_ms(unsafe { timeout.as_ref() })?;
        let mut sets = unsafe {
            Sets {
                read: read.as_mut(),
                write: write.as_mut(),
                error: error.as_mut(),
            }
        };
        let mut polled = entries(&sets, count)?;
        wait_for(&mut polled, wait)?;
        report(&mut sets, &polled)
    })();
    errno::status(chosen)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pselect(
    count: c_int,
    read: *mut FdSet,
    write: *mut FdSet,
    error: *mut FdSet,
    timeout: *const Timespec,
    mask: *const SigSet,
) -> c_int {
    crate::pthread::testcancel();
    let chosen = (|| {
        let count = usize::try_from(count)
            .ok()
            .filter(|&n| n <= FD_SETSIZE)
            .ok_or(Errno(EINVAL))?;
        let timeout = unsafe { timeout.as_ref() };
        let deadline = deadline_of(timeout)?;
        let immediate = timeout.is_some_and(|t| t.tv_sec == 0 && t.tv_nsec == 0);
        let mut sets = unsafe {
            Sets {
                read: read.as_mut(),
                write: write.as_mut(),
                error: error.as_mut(),
            }
        };
        let mut polled = entries(&sets, count)?;
        crate::signal::with_mask(unsafe { mask.as_ref() }, |since| {
            wait_until(&mut polled, deadline, immediate, since)
        })?;
        report(&mut sets, &polled)
    })();
    errno::status(chosen)
}
