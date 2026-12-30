#[cfg(any(feature = "threads", test))]
mod shared {
    extern crate std;

    use alloc::vec::Vec;
    use std::sync::{Mutex, OnceLock, PoisonError, RwLock};
    use std::thread;

    const MOST: usize = 8;

    pub fn hands() -> usize {
        static HANDS: OnceLock<usize> = OnceLock::new();
        *HANDS.get_or_init(|| thread::available_parallelism().map_or(1, |n| n.get().min(MOST)))
    }

    pub fn each<T: Send>(parts: Vec<T>, work: impl Fn(T) + Sync) {
        let helpers = hands().min(parts.len()).saturating_sub(1);
        let left = Mutex::new(parts);
        let toil = || {
            loop {
                let part = left.lock().unwrap_or_else(PoisonError::into_inner).pop();
                let Some(part) = part else {
                    return;
                };
                work(part);
            }
        };
        thread::scope(|scope| {
            for _ in 0..helpers {
                let _ = thread::Builder::new().spawn_scoped(scope, toil);
            }
            toil();
        });
    }

    #[derive(Default)]
    pub struct Shared<T>(RwLock<T>);

    impl<T> Shared<T> {
        pub fn read<R>(&self, look: impl FnOnce(&T) -> R) -> R {
            look(&self.0.read().unwrap_or_else(PoisonError::into_inner))
        }

        pub fn write<R>(&self, change: impl FnOnce(&mut T) -> R) -> R {
            change(&mut self.0.write().unwrap_or_else(PoisonError::into_inner))
        }
    }
}

#[cfg(not(any(feature = "threads", test)))]
mod shared {
    use alloc::vec::Vec;
    use core::cell::RefCell;

    pub const fn hands() -> usize {
        1
    }

    pub fn each<T>(parts: Vec<T>, work: impl Fn(T)) {
        parts.into_iter().for_each(work);
    }

    #[derive(Default)]
    pub struct Shared<T>(RefCell<T>);

    impl<T> Shared<T> {
        pub fn read<R>(&self, look: impl FnOnce(&T) -> R) -> R {
            look(&self.0.borrow())
        }

        pub fn write<R>(&self, change: impl FnOnce(&mut T) -> R) -> R {
            change(&mut self.0.borrow_mut())
        }
    }
}

pub use shared::{Shared, each, hands};
