use core::ffi::c_int;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::errno::{self, EAGAIN, ECANCELED, EINVAL, EOVERFLOW, Errno};
use crate::futex::{self, Reach};
use crate::time::{CLOCK_MONOTONIC, CLOCK_REALTIME, ClockId, Timespec};

pub const SEM_VALUE_MAX: u32 = i32::MAX as u32;

#[repr(C)]
pub struct Semaphore {
    value: AtomicU32,
    waiters: AtomicU32,
    shared: c_int,
    spare: u32,
}

fn semaphore<'a>(sem: *mut Semaphore) -> Result<&'a Semaphore, Errno> {
    unsafe { sem.cast_const().as_ref() }.ok_or(Errno(EINVAL))
}

impl Semaphore {
    pub const fn new(value: u32, shared: bool) -> Self {
        Self {
            value: AtomicU32::new(value),
            waiters: AtomicU32::new(0),
            shared: shared as c_int,
            spare: 0,
        }
    }

    fn reach(&self) -> Reach {
        Reach::of(self.shared != 0)
    }

    fn try_take(&self) -> Result<(), Errno> {
        let mut seen = self.value.load(Ordering::Relaxed);
        while seen > 0 {
            match self
                .value
                .compare_exchange_weak(seen, seen - 1, Ordering::Acquire, Ordering::Relaxed)
            {
                Ok(_) => return Ok(()),
                Err(now) => seen = now,
            }
        }
        Err(Errno(EAGAIN))
    }

    fn take(&self, deadline: Option<u64>) -> Result<(), Errno> {
        crate::pthread::testcancel();
        loop {
            if self.try_take().is_ok() {
                return Ok(());
            }
            self.waiters.fetch_add(1, Ordering::SeqCst);
            let slept = self.reach().wait_cancellable(&self.value, 0, deadline);
            self.waiters.fetch_sub(1, Ordering::Relaxed);
            match slept {
                Ok(()) | Err(Errno(EAGAIN)) => {}
                Err(Errno(ECANCELED)) => crate::pthread::testcancel(),
                Err(e) => return Err(e),
            }
        }
    }

    fn give(&self) -> Result<(), Errno> {
        let mut seen = self.value.load(Ordering::Relaxed);
        loop {
            if seen == SEM_VALUE_MAX {
                return Err(Errno(EOVERFLOW));
            }
            match self
                .value
                .compare_exchange_weak(seen, seen + 1, Ordering::SeqCst, Ordering::Relaxed)
            {
                Ok(_) => break,
                Err(now) => seen = now,
            }
        }
        if self.waiters.load(Ordering::SeqCst) > 0 {
            self.reach().wake(&self.value, 1);
        }
        Ok(())
    }
}

fn status(r: Result<(), Errno>) -> c_int {
    errno::status(r.map(|()| 0))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_init(sem: *mut Semaphore, shared: c_int, value: u32) -> c_int {
    status((|| {
        let sem = unsafe { sem.as_mut() }.ok_or(Errno(EINVAL))?;
        if value > SEM_VALUE_MAX {
            return Err(Errno(EINVAL));
        }
        *sem = Semaphore::new(value, shared != 0);
        Ok(())
    })())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_destroy(sem: *mut Semaphore) -> c_int {
    status(semaphore(sem).map(drop))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_wait(sem: *mut Semaphore) -> c_int {
    status(semaphore(sem).and_then(|s| s.take(None)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_timedwait(sem: *mut Semaphore, until: *const Timespec) -> c_int {
    unsafe { sem_clockwait(sem, CLOCK_REALTIME, until) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_clockwait(sem: *mut Semaphore, clock: ClockId, until: *const Timespec) -> c_int {
    status(semaphore(sem).and_then(|s| {
        if until.is_null() || !matches!(clock, CLOCK_REALTIME | CLOCK_MONOTONIC) {
            return Err(Errno(EINVAL));
        }
        s.take(futex::deadline_at(clock, until)?)
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_trywait(sem: *mut Semaphore) -> c_int {
    status(semaphore(sem).and_then(Semaphore::try_take))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_post(sem: *mut Semaphore) -> c_int {
    status(semaphore(sem).and_then(Semaphore::give))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sem_getvalue(sem: *mut Semaphore, value: *mut c_int) -> c_int {
    status(semaphore(sem).and_then(|s| {
        let out = unsafe { value.as_mut() }.ok_or(Errno(EINVAL))?;
        *out = s.value.load(Ordering::Relaxed) as c_int;
        Ok(())
    }))
}
