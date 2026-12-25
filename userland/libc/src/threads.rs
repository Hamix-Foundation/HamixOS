use alloc::boxed::Box;
use core::ffi::{c_int, c_void};
use core::ptr;
use core::sync::atomic::AtomicU32;

use crate::errno::{self, EBUSY, EINTR, ENOMEM, ETIMEDOUT};
use crate::pthread::{
    Destructor, PthreadKeyT, PthreadT, pthread_create, pthread_detach, pthread_equal, pthread_exit,
    pthread_getspecific, pthread_join, pthread_key_create, pthread_key_delete, pthread_self, pthread_setspecific,
};
use crate::sync::{
    PTHREAD_MUTEX_NORMAL, PTHREAD_MUTEX_RECURSIVE, PTHREAD_PROCESS_PRIVATE, PthreadCond, PthreadMutex,
    PthreadMutexAttr, pthread_cond_broadcast, pthread_cond_destroy, pthread_cond_init, pthread_cond_signal,
    pthread_cond_timedwait, pthread_cond_wait, pthread_mutex_destroy, pthread_mutex_init, pthread_mutex_lock,
    pthread_mutex_timedlock, pthread_mutex_trylock, pthread_mutex_unlock, pthread_once,
};
use crate::time::{CLOCK_REALTIME, Timespec, clock_nanosleep};

const THRD_SUCCESS: c_int = 0;
const THRD_BUSY: c_int = 1;
const THRD_ERROR: c_int = 2;
const THRD_NOMEM: c_int = 3;
const THRD_TIMEDOUT: c_int = 4;
const MTX_PLAIN: c_int = 1;
const MTX_RECURSIVE: c_int = 2;
const MTX_TIMED: c_int = 4;
const SLEEP_INTERRUPTED: c_int = -1;
const SLEEP_FAILED: c_int = -2;

type ThreadStart = extern "C" fn(*mut c_void) -> c_int;

struct Launch {
    start: ThreadStart,
    argument: *mut c_void,
}

fn outcome(code: c_int) -> c_int {
    match code {
        0 => THRD_SUCCESS,
        EBUSY => THRD_BUSY,
        ENOMEM => THRD_NOMEM,
        ETIMEDOUT => THRD_TIMEDOUT,
        _ => THRD_ERROR,
    }
}

extern "C" fn enter(launch: *mut c_void) -> *mut c_void {
    let Launch { start, argument } = *unsafe { Box::from_raw(launch.cast::<Launch>()) };
    start(argument) as isize as *mut c_void
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn thrd_create(thread: *mut PthreadT, start: ThreadStart, argument: *mut c_void) -> c_int {
    let launch = Box::into_raw(Box::new(Launch { start, argument }));
    let code = unsafe { pthread_create(thread, ptr::null(), enter, launch.cast()) };
    if code != 0 {
        drop(unsafe { Box::from_raw(launch) });
        return THRD_NOMEM;
    }
    THRD_SUCCESS
}

#[unsafe(no_mangle)]
pub extern "C" fn thrd_current() -> PthreadT {
    pthread_self()
}

#[unsafe(no_mangle)]
pub extern "C" fn thrd_equal(a: PthreadT, b: PthreadT) -> c_int {
    pthread_equal(a, b)
}

#[unsafe(no_mangle)]
pub extern "C" fn thrd_exit(result: c_int) -> ! {
    pthread_exit(result as isize as *mut c_void)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn thrd_detach(thread: PthreadT) -> c_int {
    outcome(unsafe { pthread_detach(thread) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn thrd_join(thread: PthreadT, result: *mut c_int) -> c_int {
    let mut value = ptr::null_mut();
    let code = unsafe { pthread_join(thread, &raw mut value) };
    if code == 0 && !result.is_null() {
        unsafe { result.write(value as isize as c_int) };
    }
    outcome(code)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn thrd_sleep(duration: *const Timespec, remaining: *mut Timespec) -> c_int {
    match unsafe { clock_nanosleep(CLOCK_REALTIME, 0, duration, remaining) } {
        0 => 0,
        EINTR => SLEEP_INTERRUPTED,
        _ => SLEEP_FAILED,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn thrd_yield() {
    hxrt::sys::yield_now();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mtx_init(mutex: *mut PthreadMutex, kind: c_int) -> c_int {
    let flavour = match kind & !MTX_RECURSIVE {
        MTX_PLAIN | MTX_TIMED if kind & MTX_RECURSIVE != 0 => PTHREAD_MUTEX_RECURSIVE,
        MTX_PLAIN | MTX_TIMED => PTHREAD_MUTEX_NORMAL,
        _ => return THRD_ERROR,
    };
    let attributes = PthreadMutexAttr::new(flavour, PTHREAD_PROCESS_PRIVATE);
    outcome(unsafe { pthread_mutex_init(mutex, &attributes) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mtx_destroy(mutex: *mut PthreadMutex) {
    unsafe { pthread_mutex_destroy(mutex) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mtx_lock(mutex: *mut PthreadMutex) -> c_int {
    outcome(unsafe { pthread_mutex_lock(mutex) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mtx_timedlock(mutex: *mut PthreadMutex, until: *const Timespec) -> c_int {
    outcome(unsafe { pthread_mutex_timedlock(mutex, until) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mtx_trylock(mutex: *mut PthreadMutex) -> c_int {
    outcome(unsafe { pthread_mutex_trylock(mutex) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mtx_unlock(mutex: *mut PthreadMutex) -> c_int {
    outcome(unsafe { pthread_mutex_unlock(mutex) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cnd_init(cond: *mut PthreadCond) -> c_int {
    outcome(unsafe { pthread_cond_init(cond, ptr::null()) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cnd_destroy(cond: *mut PthreadCond) {
    unsafe { pthread_cond_destroy(cond) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cnd_signal(cond: *mut PthreadCond) -> c_int {
    outcome(unsafe { pthread_cond_signal(cond) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cnd_broadcast(cond: *mut PthreadCond) -> c_int {
    outcome(unsafe { pthread_cond_broadcast(cond) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cnd_wait(cond: *mut PthreadCond, mutex: *mut PthreadMutex) -> c_int {
    outcome(unsafe { pthread_cond_wait(cond, mutex) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cnd_timedwait(
    cond: *mut PthreadCond,
    mutex: *mut PthreadMutex,
    until: *const Timespec,
) -> c_int {
    outcome(unsafe { pthread_cond_timedwait(cond, mutex, until) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tss_create(key: *mut PthreadKeyT, destructor: Option<Destructor>) -> c_int {
    outcome(unsafe { pthread_key_create(key, destructor) })
}

#[unsafe(no_mangle)]
pub extern "C" fn tss_delete(key: PthreadKeyT) {
    pthread_key_delete(key);
}

#[unsafe(no_mangle)]
pub extern "C" fn tss_get(key: PthreadKeyT) -> *mut c_void {
    pthread_getspecific(key)
}

#[unsafe(no_mangle)]
pub extern "C" fn tss_set(key: PthreadKeyT, value: *mut c_void) -> c_int {
    outcome(pthread_setspecific(key, value))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn call_once(once: *mut AtomicU32, run: Option<extern "C" fn()>) {
    let saved = errno::get();
    unsafe { pthread_once(once, run) };
    errno::set(errno::Errno(saved));
}
