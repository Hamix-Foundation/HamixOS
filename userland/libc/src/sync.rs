use alloc::vec::Vec;
use core::cell::RefCell;
use core::ffi::c_int;
use core::mem::size_of;
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use crate::errno::{
    EAGAIN, EBUSY, ECANCELED, EDEADLK, EINTR, EINVAL, ENOTRECOVERABLE, ENOTSUP, EOWNERDEAD, EPERM, ETIMEDOUT, Errno,
};
use crate::futex::{self, Reach};
use crate::pthread::pthread_self;
use crate::time::{CLOCK_MONOTONIC, CLOCK_REALTIME, ClockId, Timespec};

pub const PTHREAD_MUTEX_ERRORCHECK: c_int = 1;
pub const PTHREAD_MUTEX_RECURSIVE: c_int = 2;
pub const PTHREAD_MUTEX_NORMAL: c_int = 3;
pub const PTHREAD_PROCESS_PRIVATE: c_int = 0;
pub const PTHREAD_PROCESS_SHARED: c_int = 1;
pub const PTHREAD_PRIO_NONE: c_int = 0;
pub const PTHREAD_PRIO_PROTECT: c_int = 2;
pub const PTHREAD_MUTEX_STALLED: c_int = 0;
pub const PTHREAD_MUTEX_ROBUST: c_int = 1;
pub const PTHREAD_BARRIER_SERIAL_THREAD: c_int = -1;

const ROBUST_ATTRIBUTE: c_int = 0x100;
const STALLED: u32 = 0;
const CONSISTENT: u32 = 1;
const INCONSISTENT: u32 = 2;
const LOST: u32 = 3;
const NO_HOLDER: u32 = 0;
const DEPARTED: u32 = u32::MAX;
const HOLDER_CHECK_NS: u64 = 50_000_000;
const UNLOCKED: u32 = 0;
const LOCKED: u32 = 1;
const CONTENDED: u32 = 2;
const NO_OWNER: usize = 0;
const WRITER: u32 = u32::MAX;
const MAX_READERS: u32 = WRITER - 1;
const ONCE_NEW: u32 = 0;
const ONCE_RUNNING: u32 = 1;
const ONCE_DONE: u32 = 2;

#[repr(C)]
pub struct PthreadMutex {
    state: AtomicU32,
    kind: c_int,
    owner: AtomicUsize,
    count: AtomicU32,
    shared: c_int,
    robustness: AtomicU32,
    holder: AtomicU32,
}

#[repr(C)]
pub struct PthreadMutexAttr {
    kind: c_int,
    shared: c_int,
}

#[repr(C)]
pub struct PthreadCond {
    sequence: AtomicU32,
    clock: ClockId,
    shared: c_int,
    spare: [u32; 5],
}

#[repr(C)]
pub struct PthreadCondAttr {
    clock: ClockId,
    shared: c_int,
}

#[repr(C)]
pub struct PthreadRwlock {
    state: AtomicU32,
    waiters: AtomicU32,
    writer: AtomicUsize,
    shared: c_int,
    spare: [u32; 3],
}

#[repr(C)]
pub struct PthreadRwlockAttr {
    shared: c_int,
    spare: c_int,
}

#[repr(C)]
pub struct PthreadBarrier {
    lock: PthreadMutex,
    limit: u32,
    waiting: AtomicU32,
    generation: AtomicU32,
    shared: c_int,
}

#[repr(C)]
pub struct PthreadBarrierAttr {
    shared: c_int,
}

impl PthreadMutexAttr {
    pub(crate) const fn new(kind: c_int, shared: c_int) -> Self {
        Self { kind, shared }
    }

    pub(crate) const fn robust(kind: c_int, shared: c_int) -> Self {
        Self {
            kind: kind | ROBUST_ATTRIBUTE,
            shared,
        }
    }

    const fn is_robust(&self) -> bool {
        self.kind & ROBUST_ATTRIBUTE != 0
    }

    const fn base_kind(&self) -> c_int {
        self.kind & !ROBUST_ATTRIBUTE
    }
}

impl PthreadCondAttr {
    pub(crate) const fn new(clock: ClockId, shared: c_int) -> Self {
        Self { clock, shared }
    }
}

const _: () = assert!(size_of::<PthreadMutex>() == 32);
const _: () = assert!(size_of::<PthreadCond>() == 32);
const _: () = assert!(size_of::<PthreadRwlock>() == 32);
const _: () = assert!(size_of::<PthreadMutexAttr>() == 8 && size_of::<PthreadCondAttr>() == 8);
const _: () = assert!(size_of::<PthreadRwlockAttr>() == 8);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    ErrorCheck,
    Recursive,
    Normal,
}

fn kind_of(raw: c_int) -> Option<Kind> {
    match raw {
        0 | PTHREAD_MUTEX_ERRORCHECK => Some(Kind::ErrorCheck),
        PTHREAD_MUTEX_RECURSIVE => Some(Kind::Recursive),
        PTHREAD_MUTEX_NORMAL => Some(Kind::Normal),
        _ => None,
    }
}

fn sharing(shared: c_int) -> Result<c_int, c_int> {
    match shared {
        PTHREAD_PROCESS_PRIVATE | PTHREAD_PROCESS_SHARED => Ok(shared),
        _ => Err(EINVAL),
    }
}

fn reach(shared: c_int) -> Reach {
    Reach::of(shared == PTHREAD_PROCESS_SHARED)
}

const ADDRESS_BITS: u32 = 47;

fn identity(shared: c_int) -> usize {
    match shared {
        PTHREAD_PROCESS_SHARED => pthread_self() ^ (crate::unistd::getpid() as usize) << ADDRESS_BITS,
        _ => pthread_self(),
    }
}

fn shared_by<T>(attr: *const T, chosen: impl Fn(&T) -> c_int) -> Result<c_int, c_int> {
    match unsafe { attr.as_ref() } {
        Some(attr) => sharing(chosen(attr)),
        None => Ok(PTHREAD_PROCESS_PRIVATE),
    }
}

fn object<'a, T>(p: *const T) -> Result<&'a T, c_int> {
    unsafe { p.as_ref() }.ok_or(EINVAL)
}

fn object_mut<'a, T>(p: *mut T) -> Result<&'a mut T, c_int> {
    unsafe { p.as_mut() }.ok_or(EINVAL)
}

fn code(r: Result<(), c_int>) -> c_int {
    r.err().unwrap_or(0)
}

fn sleep_on(reach: Reach, address: &AtomicU32, expected: u32, deadline: Option<u64>) -> Result<(), c_int> {
    match reach.wait(address, expected, deadline) {
        Ok(()) | Err(Errno(EAGAIN)) | Err(Errno(EINTR)) => Ok(()),
        Err(Errno(e)) => Err(e),
    }
}

impl PthreadMutex {
    fn kind(&self) -> Kind {
        kind_of(self.kind).unwrap_or(Kind::ErrorCheck)
    }

    fn acquire(&self, deadline: Option<u64>) -> Result<(), c_int> {
        if self
            .state
            .compare_exchange(UNLOCKED, LOCKED, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            return Ok(());
        }
        self.acquire_contended(deadline)
    }

    fn acquire_contended(&self, deadline: Option<u64>) -> Result<(), c_int> {
        while self.state.swap(CONTENDED, Ordering::Acquire) != UNLOCKED {
            sleep_on(reach(self.shared), &self.state, CONTENDED, deadline)?;
        }
        Ok(())
    }

    fn release(&self) {
        if self.state.swap(UNLOCKED, Ordering::Release) == CONTENDED {
            reach(self.shared).wake(&self.state, 1);
        }
    }

    fn owned(&self) -> bool {
        self.owner.load(Ordering::Relaxed) == identity(self.shared)
    }

    fn is_robust(&self) -> bool {
        self.robustness.load(Ordering::Relaxed) != STALLED
    }

    fn holder_died(&self, holder: u32) -> bool {
        match holder {
            NO_HOLDER => false,
            DEPARTED => true,
            pid => pid != crate::unistd::getpid() as u32 && !crate::job::is_alive(pid),
        }
    }

    fn seize(&self) -> bool {
        let holder = self.holder.load(Ordering::Acquire);
        let seized = self.holder_died(holder)
            && self
                .holder
                .compare_exchange(
                    holder,
                    crate::unistd::getpid() as u32,
                    Ordering::AcqRel,
                    Ordering::Relaxed,
                )
                .is_ok();
        if seized {
            self.state.store(CONTENDED, Ordering::Relaxed);
            self.robustness.store(INCONSISTENT, Ordering::Release);
        }
        seized
    }

    fn acquire_robust(&self, deadline: Option<u64>) -> Result<(), c_int> {
        let mut taken = LOCKED;
        loop {
            if self.robustness.load(Ordering::Acquire) == LOST {
                return Err(ENOTRECOVERABLE);
            }
            let free = self
                .state
                .compare_exchange(UNLOCKED, taken, Ordering::Acquire, Ordering::Relaxed)
                .is_ok();
            if free || self.seize() {
                return Ok(());
            }
            taken = CONTENDED;
            if self.state.swap(CONTENDED, Ordering::Acquire) == UNLOCKED {
                return Ok(());
            }
            let check = crate::park::deadline_after_ns(HOLDER_CHECK_NS);
            let until = deadline.map_or(check, |d| d.min(check));
            match sleep_on(reach(self.shared), &self.state, CONTENDED, Some(until)) {
                Err(ETIMEDOUT) if deadline.is_none_or(|d| d > until) => {}
                slept => slept?,
            }
        }
    }

    fn take_robust(&self, count: u32) -> Result<(), c_int> {
        self.holder.store(crate::unistd::getpid() as u32, Ordering::Release);
        self.take(count);
        remember_held(self);
        match self.robustness.load(Ordering::Acquire) {
            INCONSISTENT => Err(EOWNERDEAD),
            LOST => {
                self.leave();
                Err(ENOTRECOVERABLE)
            }
            _ => Ok(()),
        }
    }

    fn make_consistent(&self) -> Result<(), c_int> {
        let mended = self.owned()
            && self
                .robustness
                .compare_exchange(INCONSISTENT, CONSISTENT, Ordering::AcqRel, Ordering::Relaxed)
                .is_ok();
        if mended { Ok(()) } else { Err(EINVAL) }
    }

    fn take(&self, count: u32) {
        self.owner.store(identity(self.shared), Ordering::Relaxed);
        self.count.store(count, Ordering::Relaxed);
    }

    fn relock(&self) -> Option<Result<(), c_int>> {
        if !self.owned() {
            return None;
        }
        Some(match self.kind() {
            Kind::Recursive => {
                let count = self.count.load(Ordering::Relaxed);
                match count.checked_add(1) {
                    Some(more) => {
                        self.count.store(more, Ordering::Relaxed);
                        Ok(())
                    }
                    None => Err(EAGAIN),
                }
            }
            Kind::ErrorCheck => Err(EDEADLK),
            Kind::Normal => return None,
        })
    }

    fn lock(&self, deadline: Option<u64>) -> Result<(), c_int> {
        if let Some(done) = self.relock() {
            return done;
        }
        if self.is_robust() {
            self.acquire_robust(deadline)?;
            return self.take_robust(1);
        }
        self.acquire(deadline)?;
        self.take(1);
        Ok(())
    }

    fn try_lock(&self) -> Result<(), c_int> {
        if self.owned() && self.kind() == Kind::Recursive {
            return self.relock().unwrap_or(Err(EBUSY));
        }
        if self.robustness.load(Ordering::Acquire) == LOST {
            return Err(ENOTRECOVERABLE);
        }
        let free = self
            .state
            .compare_exchange(UNLOCKED, LOCKED, Ordering::Acquire, Ordering::Relaxed)
            .is_ok();
        if self.is_robust() {
            return match free || self.seize() {
                true => self.take_robust(1),
                false => Err(EBUSY),
            };
        }
        if !free {
            return Err(EBUSY);
        }
        self.take(1);
        Ok(())
    }

    fn unlock(&self) -> Result<(), c_int> {
        if !self.owned() {
            return Err(EPERM);
        }
        let count = self.count.load(Ordering::Relaxed);
        if count > 1 {
            self.count.store(count - 1, Ordering::Relaxed);
            return Ok(());
        }
        self.leave();
        Ok(())
    }

    fn leave(&self) -> u32 {
        let count = self.count.load(Ordering::Relaxed);
        self.owner.store(NO_OWNER, Ordering::Relaxed);
        self.count.store(0, Ordering::Relaxed);
        if self.is_robust() {
            self.leave_robust();
        }
        self.release();
        count
    }

    fn leave_robust(&self) {
        forget_held(self);
        let abandoned = self
            .robustness
            .compare_exchange(INCONSISTENT, LOST, Ordering::AcqRel, Ordering::Relaxed);
        self.holder.store(NO_HOLDER, Ordering::Release);
        if abandoned.is_ok() {
            self.state.store(UNLOCKED, Ordering::Release);
            reach(self.shared).wake(&self.state, u32::MAX);
        }
    }

    fn reenter(&self, count: u32) -> Result<(), c_int> {
        if self.is_robust() {
            self.acquire_robust(None)?;
            return self.take_robust(count);
        }
        let _ = self.acquire_contended(None);
        self.take(count);
        Ok(())
    }

    fn depart(&self) {
        if self.owned() {
            self.owner.store(NO_OWNER, Ordering::Relaxed);
            self.count.store(0, Ordering::Relaxed);
            self.holder.store(DEPARTED, Ordering::Release);
            reach(self.shared).wake(&self.state, 1);
        }
    }
}

#[thread_local]
static HELD: RefCell<Vec<*const PthreadMutex>> = RefCell::new(Vec::new());

fn remember_held(mutex: &PthreadMutex) {
    HELD.borrow_mut().push(mutex);
}

fn forget_held(mutex: &PthreadMutex) {
    HELD.borrow_mut().retain(|&held| !core::ptr::eq(held, mutex));
}

pub(crate) fn abandon_held() {
    let held = HELD.take();
    held.into_iter().for_each(|mutex| unsafe { (*mutex).depart() });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_consistent(mutex: *mut PthreadMutex) -> c_int {
    code(object(mutex).and_then(PthreadMutex::make_consistent))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_init(mutex: *mut PthreadMutex, attr: *const PthreadMutexAttr) -> c_int {
    code(object_mut(mutex).and_then(|m| {
        let (kind, shared) = match unsafe { attr.as_ref() } {
            Some(a) => (a.base_kind(), sharing(a.shared)?),
            None => (0, PTHREAD_PROCESS_PRIVATE),
        };
        kind_of(kind).ok_or(EINVAL)?;
        let robust = unsafe { attr.as_ref() }.is_some_and(PthreadMutexAttr::is_robust);
        *m = PthreadMutex {
            state: AtomicU32::new(UNLOCKED),
            kind,
            owner: AtomicUsize::new(NO_OWNER),
            count: AtomicU32::new(0),
            shared,
            robustness: AtomicU32::new(if robust { CONSISTENT } else { STALLED }),
            holder: AtomicU32::new(NO_HOLDER),
        };
        Ok(())
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_destroy(mutex: *mut PthreadMutex) -> c_int {
    code(object(mutex).and_then(|m| match m.state.load(Ordering::Relaxed) {
        UNLOCKED => Ok(()),
        _ if m.robustness.load(Ordering::Acquire) == LOST => Ok(()),
        _ => Err(EBUSY),
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_lock(mutex: *mut PthreadMutex) -> c_int {
    code(object(mutex).and_then(|m| m.lock(None)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_timedlock(mutex: *mut PthreadMutex, until: *const Timespec) -> c_int {
    code(object(mutex).and_then(|m| {
        let deadline = futex::deadline_at(CLOCK_REALTIME, until).map_err(|e| e.0)?;
        m.lock(deadline)
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_trylock(mutex: *mut PthreadMutex) -> c_int {
    code(object(mutex).and_then(PthreadMutex::try_lock))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_unlock(mutex: *mut PthreadMutex) -> c_int {
    code(object(mutex).and_then(PthreadMutex::unlock))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutexattr_init(attr: *mut PthreadMutexAttr) -> c_int {
    code(object_mut(attr).map(|a| {
        *a = PthreadMutexAttr {
            kind: PTHREAD_MUTEX_ERRORCHECK,
            shared: PTHREAD_PROCESS_PRIVATE,
        }
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutexattr_destroy(attr: *mut PthreadMutexAttr) -> c_int {
    code(object(attr).map(drop))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutexattr_settype(attr: *mut PthreadMutexAttr, kind: c_int) -> c_int {
    code(object_mut(attr).and_then(|a| {
        kind_of(kind).filter(|_| kind != 0).ok_or(EINVAL)?;
        a.kind = kind | a.kind & ROBUST_ATTRIBUTE;
        Ok(())
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutexattr_gettype(attr: *const PthreadMutexAttr, kind: *mut c_int) -> c_int {
    code(object(attr).and_then(|a| object_mut(kind).map(|k| *k = a.base_kind())))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutexattr_setpshared(attr: *mut PthreadMutexAttr, shared: c_int) -> c_int {
    code(object_mut(attr).and_then(|a| sharing(shared).map(|s| a.shared = s)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutexattr_getpshared(attr: *const PthreadMutexAttr, shared: *mut c_int) -> c_int {
    code(object(attr).and_then(|a| object_mut(shared).map(|s| *s = a.shared)))
}

fn valid_clock(clock: ClockId) -> Result<ClockId, c_int> {
    match clock {
        CLOCK_REALTIME | CLOCK_MONOTONIC => Ok(clock),
        _ => Err(EINVAL),
    }
}

impl PthreadCond {
    fn wait(&self, mutex: &PthreadMutex, clock: ClockId, until: *const Timespec) -> Result<(), c_int> {
        if !mutex.owned() {
            return Err(EPERM);
        }
        crate::pthread::testcancel();
        let deadline = futex::deadline_at(clock, until).map_err(|e| e.0)?;
        let seen = self.sequence.load(Ordering::Relaxed);
        let count = mutex.leave();
        let slept = reach(self.shared).wait_cancellable(&self.sequence, seen, deadline);
        let entered = mutex.reenter(count);
        if matches!(slept, Err(Errno(ECANCELED))) {
            crate::pthread::testcancel();
        }
        match slept {
            _ if entered.is_err() => entered,
            Err(Errno(ETIMEDOUT)) => Err(ETIMEDOUT),
            _ => Ok(()),
        }
    }

    fn signal(&self, all: bool) {
        self.sequence.fetch_add(1, Ordering::Release);
        reach(self.shared).wake(&self.sequence, if all { u32::MAX } else { 1 });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_cond_init(cond: *mut PthreadCond, attr: *const PthreadCondAttr) -> c_int {
    code(object_mut(cond).and_then(|c| {
        let (clock, shared) = match unsafe { attr.as_ref() } {
            Some(a) => (valid_clock(a.clock)?, sharing(a.shared)?),
            None => (CLOCK_REALTIME, PTHREAD_PROCESS_PRIVATE),
        };
        *c = PthreadCond {
            sequence: AtomicU32::new(0),
            clock,
            shared,
            spare: [0; 5],
        };
        Ok(())
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_cond_destroy(cond: *mut PthreadCond) -> c_int {
    code(object(cond).map(drop))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_cond_wait(cond: *mut PthreadCond, mutex: *mut PthreadMutex) -> c_int {
    code(object(cond).and_then(|c| c.wait(object(mutex)?, c.clock, core::ptr::null())))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_cond_timedwait(
    cond: *mut PthreadCond,
    mutex: *mut PthreadMutex,
    until: *const Timespec,
) -> c_int {
    if until.is_null() {
        return EINVAL;
    }
    code(object(cond).and_then(|c| c.wait(object(mutex)?, c.clock, until)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_cond_signal(cond: *mut PthreadCond) -> c_int {
    code(object(cond).map(|c| c.signal(false)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_cond_broadcast(cond: *mut PthreadCond) -> c_int {
    code(object(cond).map(|c| c.signal(true)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_condattr_init(attr: *mut PthreadCondAttr) -> c_int {
    code(object_mut(attr).map(|a| {
        *a = PthreadCondAttr {
            clock: CLOCK_REALTIME,
            shared: PTHREAD_PROCESS_PRIVATE,
        }
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_condattr_destroy(attr: *mut PthreadCondAttr) -> c_int {
    code(object(attr).map(drop))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_condattr_setclock(attr: *mut PthreadCondAttr, clock: ClockId) -> c_int {
    code(object_mut(attr).and_then(|a| valid_clock(clock).map(|c| a.clock = c)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_condattr_getclock(attr: *const PthreadCondAttr, clock: *mut ClockId) -> c_int {
    code(object(attr).and_then(|a| object_mut(clock).map(|c| *c = a.clock)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_condattr_setpshared(attr: *mut PthreadCondAttr, shared: c_int) -> c_int {
    code(object_mut(attr).and_then(|a| sharing(shared).map(|s| a.shared = s)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_condattr_getpshared(attr: *const PthreadCondAttr, shared: *mut c_int) -> c_int {
    code(object(attr).and_then(|a| object_mut(shared).map(|s| *s = a.shared)))
}

impl PthreadRwlock {
    fn try_read(&self) -> Result<(), c_int> {
        let mut seen = self.state.load(Ordering::Relaxed);
        loop {
            if seen == WRITER {
                return Err(EBUSY);
            }
            if seen == MAX_READERS {
                return Err(EAGAIN);
            }
            match self
                .state
                .compare_exchange_weak(seen, seen + 1, Ordering::Acquire, Ordering::Relaxed)
            {
                Ok(_) => return Ok(()),
                Err(now) => seen = now,
            }
        }
    }

    fn try_write(&self) -> Result<(), c_int> {
        self.state
            .compare_exchange(0, WRITER, Ordering::Acquire, Ordering::Relaxed)
            .map_err(|_| EBUSY)?;
        self.writer.store(identity(self.shared), Ordering::Relaxed);
        Ok(())
    }

    fn wait_for(&self, attempt: impl Fn(&Self) -> Result<(), c_int>, deadline: Option<u64>) -> Result<(), c_int> {
        if self.writer.load(Ordering::Relaxed) == identity(self.shared) {
            return Err(EDEADLK);
        }
        loop {
            match attempt(self) {
                Err(EBUSY) => {}
                done => return done,
            }
            self.waiters.fetch_add(1, Ordering::SeqCst);
            let seen = self.state.load(Ordering::SeqCst);
            let slept = match seen {
                0 => Ok(()),
                _ => sleep_on(reach(self.shared), &self.state, seen, deadline),
            };
            self.waiters.fetch_sub(1, Ordering::Relaxed);
            slept?;
        }
    }

    fn unlock(&self) -> Result<(), c_int> {
        let seen = self.state.load(Ordering::Relaxed);
        let freed = match seen {
            0 => return Err(EPERM),
            WRITER if self.writer.load(Ordering::Relaxed) != identity(self.shared) => return Err(EPERM),
            WRITER => {
                self.writer.store(NO_OWNER, Ordering::Relaxed);
                self.state.store(0, Ordering::SeqCst);
                true
            }
            _ => self.state.fetch_sub(1, Ordering::SeqCst) == 1,
        };
        if freed && self.waiters.load(Ordering::SeqCst) > 0 {
            reach(self.shared).wake(&self.state, u32::MAX);
        }
        Ok(())
    }
}

fn deadline_by(clock: ClockId, until: *const Timespec) -> Result<Option<u64>, c_int> {
    match until.is_null() {
        true => Err(EINVAL),
        false => futex::deadline_at(valid_clock(clock)?, until).map_err(|e| e.0),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_init(lock: *mut PthreadRwlock, attr: *const PthreadRwlockAttr) -> c_int {
    code(object_mut(lock).and_then(|l| {
        let shared = shared_by(attr, |a: &PthreadRwlockAttr| a.shared)?;
        *l = PthreadRwlock {
            state: AtomicU32::new(0),
            waiters: AtomicU32::new(0),
            writer: AtomicUsize::new(NO_OWNER),
            shared,
            spare: [0; 3],
        };
        Ok(())
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_destroy(lock: *mut PthreadRwlock) -> c_int {
    code(object(lock).and_then(|l| match l.state.load(Ordering::Relaxed) {
        0 => Ok(()),
        _ => Err(EBUSY),
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_rdlock(lock: *mut PthreadRwlock) -> c_int {
    code(object(lock).and_then(|l| l.wait_for(PthreadRwlock::try_read, None)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_wrlock(lock: *mut PthreadRwlock) -> c_int {
    code(object(lock).and_then(|l| l.wait_for(PthreadRwlock::try_write, None)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_timedrdlock(lock: *mut PthreadRwlock, until: *const Timespec) -> c_int {
    code(object(lock).and_then(|l| l.wait_for(PthreadRwlock::try_read, deadline_by(CLOCK_REALTIME, until)?)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_timedwrlock(lock: *mut PthreadRwlock, until: *const Timespec) -> c_int {
    code(object(lock).and_then(|l| l.wait_for(PthreadRwlock::try_write, deadline_by(CLOCK_REALTIME, until)?)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_tryrdlock(lock: *mut PthreadRwlock) -> c_int {
    code(object(lock).and_then(PthreadRwlock::try_read))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_trywrlock(lock: *mut PthreadRwlock) -> c_int {
    code(object(lock).and_then(PthreadRwlock::try_write))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_unlock(lock: *mut PthreadRwlock) -> c_int {
    code(object(lock).and_then(PthreadRwlock::unlock))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlockattr_init(attr: *mut PthreadRwlockAttr) -> c_int {
    code(object_mut(attr).map(|a| {
        *a = PthreadRwlockAttr {
            shared: PTHREAD_PROCESS_PRIVATE,
            spare: 0,
        }
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlockattr_destroy(attr: *mut PthreadRwlockAttr) -> c_int {
    code(object(attr).map(drop))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_once(once: *mut AtomicU32, init: Option<extern "C" fn()>) -> c_int {
    let (Ok(state), Some(init)) = (object(once.cast_const()), init) else {
        return EINVAL;
    };
    loop {
        match state.compare_exchange(ONCE_NEW, ONCE_RUNNING, Ordering::Acquire, Ordering::Acquire) {
            Ok(_) => {
                init();
                state.store(ONCE_DONE, Ordering::Release);
                futex::wake_all(state);
                return 0;
            }
            Err(ONCE_DONE) => return 0,
            Err(_) => {
                let _ = sleep_on(Reach::Private, state, ONCE_RUNNING, None);
            }
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_barrier_init(
    barrier: *mut PthreadBarrier,
    attr: *const PthreadBarrierAttr,
    count: u32,
) -> c_int {
    code(object_mut(barrier).and_then(|b| {
        let shared = shared_by(attr, |a: &PthreadBarrierAttr| a.shared)?;
        if count == 0 {
            return Err(EINVAL);
        }
        *b = PthreadBarrier {
            lock: PthreadMutex {
                state: AtomicU32::new(UNLOCKED),
                kind: PTHREAD_MUTEX_NORMAL,
                owner: AtomicUsize::new(NO_OWNER),
                count: AtomicU32::new(0),
                shared,
                robustness: AtomicU32::new(STALLED),
                holder: AtomicU32::new(NO_HOLDER),
            },
            limit: count,
            waiting: AtomicU32::new(0),
            generation: AtomicU32::new(0),
            shared,
        };
        Ok(())
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_barrier_destroy(barrier: *mut PthreadBarrier) -> c_int {
    code(object(barrier).and_then(|b| match b.waiting.load(Ordering::Relaxed) {
        0 => Ok(()),
        _ => Err(EBUSY),
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_barrier_wait(barrier: *mut PthreadBarrier) -> c_int {
    let Ok(b) = object(barrier.cast_const()) else {
        return EINVAL;
    };
    let _ = b.lock.acquire(None);
    let generation = b.generation.load(Ordering::Relaxed);
    let arrived = b.waiting.load(Ordering::Relaxed) + 1;
    b.waiting.store(arrived, Ordering::Relaxed);
    if arrived == b.limit {
        b.waiting.store(0, Ordering::Relaxed);
        b.generation.store(generation.wrapping_add(1), Ordering::Release);
        b.lock.release();
        reach(b.shared).wake(&b.generation, u32::MAX);
        return PTHREAD_BARRIER_SERIAL_THREAD;
    }
    b.lock.release();
    while b.generation.load(Ordering::Acquire) == generation {
        let _ = sleep_on(reach(b.shared), &b.generation, generation, None);
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_barrierattr_init(attr: *mut PthreadBarrierAttr) -> c_int {
    code(object_mut(attr).map(|a| a.shared = PTHREAD_PROCESS_PRIVATE))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_barrierattr_destroy(attr: *mut PthreadBarrierAttr) -> c_int {
    code(object(attr).map(drop))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_spin_init(lock: *mut AtomicU32, shared: c_int) -> c_int {
    code(object(lock.cast_const()).and_then(|l| {
        sharing(shared)?;
        l.store(UNLOCKED, Ordering::Relaxed);
        Ok(())
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_spin_destroy(lock: *mut AtomicU32) -> c_int {
    code(object(lock.cast_const()).and_then(|l| match l.load(Ordering::Relaxed) {
        UNLOCKED => Ok(()),
        _ => Err(EBUSY),
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_spin_trylock(lock: *mut AtomicU32) -> c_int {
    code(object(lock.cast_const()).and_then(|l| {
        l.compare_exchange(UNLOCKED, LOCKED, Ordering::Acquire, Ordering::Relaxed)
            .map(drop)
            .map_err(|_| EBUSY)
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_spin_lock(lock: *mut AtomicU32) -> c_int {
    code(object(lock.cast_const()).map(|l| {
        while l
            .compare_exchange_weak(UNLOCKED, LOCKED, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            while l.load(Ordering::Relaxed) != UNLOCKED {
                hxrt::sys::yield_now();
            }
        }
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_spin_unlock(lock: *mut AtomicU32) -> c_int {
    code(object(lock.cast_const()).map(|l| l.store(UNLOCKED, Ordering::Release)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_clocklock(
    mutex: *mut PthreadMutex,
    clock: ClockId,
    until: *const Timespec,
) -> c_int {
    code(object(mutex).and_then(|m| m.lock(deadline_by(clock, until)?)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_cond_clockwait(
    cond: *mut PthreadCond,
    mutex: *mut PthreadMutex,
    clock: ClockId,
    until: *const Timespec,
) -> c_int {
    if until.is_null() {
        return EINVAL;
    }
    code(object(cond).and_then(|c| c.wait(object(mutex)?, valid_clock(clock)?, until)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_clockrdlock(
    lock: *mut PthreadRwlock,
    clock: ClockId,
    until: *const Timespec,
) -> c_int {
    code(object(lock).and_then(|l| l.wait_for(PthreadRwlock::try_read, deadline_by(clock, until)?)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlock_clockwrlock(
    lock: *mut PthreadRwlock,
    clock: ClockId,
    until: *const Timespec,
) -> c_int {
    code(object(lock).and_then(|l| l.wait_for(PthreadRwlock::try_write, deadline_by(clock, until)?)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlockattr_setpshared(attr: *mut PthreadRwlockAttr, shared: c_int) -> c_int {
    code(object_mut(attr).and_then(|a| sharing(shared).map(|s| a.shared = s)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_rwlockattr_getpshared(attr: *const PthreadRwlockAttr, shared: *mut c_int) -> c_int {
    code(object(attr).and_then(|a| object_mut(shared).map(|s| *s = a.shared)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_barrierattr_setpshared(attr: *mut PthreadBarrierAttr, shared: c_int) -> c_int {
    code(object_mut(attr).and_then(|a| sharing(shared).map(|s| a.shared = s)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_barrierattr_getpshared(attr: *const PthreadBarrierAttr, shared: *mut c_int) -> c_int {
    code(object(attr).and_then(|a| object_mut(shared).map(|s| *s = a.shared)))
}

fn only_supported(wanted: c_int, supported: c_int, known: core::ops::RangeInclusive<c_int>) -> Result<(), c_int> {
    match wanted {
        w if w == supported => Ok(()),
        w if known.contains(&w) => Err(ENOTSUP),
        _ => Err(EINVAL),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutexattr_setrobust(attr: *mut PthreadMutexAttr, robust: c_int) -> c_int {
    code(object_mut(attr).and_then(|a| {
        a.kind = match robust {
            PTHREAD_MUTEX_STALLED => a.base_kind(),
            PTHREAD_MUTEX_ROBUST => a.kind | ROBUST_ATTRIBUTE,
            _ => return Err(EINVAL),
        };
        Ok(())
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutexattr_getrobust(attr: *const PthreadMutexAttr, robust: *mut c_int) -> c_int {
    code(object(attr).and_then(|a| object_mut(robust).map(|r| *r = c_int::from(a.is_robust()))))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutexattr_getprioceiling(attr: *const PthreadMutexAttr, _: *mut c_int) -> c_int {
    code(object(attr).and(Err(EINVAL)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutexattr_setprioceiling(attr: *mut PthreadMutexAttr, _: c_int) -> c_int {
    code(object(attr).and(Err(EINVAL)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_getprioceiling(_: *const PthreadMutex, _: *mut c_int) -> c_int {
    EINVAL
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutex_setprioceiling(_: *mut PthreadMutex, _: c_int, _: *mut c_int) -> c_int {
    EINVAL
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutexattr_setprotocol(attr: *mut PthreadMutexAttr, protocol: c_int) -> c_int {
    let known = PTHREAD_PRIO_NONE..=PTHREAD_PRIO_PROTECT;
    code(object(attr).and_then(|_| only_supported(protocol, PTHREAD_PRIO_NONE, known)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_mutexattr_getprotocol(attr: *const PthreadMutexAttr, protocol: *mut c_int) -> c_int {
    code(object(attr).and_then(|_| object_mut(protocol).map(|p| *p = PTHREAD_PRIO_NONE)))
}
