use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use microhx_sys::abi::{CPtr, Error, ObjectType};

const FREE: usize = 0;
const HELD: usize = 1;
const CONTENDED: usize = 2;
const SPINS: usize = 64;

static SPINNING_PAYS: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_processor_count(processors: usize) {
    SPINNING_PAYS.store(processors > 1, Ordering::Relaxed);
}

pub struct Mutex<T: ?Sized> {
    state: AtomicUsize,
    wakeup: AtomicUsize,
    owned: bool,
    value: UnsafeCell<T>,
}

unsafe impl<T: ?Sized + Send> Send for Mutex<T> {}
unsafe impl<T: ?Sized + Send> Sync for Mutex<T> {}

impl<T> Mutex<T> {
    pub(crate) const fn unattached(value: T) -> Self {
        Self {
            state: AtomicUsize::new(FREE),
            wakeup: AtomicUsize::new(0),
            owned: false,
            value: UnsafeCell::new(value),
        }
    }

    pub fn new(value: T) -> Result<Self, Error> {
        let wakeup = crate::space::create(ObjectType::Notification, 0)?;
        Ok(Self {
            state: AtomicUsize::new(FREE),
            wakeup: AtomicUsize::new(wakeup),
            owned: true,
            value: UnsafeCell::new(value),
        })
    }

    pub const fn waking_on_demand(value: T) -> Self {
        Self {
            state: AtomicUsize::new(FREE),
            wakeup: AtomicUsize::new(0),
            owned: true,
            value: UnsafeCell::new(value),
        }
    }
}

impl<T: ?Sized> Mutex<T> {
    pub(crate) fn attach(&self, wakeup: CPtr) {
        self.wakeup.store(wakeup, Ordering::Release);
    }

    fn take_free(&self) -> bool {
        self.state
            .compare_exchange(FREE, HELD, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    }

    fn take_after_a_short_spin(&self) -> bool {
        let spins = if SPINNING_PAYS.load(Ordering::Relaxed) {
            SPINS
        } else {
            0
        };
        (0..spins).any(|_| {
            core::hint::spin_loop();
            self.state.load(Ordering::Relaxed) == FREE && self.take_free()
        })
    }

    fn wakeup_made_on_first_contention(&self) -> Option<CPtr> {
        let known = self.wakeup.load(Ordering::Acquire);
        if known != 0 || !self.owned {
            return Some(known);
        }
        let made = crate::space::create(ObjectType::Notification, 0).ok()?;
        match self
            .wakeup
            .compare_exchange(0, made, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => Some(made),
            Err(first) => {
                let _ = crate::space::destroy(made);
                Some(first)
            }
        }
    }

    fn sleep_until_taken(&self) {
        loop {
            let Some(wakeup) = self.wakeup_made_on_first_contention() else {
                if self.take_free() {
                    return;
                }
                microhx_sys::yield_now();
                continue;
            };
            if self.state.swap(CONTENDED, Ordering::AcqRel) == FREE {
                return;
            }
            microhx_sys::wait(wakeup);
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        let deferral = crate::signal::defer();
        if !self.take_free() && !self.take_after_a_short_spin() {
            self.sleep_until_taken();
        }
        MutexGuard {
            mutex: self,
            _deferral: deferral,
        }
    }

    pub fn try_lock(&self) -> Option<MutexGuard<'_, T>> {
        let deferral = crate::signal::defer();
        self.take_free().then(|| MutexGuard {
            mutex: self,
            _deferral: deferral,
        })
    }

    pub fn abandon_holders(&self) {
        self.state.store(FREE, Ordering::Release);
    }

    pub fn is_free(&self) -> bool {
        self.state.load(Ordering::Acquire) == FREE
    }

    fn unlock(&self) {
        if self.state.swap(FREE, Ordering::AcqRel) == CONTENDED {
            microhx_sys::signal(self.wakeup.load(Ordering::Acquire));
        }
    }
}

impl<T: ?Sized> Drop for Mutex<T> {
    fn drop(&mut self) {
        let wakeup = *self.wakeup.get_mut();
        if self.owned && wakeup != 0 {
            let _ = crate::space::destroy(wakeup);
        }
    }
}

pub struct MutexGuard<'a, T: ?Sized> {
    mutex: &'a Mutex<T>,
    _deferral: crate::signal::Deferral,
}

impl<T: ?Sized> Deref for MutexGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        unsafe { &*self.mutex.value.get() }
    }
}

impl<T: ?Sized> DerefMut for MutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        unsafe { &mut *self.mutex.value.get() }
    }
}

impl<T: ?Sized> Drop for MutexGuard<'_, T> {
    fn drop(&mut self) {
        self.mutex.unlock();
    }
}
