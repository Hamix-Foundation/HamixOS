use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicUsize, Ordering, fence};

use hxrt::ipc::Notification;
use hxrt::sys::abi::Error;
use hxrt::thread;

const OPEN: usize = 1 << 31;

type Step<'a> = dyn Fn(usize) + Sync + 'a;

struct Shared {
    step: UnsafeCell<Option<&'static Step<'static>>>,
    next: AtomicUsize,
    count: AtomicUsize,
    gate: AtomicUsize,
    left: Notification,
}

unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

impl Shared {
    fn work(&self, step: &Step) {
        let count = self.count.load(Ordering::Relaxed);
        loop {
            let index = self.next.fetch_add(1, Ordering::Relaxed);
            if index >= count {
                return;
            }
            step(index);
        }
    }

    fn enter(&self) -> bool {
        let entered = |gate: usize| (gate & OPEN != 0).then_some(gate + 1);
        self.gate
            .try_update(Ordering::Acquire, Ordering::Relaxed, entered)
            .is_ok()
    }

    fn leave(&self) {
        if self.gate.fetch_sub(1, Ordering::Release) == 1 {
            self.left.signal();
        }
    }

    fn help(&self) {
        if !self.enter() {
            return;
        }
        if let Some(step) = unsafe { *self.step.get() } {
            self.work(step);
        }
        self.leave();
    }

    fn lead(&self, count: usize, step: &Step, calls: &[Notification]) {
        let step: &'static Step<'static> = unsafe { core::mem::transmute(step) };
        unsafe { *self.step.get() = Some(step) };
        self.next.store(0, Ordering::Relaxed);
        self.count.store(count, Ordering::Relaxed);
        self.gate.store(OPEN, Ordering::Release);
        calls.iter().for_each(|call| call.signal());
        self.work(step);
        if self.gate.fetch_and(!OPEN, Ordering::Acquire) != OPEN {
            self.left.wait();
            fence(Ordering::Acquire);
        }
        unsafe { *self.step.get() = None };
    }
}

pub struct Crew {
    shared: Arc<Shared>,
    calls: Vec<Notification>,
}

struct Items<T>(*mut T);

unsafe impl<T: Send> Sync for Items<T> {}

impl<T> Items<T> {
    unsafe fn item(&self, index: usize) -> *mut T {
        unsafe { self.0.add(index) }
    }
}

impl Crew {
    pub fn new(helpers: usize) -> Result<Self, Error> {
        let shared = Arc::new(Shared {
            step: UnsafeCell::new(None),
            next: AtomicUsize::new(0),
            count: AtomicUsize::new(0),
            gate: AtomicUsize::new(0),
            left: Notification::new()?,
        });
        let mut calls = Vec::new();
        for _ in 0..helpers {
            let (call, shared) = (Notification::new()?, shared.clone());
            thread::spawn(move || {
                loop {
                    call.wait();
                    shared.help();
                }
            })?;
            calls.push(call);
        }
        Ok(Self { shared, calls })
    }

    pub fn each<T: Send>(&mut self, items: &mut [T], work: impl Fn(&mut T) + Sync) {
        if items.len() < 2 || self.calls.is_empty() {
            return items.iter_mut().for_each(work);
        }
        let count = items.len();
        let items = Items(items.as_mut_ptr());
        let step = |index: usize| work(unsafe { &mut *items.item(index) });
        self.shared.lead(count, &step, &self.calls);
    }
}
