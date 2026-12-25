use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicUsize, Ordering};

#[repr(transparent)]
pub struct Global<T>(UnsafeCell<T>);

unsafe impl<T> Sync for Global<T> {}

impl<T> Global<T> {
    pub const fn new(v: T) -> Self {
        Self(UnsafeCell::new(v))
    }

    #[allow(clippy::mut_from_ref)]
    pub fn get(&self) -> &mut T {
        unsafe { &mut *self.0.get() }
    }

    pub const fn as_ptr(&self) -> *mut T {
        self.0.get()
    }
}

pub struct Spin {
    owner: AtomicUsize,
}

const FREE: usize = usize::MAX;

impl Default for Spin {
    fn default() -> Self {
        Self::new()
    }
}

const PATIENCE: usize = 1 << 26;

impl Spin {
    pub const fn new() -> Self {
        Self {
            owner: AtomicUsize::new(FREE),
        }
    }

    pub fn take(&self) -> bool {
        if crate::smp::count() < 2 {
            return false;
        }
        let me = crate::smp::cpu_id();
        if self.owner.load(Ordering::Relaxed) == me {
            return false;
        }
        for _ in 0..PATIENCE {
            if self
                .owner
                .compare_exchange_weak(FREE, me, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return true;
            }
            core::hint::spin_loop();
        }
        false
    }

    pub fn give(&self, taken: bool) {
        if taken {
            self.owner.store(FREE, Ordering::Release);
        }
    }
}
