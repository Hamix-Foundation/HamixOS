use alloc::vec::Vec;
use core::ffi::c_int;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use hxrt::sys::abi::CPtr;

use crate::errno::{self, EAGAIN, ECANCELED, EINTR, EINVAL, ETIMEDOUT, Errno};
use crate::park::{self, Wake};
use crate::spin::Spin;
use crate::time::{self, ClockId, Timespec};

struct Waiter {
    address: usize,
    signal: CPtr,
    woken: *const AtomicBool,
}

unsafe impl Send for Waiter {}

const BUCKET_BITS: u32 = 6;
const HASH_MULTIPLIER: usize = 0x9e37_79b9_7f4a_7c15;

#[repr(align(64))]
struct Bucket(Spin<Vec<Waiter>>);

static BUCKETS: [Bucket; 1 << BUCKET_BITS] = [const { Bucket(Spin::new(Vec::new())) }; 1 << BUCKET_BITS];

fn bucket(address: usize) -> &'static Spin<Vec<Waiter>> {
    let index = (address / align_of::<AtomicU32>()).wrapping_mul(HASH_MULTIPLIER) >> (usize::BITS - BUCKET_BITS);
    &BUCKETS[index].0
}

fn deadline_of(timeout: *const Timespec) -> Result<Option<u64>, Errno> {
    if timeout.is_null() {
        return Ok(None);
    }
    let nanos = u64::try_from(unsafe { timeout.read() }.to_ns()?).unwrap_or(0);
    Ok(Some(park::deadline_after_ns(nanos)))
}

fn forget(waiters: &Spin<Vec<Waiter>>, woken: &AtomicBool) -> bool {
    waiters.with(|w| match w.iter().position(|x| core::ptr::eq(x.woken, woken)) {
        Some(i) => {
            w.remove(i);
            true
        }
        None => false,
    })
}

pub(crate) fn deadline_at(clock: ClockId, absolute: *const Timespec) -> Result<Option<u64>, Errno> {
    if absolute.is_null() {
        return Ok(None);
    }
    let target = unsafe { absolute.read() }.to_ns()?;
    let left = target.saturating_sub(time::now_ns(clock)?).max(0);
    Ok(Some(park::deadline_after_ns(left as u64)))
}

pub(crate) fn wait_until(address: &AtomicU32, expected: u32, deadline: Option<u64>) -> Result<(), Errno> {
    wait(address, expected, deadline, false)
}

pub(crate) fn wait_cancellable(address: &AtomicU32, expected: u32, deadline: Option<u64>) -> Result<(), Errno> {
    crate::pthread::prepare_cancellable_wait();
    if crate::pthread::cancel_pending() {
        return Err(Errno(ECANCELED));
    }
    wait(address, expected, deadline, true)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    Private,
    Shared,
}

impl Reach {
    pub const fn of(shared: bool) -> Self {
        match shared {
            true => Self::Shared,
            false => Self::Private,
        }
    }

    fn place(self, address: &AtomicU32) -> Option<(hxproto::vfs::Client, u64)> {
        match self {
            Self::Private => None,
            Self::Shared => hxrt::pages::lent_at(address.as_ptr() as usize)
                .map(|(anchor, offset)| (crate::state::file(anchor), offset)),
        }
    }

    pub fn wait(self, address: &AtomicU32, expected: u32, deadline: Option<u64>) -> Result<(), Errno> {
        match self.place(address) {
            Some((file, offset)) => sleep_in(&file, offset, address, expected, deadline, false),
            None => wait(address, expected, deadline, false),
        }
    }

    pub fn wait_cancellable(self, address: &AtomicU32, expected: u32, deadline: Option<u64>) -> Result<(), Errno> {
        let Some((file, offset)) = self.place(address) else {
            return wait_cancellable(address, expected, deadline);
        };
        crate::pthread::prepare_cancellable_wait();
        if crate::pthread::cancel_pending() {
            return Err(Errno(ECANCELED));
        }
        sleep_in(&file, offset, address, expected, deadline, true)
    }

    pub fn wake(self, address: &AtomicU32, count: u32) {
        match self.place(address) {
            Some((file, offset)) => {
                let _ = file.wake(offset, count);
            }
            None => {
                wake(address.as_ptr() as usize, c_int::try_from(count).unwrap_or(c_int::MAX));
            }
        }
    }
}

fn sleep_in(
    file: &hxproto::vfs::Client,
    offset: u64,
    address: &AtomicU32,
    expected: u32,
    deadline: Option<u64>,
    cancellable: bool,
) -> Result<(), Errno> {
    let parker = park::current()?;
    let mark = 0u8;
    let ticket = &raw const mark as u64;
    file.sleep(offset, ticket, hxproto::Cap::Slot(parker.waker))?;
    if address.load(Ordering::SeqCst) != expected {
        return match file.leave(ticket) {
            Ok(false) => Ok(()),
            _ => Err(Errno(EAGAIN)),
        };
    }
    let wake = parker.sleep(deadline);
    let waiting = file.leave(ticket).unwrap_or(false);
    match wake {
        _ if !waiting => Ok(()),
        Ok(Wake::Signalled) if cancellable && crate::pthread::cancel_pending() => Err(Errno(ECANCELED)),
        Ok(Wake::Signalled) => Ok(()),
        Ok(Wake::Expired) => Err(Errno(ETIMEDOUT)),
        Ok(Wake::Interrupted) => Err(Errno(EINTR)),
        Err(e) => Err(e),
    }
}

fn directed() -> bool {
    let before = crate::interrupt::caught();
    crate::pthread::deliver_directed();
    crate::interrupt::caught() != before
}

fn wait(address: &AtomicU32, expected: u32, deadline: Option<u64>, cancellable: bool) -> Result<(), Errno> {
    let parker = park::current()?;
    let woken = AtomicBool::new(false);
    let waiters = bucket(address.as_ptr() as usize);
    let queued = waiters.with(|w| {
        if address.load(Ordering::Acquire) != expected {
            return false;
        }
        w.push(Waiter {
            address: address.as_ptr() as usize,
            signal: parker.signal,
            woken: &woken,
        });
        true
    });
    if !queued {
        return Err(Errno(EAGAIN));
    }
    loop {
        let wake = parker.sleep(deadline);
        if woken.load(Ordering::Acquire) {
            waiters.with(|_| ());
            return Ok(());
        }
        let failure = match wake {
            Ok(Wake::Signalled) if cancellable && crate::pthread::cancel_pending() => Errno(ECANCELED),
            Ok(Wake::Signalled) if directed() => Errno(EINTR),
            Ok(Wake::Signalled) => continue,
            Ok(Wake::Expired) => Errno(ETIMEDOUT),
            Ok(Wake::Interrupted) => Errno(EINTR),
            Err(e) => e,
        };
        if forget(waiters, &woken) {
            return Err(failure);
        }
    }
}

pub(crate) fn wake_all(address: &AtomicU32) {
    wake(address.as_ptr() as usize, c_int::MAX);
}

fn wake(address: usize, count: c_int) -> c_int {
    let limit = usize::try_from(count).unwrap_or(0);
    bucket(address).with(|w| {
        let mut woken = 0;
        let mut i = 0;
        while i < w.len() && woken < limit {
            if w[i].address == address {
                let waiter = w.remove(i);
                unsafe { (*waiter.woken).store(true, Ordering::Release) };
                hxrt::sys::signal(waiter.signal);
                woken += 1;
            } else {
                i += 1;
            }
        }
        woken as c_int
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hx_futex_wait(address: *const u32, expected: u32, timeout: *const Timespec) -> c_int {
    if address.is_null() || !address.is_aligned() {
        errno::set(Errno(EINVAL));
        return -1;
    }
    let address = unsafe { AtomicU32::from_ptr(address.cast_mut()) };
    errno::status(deadline_of(timeout).and_then(|deadline| wait_until(address, expected, deadline).map(|()| 0)))
}

#[unsafe(no_mangle)]
pub extern "C" fn hx_futex_wake(address: *const u32, count: c_int) -> c_int {
    wake(address as usize, count)
}

pub(crate) fn is_quiet() -> bool {
    BUCKETS.iter().all(|b| b.0.is_free())
}

pub(crate) fn forget_waiters() {
    BUCKETS.iter().for_each(|b| b.0.with(Vec::clear));
}
