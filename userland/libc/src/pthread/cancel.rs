use core::cell::Cell;
use core::ffi::{c_int, c_void};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use hxrt::sys::abi::CPtr;

use super::{PthreadT, cancellation_of, current, record};
use crate::errno::{EINVAL, ENOTSUP, ESRCH};
use crate::spin::Spin;

pub const PTHREAD_CANCEL_ENABLE: c_int = 0;
pub const PTHREAD_CANCEL_DISABLE: c_int = 1;
pub const PTHREAD_CANCEL_DEFERRED: c_int = 0;
pub const PTHREAD_CANCEL_ASYNCHRONOUS: c_int = 2;
const PTHREAD_CANCELED: usize = 1;

pub struct Cancellation {
    requested: AtomicBool,
    waker: Spin<CPtr>,
    directed: AtomicU64,
}

impl Cancellation {
    pub const fn new() -> Self {
        Self {
            requested: AtomicBool::new(false),
            waker: Spin::new(0),
            directed: AtomicU64::new(0),
        }
    }

    pub fn arm_waker(&self) {
        if let Ok(parker) = crate::park::current() {
            self.waker.with(|w| *w = parker.signal);
        }
    }

    pub fn forget_waker(&self) {
        self.waker.with(|w| *w = 0);
    }

    fn request(&self) {
        self.requested.store(true, Ordering::Release);
        self.wake();
    }

    pub fn directed_signals(&self) -> u64 {
        self.directed.load(Ordering::Acquire)
    }

    pub fn direct(&self, signals: u64) {
        self.directed.fetch_or(signals, Ordering::AcqRel);
        self.wake();
    }

    fn wake(&self) {
        self.waker.with(|&mut w| {
            if w != 0 {
                hxrt::sys::signal(w);
            }
        });
    }

    fn is_requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }
}

#[repr(C)]
pub struct CleanupInfo {
    routine: Option<extern "C" fn(*mut c_void)>,
    arg: *mut c_void,
    previous: *mut CleanupInfo,
    spare: [usize; 5],
}

const CLEANUP_INFO_WORDS: usize = 8;
const _: () = assert!(size_of::<CleanupInfo>() == CLEANUP_INFO_WORDS * core::mem::size_of::<*mut c_void>());

#[thread_local]
static DISABLED: Cell<bool> = Cell::new(false);

#[thread_local]
static ACTING: Cell<bool> = Cell::new(false);

#[thread_local]
static CLEANUPS: Cell<*mut CleanupInfo> = Cell::new(ptr::null_mut());

pub fn pending() -> bool {
    !DISABLED.get() && !ACTING.get() && cancellation_of(current()).is_requested()
}

pub fn prepare_wait() {
    cancellation_of(current()).arm_waker();
}

pub(crate) fn deliver_directed() {
    if !hxrt::signal::on_main_thread() {
        crate::signal::deliver_directed(&cancellation_of(current()).directed);
    }
}

pub fn testcancel() {
    deliver_directed();
    if pending() {
        ACTING.set(true);
        super::pthread_exit(PTHREAD_CANCELED as *mut c_void);
    }
}

pub fn run_cleanups() {
    loop {
        let head = CLEANUPS.get();
        let Some(info) = (unsafe { head.as_ref() }) else {
            return;
        };
        CLEANUPS.set(info.previous);
        if let Some(routine) = info.routine {
            routine(info.arg);
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __pthread_cleanup_push_imp(
    routine: Option<extern "C" fn(*mut c_void)>,
    arg: *mut c_void,
    info: *mut CleanupInfo,
) {
    if info.is_null() {
        return;
    }
    unsafe {
        info.write(CleanupInfo {
            routine,
            arg,
            previous: CLEANUPS.get(),
            spare: [0; 5],
        })
    };
    CLEANUPS.set(info);
}

#[unsafe(no_mangle)]
pub extern "C" fn __pthread_cleanup_pop_imp(execute: c_int) {
    let Some(info) = (unsafe { CLEANUPS.get().as_ref() }) else {
        return;
    };
    CLEANUPS.set(info.previous);
    if execute != 0
        && let Some(routine) = info.routine
    {
        routine(info.arg);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_cancel(thread: PthreadT) -> c_int {
    if thread != current() && !super::is_main(thread) && record(thread).is_none() {
        return ESRCH;
    }
    cancellation_of(thread).request();
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn pthread_testcancel() {
    testcancel();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_setcancelstate(state: c_int, old: *mut c_int) -> c_int {
    let disabled = match state {
        PTHREAD_CANCEL_ENABLE => false,
        PTHREAD_CANCEL_DISABLE => true,
        _ => return EINVAL,
    };
    let was = DISABLED.replace(disabled);
    if let Some(old) = unsafe { old.as_mut() } {
        *old = if was {
            PTHREAD_CANCEL_DISABLE
        } else {
            PTHREAD_CANCEL_ENABLE
        };
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_setcanceltype(kind: c_int, old: *mut c_int) -> c_int {
    let result = match kind {
        PTHREAD_CANCEL_DEFERRED => 0,
        PTHREAD_CANCEL_ASYNCHRONOUS => ENOTSUP,
        _ => EINVAL,
    };
    if result == 0
        && let Some(old) = unsafe { old.as_mut() }
    {
        *old = PTHREAD_CANCEL_DEFERRED;
    }
    result
}
