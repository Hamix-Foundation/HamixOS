use alloc::sync::Arc;
use core::ffi::{c_int, c_void};
use core::sync::atomic::{AtomicBool, Ordering};

use hxrt::ipc::Notification;
use hxrt::space;
use hxrt::sys::abi::{CPtr, ObjectType};
use hxrt::sys::invoke::{TimerState, timer_arm, timer_cancel, timer_read, timer_set_notification};
use hxrt::time;

use crate::errno::{self, EAGAIN, EINVAL, Errno};
use crate::pthread::{PthreadAttr, PthreadT, pthread_create, pthread_detach};
use crate::spin::Spin;
use crate::time::{ClockId, TIMER_ABSTIME, Timespec, is_monotonic, is_realtime, realtime_at_zero};

pub const SIGEV_NONE: c_int = 0;
pub const SIGEV_SIGNAL: c_int = 1;
pub const SIGEV_THREAD: c_int = 2;
pub const TIMER_MAX: usize = 32;
const FIRST_BADGE_BIT: u32 = 2;
pub const BADGES: usize = ((1 << TIMER_MAX) - 1) << FIRST_BADGE_BIT;
const GENERATION_SHIFT: u32 = 8;
const INDEX_MASK: usize = (1 << GENERATION_SHIFT) - 1;
const DELAYTIMER_MAX: u64 = c_int::MAX as u64;

pub type TimerT = usize;
type NotifyFunction = extern "C" fn(usize);

#[repr(C)]
pub struct SigEvent {
    pub(crate) sigev_notify: c_int,
    pub(crate) sigev_signo: c_int,
    pub(crate) sigev_value: usize,
    pub(crate) function: Option<NotifyFunction>,
    pub(crate) attributes: *const PthreadAttr,
    spare: [usize; 6],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Itimerspec {
    pub it_interval: Timespec,
    pub it_value: Timespec,
}

struct Watcher {
    signal: Notification,
    deleted: AtomicBool,
    function: NotifyFunction,
    value: usize,
}

enum Delivery {
    Nothing,
    Signal(u8),
    Thread(Arc<Watcher>),
}

struct Entry {
    timer: CPtr,
    notify: Notification,
    delivery: Delivery,
    value: usize,
    realtime: bool,
    interval: u64,
    unclaimed: u64,
    overrun: u64,
    generation: usize,
}

static TIMERS: Spin<[Option<Entry>; TIMER_MAX]> = Spin::new([const { None }; TIMER_MAX]);
static GENERATIONS: Spin<[usize; TIMER_MAX]> = Spin::new([0; TIMER_MAX]);

fn badge_of(index: usize) -> usize {
    1 << (FIRST_BADGE_BIT as usize + index)
}

fn handle(index: usize, generation: usize) -> TimerT {
    (generation << GENERATION_SHIFT) | (index + 1)
}

fn index_of(timer: TimerT) -> Result<usize, Errno> {
    let index = (timer & INDEX_MASK)
        .checked_sub(1)
        .filter(|&i| i < TIMER_MAX)
        .ok_or(Errno(EINVAL))?;
    let live = TIMERS.with(|t| {
        t[index]
            .as_ref()
            .is_some_and(|e| e.generation == timer >> GENERATION_SHIFT)
    });
    live.then_some(index).ok_or(Errno(EINVAL))
}

pub fn fired(badge: usize) {
    let mut raised = alloc::vec::Vec::new();
    TIMERS.with(|timers| {
        for (index, slot) in timers.iter_mut().enumerate() {
            let Some(entry) = slot.as_mut().filter(|_| badge & badge_of(index) != 0) else {
                continue;
            };
            if read_state(entry).is_err() {
                continue;
            }
            let fresh = core::mem::take(&mut entry.unclaimed);
            if fresh == 0 {
                continue;
            }
            if let Delivery::Signal(number) = entry.delivery {
                raised.push((index, number, entry.value, fresh));
            }
        }
    });
    for (index, number, value, fresh) in raised {
        let coalesced = crate::signal::raise_from_timer(number, value);
        TIMERS.with(|timers| {
            if let Some(entry) = timers[index].as_mut() {
                entry.overrun = match coalesced {
                    true => entry.overrun + fresh,
                    false => fresh - 1,
                }
                .min(DELAYTIMER_MAX);
            }
        });
    }
}

extern "C" fn watch(argument: *mut c_void) -> *mut c_void {
    let watcher = unsafe { Arc::from_raw(argument as *const Watcher) };
    loop {
        watcher.signal.wait();
        if watcher.deleted.load(Ordering::Acquire) {
            let _ = watcher.signal.destroy();
            return core::ptr::null_mut();
        }
        (watcher.function)(watcher.value);
    }
}

fn start_watcher(
    function: NotifyFunction,
    value: usize,
    attributes: *const PthreadAttr,
) -> Result<Arc<Watcher>, Errno> {
    let signal = Notification::new().map_err(|_| Errno(EAGAIN))?;
    let watcher = Arc::new(Watcher {
        signal,
        deleted: AtomicBool::new(false),
        function,
        value,
    });
    let argument = Arc::into_raw(watcher.clone()) as *mut c_void;
    let mut thread: PthreadT = 0;
    match unsafe { pthread_create(&mut thread, attributes, watch, argument) } {
        0 => {
            unsafe { pthread_detach(thread) };
            Ok(watcher)
        }
        _ => {
            drop(unsafe { Arc::from_raw(argument as *const Watcher) });
            let _ = signal.destroy();
            Err(Errno(EAGAIN))
        }
    }
}

fn delivery_of(event: Option<&SigEvent>) -> Result<(Delivery, usize), Errno> {
    let Some(event) = event else {
        return Ok((Delivery::Signal(hxproto::proc::signal::SIGALRM), 0));
    };
    match event.sigev_notify {
        SIGEV_NONE => Ok((Delivery::Nothing, event.sigev_value)),
        SIGEV_SIGNAL => {
            let number = u8::try_from(event.sigev_signo)
                .ok()
                .filter(|&n| hxproto::proc::signal::is_valid(n))
                .ok_or(Errno(EINVAL))?;
            Ok((Delivery::Signal(number), event.sigev_value))
        }
        SIGEV_THREAD => {
            let function = event.function.ok_or(Errno(EINVAL))?;
            let watcher = start_watcher(function, event.sigev_value, event.attributes)?;
            Ok((Delivery::Thread(watcher), event.sigev_value))
        }
        _ => Err(Errno(EINVAL)),
    }
}

fn notification_for(index: usize, delivery: &Delivery) -> Result<Notification, Errno> {
    match delivery {
        Delivery::Nothing => Notification::new().map_err(|_| Errno(EAGAIN)),
        Delivery::Signal(_) => {
            let bound = crate::signal::bound_notification()?;
            bound.mint(badge_of(index)).map_err(|_| Errno(EAGAIN))
        }
        Delivery::Thread(watcher) => watcher.signal.mint(1).map_err(|_| Errno(EAGAIN)),
    }
}

fn retire(delivery: Delivery) {
    if let Delivery::Thread(watcher) = delivery {
        watcher.deleted.store(true, Ordering::Release);
        watcher.signal.signal();
    }
}

fn create(clock: ClockId, event: Option<&SigEvent>) -> Result<TimerT, Errno> {
    if !is_realtime(clock) && !is_monotonic(clock) {
        return Err(Errno(EINVAL));
    }
    let index = TIMERS
        .with(|t| t.iter().position(Option::is_none))
        .ok_or(Errno(EAGAIN))?;
    let (delivery, value) = delivery_of(event)?;
    let notify = match notification_for(index, &delivery) {
        Ok(n) => n,
        Err(e) => {
            retire(delivery);
            return Err(e);
        }
    };
    let built = space::create(ObjectType::Timer, 0)
        .map_err(|_| Errno(EAGAIN))
        .and_then(|timer| {
            timer_set_notification(timer, notify.0).map(|()| timer).map_err(|_| {
                let _ = space::destroy(timer);
                Errno(EAGAIN)
            })
        });
    let timer = match built {
        Ok(timer) => timer,
        Err(e) => {
            let _ = notify.destroy();
            retire(delivery);
            return Err(e);
        }
    };
    let generation = GENERATIONS.with(|g| {
        g[index] = (g[index] + 1) & (usize::MAX >> GENERATION_SHIFT);
        g[index]
    });
    let entry = Entry {
        timer,
        notify,
        delivery,
        value,
        realtime: is_realtime(clock),
        interval: 0,
        unclaimed: 0,
        overrun: 0,
        generation,
    };
    let placed = TIMERS.with(|t| match t[index].is_none() {
        true => {
            t[index] = Some(entry);
            None
        }
        false => Some(entry),
    });
    match placed {
        None => Ok(handle(index, generation)),
        Some(lost) => {
            discard(lost);
            Err(Errno(EAGAIN))
        }
    }
}

fn discard(entry: Entry) {
    let _ = timer_cancel(entry.timer);
    let _ = space::destroy(entry.timer);
    let _ = entry.notify.destroy();
    retire(entry.delivery);
}

pub(crate) fn ticks_of(ns: i64) -> u64 {
    time::ns_to_ticks(u64::try_from(ns).unwrap_or(0))
}

pub(crate) fn timespec_of_ticks(ticks: u64) -> Timespec {
    Timespec::from_ns(i64::try_from(time::ticks_to_ns(ticks)).unwrap_or(i64::MAX))
}

pub(crate) fn deadline_of(clock_realtime: bool, flags: c_int, value: Timespec) -> Result<u64, Errno> {
    let ns = value.to_ns()?;
    if flags & TIMER_ABSTIME == 0 {
        return Ok(time::ticks().saturating_add(ticks_of(ns)).max(1));
    }
    let offset = if clock_realtime { realtime_at_zero()? } else { 0 };
    Ok(ticks_of(ns.saturating_sub(offset)).max(1))
}

fn read_state(entry: &mut Entry) -> Result<TimerState, Errno> {
    let state = timer_read(entry.timer).map_err(|_| Errno(EINVAL))?;
    entry.unclaimed = entry.unclaimed.saturating_add(state.expirations);
    Ok(state)
}

fn current(entry: &mut Entry) -> Result<Itimerspec, Errno> {
    let state = read_state(entry)?;
    let left = match state.armed {
        true => state.deadline.saturating_sub(time::ticks()).max(1),
        false => 0,
    };
    Ok(Itimerspec {
        it_interval: timespec_of_ticks(entry.interval),
        it_value: timespec_of_ticks(left),
    })
}

fn set(timer: TimerT, flags: c_int, value: &Itimerspec) -> Result<Itimerspec, Errno> {
    let index = index_of(timer)?;
    let interval = time::period_of(ticks_of(value.it_interval.to_ns()?));
    let disarm = value.it_value.to_ns()? == 0;
    TIMERS.with(|t| {
        let entry = t[index].as_mut().ok_or(Errno(EINVAL))?;
        let old = current(entry)?;
        let armed = match disarm {
            true => timer_cancel(entry.timer).map(drop),
            false => timer_arm(
                entry.timer,
                deadline_of(entry.realtime, flags, value.it_value)?,
                interval,
            ),
        };
        armed.map_err(|_| Errno(EINVAL))?;
        let _ = timer_read(entry.timer);
        entry.unclaimed = 0;
        entry.interval = if disarm { 0 } else { interval };
        Ok(old)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timer_create(clock: ClockId, event: *const SigEvent, out: *mut TimerT) -> c_int {
    if out.is_null() {
        return errno::status(Err(Errno(EINVAL)));
    }
    match create(clock, unsafe { event.as_ref() }) {
        Ok(timer) => {
            unsafe { out.write(timer) };
            0
        }
        Err(e) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn timer_delete(timer: TimerT) -> c_int {
    let removed = index_of(timer).map(|index| TIMERS.with(|t| t[index].take()));
    match removed {
        Ok(Some(entry)) => {
            discard(entry);
            0
        }
        Ok(None) => errno::status(Err(Errno(EINVAL))),
        Err(e) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timer_settime(
    timer: TimerT,
    flags: c_int,
    value: *const Itimerspec,
    old: *mut Itimerspec,
) -> c_int {
    let Some(value) = (unsafe { value.as_ref() }) else {
        return errno::status(Err(Errno(EINVAL)));
    };
    match set(timer, flags, value) {
        Ok(previous) => {
            if let Some(old) = unsafe { old.as_mut() } {
                *old = previous;
            }
            0
        }
        Err(e) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timer_gettime(timer: TimerT, out: *mut Itimerspec) -> c_int {
    let read =
        index_of(timer).and_then(|index| TIMERS.with(|t| t[index].as_mut().ok_or(Errno(EINVAL)).and_then(current)));
    match (read, unsafe { out.as_mut() }) {
        (Ok(value), Some(out)) => {
            *out = value;
            0
        }
        (Ok(_), None) => errno::status(Err(Errno(EINVAL))),
        (Err(e), _) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn timer_getoverrun(timer: TimerT) -> c_int {
    match index_of(timer).and_then(|index| TIMERS.with(|t| t[index].as_ref().map(|e| e.overrun).ok_or(Errno(EINVAL)))) {
        Ok(overrun) => c_int::try_from(overrun).unwrap_or(c_int::MAX),
        Err(e) => errno::status(Err(e)),
    }
}

const SIGEVENT_BYTES: usize = 80;
const _: () = assert!(size_of::<SigEvent>() == SIGEVENT_BYTES);
const _: () = assert!(TIMER_MAX + FIRST_BADGE_BIT as usize <= usize::BITS as usize);

pub(crate) fn is_quiet() -> bool {
    TIMERS.is_free() && GENERATIONS.is_free()
}

pub(crate) fn forget_all() {
    TIMERS.with(|timers| timers.iter_mut().for_each(|t| core::mem::forget(t.take())));
}
