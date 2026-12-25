use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicUsize, Ordering, fence};

use microhx_sys::abi::{CPtr, Error, ObjectType};

pub struct Mutex<T: ?Sized> {
    holders: AtomicUsize,
    wakeup: AtomicUsize,
    owned: bool,
    value: UnsafeCell<T>,
}

unsafe impl<T: ?Sized + Send> Send for Mutex<T> {}
unsafe impl<T: ?Sized + Send> Sync for Mutex<T> {}

impl<T> Mutex<T> {
    pub(crate) const fn unattached(value: T) -> Self {
        Self {
            holders: AtomicUsize::new(0),
            wakeup: AtomicUsize::new(0),
            owned: false,
            value: UnsafeCell::new(value),
        }
    }

    pub fn new(value: T) -> Result<Self, Error> {
        let wakeup = crate::space::create(ObjectType::Notification, 0)?;
        Ok(Self {
            holders: AtomicUsize::new(0),
            wakeup: AtomicUsize::new(wakeup),
            owned: true,
            value: UnsafeCell::new(value),
        })
    }
}

impl<T: ?Sized> Mutex<T> {
    pub(crate) fn attach(&self, wakeup: CPtr) {
        self.wakeup.store(wakeup, Ordering::Release);
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        let deferral = crate::signal::defer();
        if self.holders.fetch_add(1, Ordering::Acquire) != 0 {
            microhx_sys::wait(self.wakeup.load(Ordering::Acquire));
            fence(Ordering::Acquire);
        }
        MutexGuard {
            mutex: self,
            _deferral: deferral,
        }
    }

    pub fn try_lock(&self) -> Option<MutexGuard<'_, T>> {
        let deferral = crate::signal::defer();
        self.holders
            .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| MutexGuard {
                mutex: self,
                _deferral: deferral,
            })
    }

    pub fn abandon_holders(&self) {
        self.holders.store(0, Ordering::Release);
    }

    pub fn is_free(&self) -> bool {
        self.holders.load(Ordering::Acquire) == 0
    }

    fn unlock(&self) {
        if self.holders.fetch_sub(1, Ordering::Release) != 1 {
            microhx_sys::signal(self.wakeup.load(Ordering::Acquire));
        }
    }
}

impl<T: ?Sized> Drop for Mutex<T> {
    fn drop(&mut self) {
        if self.owned {
            let _ = crate::space::destroy(*self.wakeup.get_mut());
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
