use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use hxrt::ipc::Notification;
use hxrt::sync::Mutex;
use hxrt::sys::abi::Error;
use hxrt::time::{self, Timer};

const BUCKETS: usize = 16;
const KEY_SHIFT: u32 = 4;
const RETRY_NS: u64 = 1_000_000;

struct Bell {
    signal: Notification,
    timer: Timer,
}

impl Bell {
    fn new() -> Result<Self, Error> {
        let signal = Notification::new()?;
        Ok(Self {
            signal,
            timer: Timer::new(signal)?,
        })
    }
}

struct Sleeper {
    key: usize,
    signal: Notification,
    is_woken: Arc<AtomicBool>,
}

pub struct Parking {
    buckets: Vec<Mutex<Vec<Sleeper>>>,
    idle: Mutex<Vec<Bell>>,
}

static PARKING: AtomicPtr<Parking> = AtomicPtr::new(core::ptr::null_mut());

pub fn open() -> Result<(), Error> {
    let buckets = (0..BUCKETS).map(|_| Mutex::new(Vec::new())).collect::<Result<_, _>>()?;
    let parking = Parking {
        buckets,
        idle: Mutex::new(Vec::new())?,
    };
    PARKING.store(
        alloc::boxed::Box::into_raw(alloc::boxed::Box::new(parking)),
        Ordering::Release,
    );
    Ok(())
}

fn parking() -> Option<&'static Parking> {
    unsafe { PARKING.load(Ordering::Acquire).as_ref() }
}

impl Parking {
    fn bucket(&self, key: usize) -> &Mutex<Vec<Sleeper>> {
        &self.buckets[(key >> KEY_SHIFT) % BUCKETS]
    }

    fn bell(&self) -> Bell {
        loop {
            if let Some(bell) = self.idle.lock().pop() {
                return bell;
            }
            match Bell::new() {
                Ok(bell) => return bell,
                Err(_) => drop(time::sleep_ns(RETRY_NS)),
            }
        }
    }

    fn park(&self, key: usize, must_wait: impl FnOnce() -> bool, deadline: Option<u64>) -> bool {
        let bell = self.bell();
        let is_woken = Arc::new(AtomicBool::new(false));
        let is_parked = {
            let mut bucket = self.bucket(key).lock();
            let must_wait = must_wait();
            if must_wait {
                bucket.push(Sleeper {
                    key,
                    signal: bell.signal,
                    is_woken: is_woken.clone(),
                });
            }
            must_wait
        };
        if is_parked {
            self.sleep(key, &bell, &is_woken, deadline);
        }
        self.idle.lock().push(bell);
        !is_parked || is_woken.load(Ordering::Acquire)
    }

    fn sleep(&self, key: usize, bell: &Bell, is_woken: &Arc<AtomicBool>, deadline: Option<u64>) {
        loop {
            if let Some(deadline) = deadline {
                bell.timer.at(time::ns_to_ticks(deadline).saturating_add(1));
            }
            bell.signal.wait();
            if is_woken.load(Ordering::Acquire) {
                return;
            }
            if deadline.is_some_and(|deadline| time::monotonic_ns() >= deadline) {
                self.bucket(key)
                    .lock()
                    .retain(|sleeper| !Arc::ptr_eq(&sleeper.is_woken, is_woken));
                return;
            }
        }
    }

    fn wake(&self, key: usize, most: usize) {
        let mut left = most;
        self.bucket(key).lock().retain(|sleeper| {
            let is_chosen = sleeper.key == key && left > 0;
            if is_chosen {
                left -= 1;
                sleeper.is_woken.store(true, Ordering::Release);
                sleeper.signal.signal();
            }
            !is_chosen
        });
    }
}

pub fn park(key: usize, must_wait: impl FnOnce() -> bool, deadline: Option<u64>) -> bool {
    parking().is_none_or(|parking| parking.park(key, must_wait, deadline))
}

pub fn wake_one(key: usize) {
    wake(key, 1);
}

pub fn wake_all(key: usize) {
    wake(key, usize::MAX);
}

fn wake(key: usize, most: usize) {
    if let Some(parking) = parking() {
        parking.wake(key, most);
    }
}
