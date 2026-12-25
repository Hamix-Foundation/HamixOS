use core::ffi::c_int;
use core::sync::atomic::{AtomicUsize, Ordering};

use hxrt::sys::abi::CPtr;

use super::File;

const FREE: usize = 0;

pub struct Holder {
    owner: AtomicUsize,
    depth: AtomicUsize,
}

fn me() -> usize {
    hxrt::thread::current_tcb()
}

impl Holder {
    pub const fn new() -> Self {
        Self {
            owner: AtomicUsize::new(FREE),
            depth: AtomicUsize::new(0),
        }
    }

    pub fn wait_turn(&self) {
        loop {
            let owner = self.owner.load(Ordering::Acquire);
            if owner == FREE || owner == me() {
                return;
            }
            hxrt::sys::yield_now();
        }
    }

    fn try_take(&self) -> bool {
        let me = me();
        let taken = self.owner.load(Ordering::Acquire) == me
            || self
                .owner
                .compare_exchange(FREE, me, Ordering::AcqRel, Ordering::Acquire)
                .is_ok();
        if taken {
            self.depth.fetch_add(1, Ordering::Relaxed);
        }
        taken
    }

    fn take(&self) {
        while !self.try_take() {
            hxrt::sys::yield_now();
        }
    }

    fn give(&self) {
        if self.owner.load(Ordering::Acquire) != me() {
            return;
        }
        if self.depth.fetch_sub(1, Ordering::Relaxed) == 1 {
            self.owner.store(FREE, Ordering::Release);
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn flockfile(f: *mut File) {
    if let Some(file) = unsafe { f.as_ref() } {
        file.holder.take();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ftrylockfile(f: *mut File) -> c_int {
    match unsafe { f.as_ref() } {
        Some(file) if file.holder.try_take() => 0,
        _ => 1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn funlockfile(f: *mut File) {
    if let Some(file) = unsafe { f.as_ref() } {
        file.holder.give();
    }
}

impl Holder {
    pub(super) fn pass_on(&self, from: CPtr, to: CPtr) {
        match self.owner.load(Ordering::Acquire) == from {
            true => self.owner.store(to, Ordering::Release),
            false => {
                self.depth.store(0, Ordering::Relaxed);
                self.owner.store(FREE, Ordering::Release);
            }
        }
    }
}
