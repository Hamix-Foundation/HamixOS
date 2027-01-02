use alloc::vec::Vec;

use microhx_sys::abi::object::MIN_TIMER_PERIOD_US;
use microhx_sys::abi::{CPtr, Error, ObjectType};
use microhx_sys::invoke::{timer_arm, timer_cancel, timer_set_notification};

use crate::ipc::Notification;
use crate::space;
use crate::sync::Mutex;

pub use microhx_boot::calendar::{
    Date, DateTime, NANOS_PER_SECOND, SECONDS_PER_DAY, civil_from_days, days_from_civil, days_in_month, is_leap_year,
};

static SLEEPERS: Mutex<Vec<Sleeper>> = Mutex::unattached(Vec::new());

pub(crate) fn init() -> Result<(), Error> {
    SLEEPERS.attach(space::create(ObjectType::Notification, 0)?);
    Ok(())
}

pub fn frequency() -> u64 {
    let from_start = crate::start_info().map(|s| s.counter_frequency);
    let from_boot = crate::boot_info().map(|b| b.counter_frequency);
    from_start.or(from_boot).unwrap_or(0).max(1) as u64
}

pub fn ticks() -> u64 {
    microhx_sys::counter()
}

pub fn ticks_to_ns(ticks: u64) -> u64 {
    let ns = u128::from(ticks) * u128::from(NANOS_PER_SECOND) / u128::from(frequency());
    u64::try_from(ns).unwrap_or(u64::MAX)
}

pub fn ns_to_ticks(ns: u64) -> u64 {
    let ticks = (u128::from(ns) * u128::from(frequency())).div_ceil(u128::from(NANOS_PER_SECOND));
    u64::try_from(ticks).unwrap_or(u64::MAX)
}

pub fn period_of(ticks: u64) -> u64 {
    match ticks {
        0 => 0,
        _ => ticks.max(ns_to_ticks(MIN_TIMER_PERIOD_US as u64 * 1000)),
    }
}

pub fn monotonic_ns() -> u64 {
    ticks_to_ns(ticks())
}

pub fn resolution_ns() -> u64 {
    NANOS_PER_SECOND.div_ceil(frequency())
}

pub struct Timer(CPtr);

impl Timer {
    pub fn new(signal: Notification) -> Result<Self, Error> {
        let timer = space::create(ObjectType::Timer, 0)?;
        timer_set_notification(timer, signal.0)?;
        Ok(Self(timer))
    }

    pub fn periodic(signal: Notification, per_second: u64) -> Result<Self, Error> {
        let timer = Self::new(signal)?;
        let period = (frequency() / per_second.max(1)).max(1);
        timer_arm(timer.0, ticks() + period, period)?;
        Ok(timer)
    }

    pub fn at(&self, deadline: u64) {
        let _ = timer_arm(self.0, deadline, 0);
    }

    pub fn destroy(self) -> Result<(), Error> {
        space::destroy(self.0)
    }
}

struct Sleeper {
    timer: CPtr,
    signal: CPtr,
}

impl Sleeper {
    fn create() -> Result<Self, Error> {
        let signal = space::create(ObjectType::Notification, 0)?;
        let timer = match space::create(ObjectType::Timer, 0) {
            Ok(t) => t,
            Err(e) => {
                let _ = space::destroy(signal);
                return Err(e);
            }
        };
        let sleeper = Self { timer, signal };
        match timer_set_notification(timer, signal) {
            Ok(()) => Ok(sleeper),
            Err(e) => {
                sleeper.destroy();
                Err(e)
            }
        }
    }

    fn destroy(self) {
        let _ = space::destroy(self.timer);
        let _ = space::destroy(self.signal);
    }

    fn wait_until(&self, deadline: u64) -> Result<(), Error> {
        while ticks() < deadline {
            timer_arm(self.timer, deadline, 0)?;
            if let Err(e) = microhx_sys::wait_interruptible(self.signal) {
                timer_cancel(self.timer)?;
                microhx_sys::poll(self.signal);
                return Err(e);
            }
        }
        Ok(())
    }
}

pub fn sleep_until(deadline: u64) -> Result<(), Error> {
    if ticks() >= deadline {
        return Ok(());
    }
    let cached = SLEEPERS.lock().pop();
    let sleeper = match cached {
        Some(s) => s,
        None => Sleeper::create()?,
    };
    match sleeper.wait_until(deadline) {
        Ok(()) => {
            SLEEPERS.lock().push(sleeper);
            Ok(())
        }
        Err(Error::Interrupted) => {
            SLEEPERS.lock().push(sleeper);
            Err(Error::Interrupted)
        }
        Err(e) => {
            sleeper.destroy();
            Err(e)
        }
    }
}

pub fn sleep_ns(ns: u64) -> Result<(), Error> {
    sleep_until(ticks().saturating_add(ns_to_ticks(ns)))
}

pub(crate) fn locks_are_free() -> bool {
    SLEEPERS.is_free()
}

pub(crate) fn forget_sleepers() {
    SLEEPERS.lock().clear();
}
