use core::cell::Cell;

use hxrt::space;
use hxrt::sys::abi::{CPtr, ObjectType, Rights};
use hxrt::sys::invoke::{cnode_copy, timer_arm, timer_cancel, timer_set_notification};

use crate::errno::{ENOMEM, Errno};

const CPTR_DEPTH: usize = usize::BITS as usize;

#[derive(Clone, Copy)]
pub(crate) struct Parker {
    pub signal: CPtr,
    pub waker: CPtr,
    timer: CPtr,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wake {
    Signalled,
    Expired,
    Interrupted,
}

fn send_only(signal: CPtr) -> Result<CPtr, Errno> {
    let slot = space::alloc_slot().map_err(|_| Errno(ENOMEM))?;
    let cnode = space::cnode();
    match cnode_copy(cnode, slot, CPTR_DEPTH, cnode, signal, CPTR_DEPTH, Rights::WRITE) {
        Ok(()) => Ok(slot),
        Err(_) => {
            space::free_slot(slot);
            Err(Errno(ENOMEM))
        }
    }
}

impl Parker {
    fn create() -> Result<Self, Errno> {
        let signal = space::create(ObjectType::Notification, 0).map_err(|_| Errno(ENOMEM))?;
        let timer = match space::create(ObjectType::Timer, 0) {
            Ok(t) => t,
            Err(_) => {
                let _ = space::destroy(signal);
                return Err(Errno(ENOMEM));
            }
        };
        let waker = match timer_set_notification(timer, signal)
            .map_err(|_| Errno(ENOMEM))
            .and_then(|()| send_only(signal))
        {
            Ok(w) => w,
            Err(e) => {
                let _ = space::destroy(timer);
                let _ = space::destroy(signal);
                return Err(e);
            }
        };
        Ok(Self { signal, waker, timer })
    }

    fn destroy(self) {
        let _ = space::destroy(self.waker);
        let _ = space::destroy(self.timer);
        let _ = space::destroy(self.signal);
    }

    pub fn sleep(self, deadline: Option<u64>) -> Result<Wake, Errno> {
        let expired = |d: u64| hxrt::time::ticks() >= d;
        if let Some(d) = deadline {
            if expired(d) {
                return Ok(Wake::Expired);
            }
            timer_arm(self.timer, d, 0).map_err(|_| Errno(ENOMEM))?;
        }
        let interrupted = hxrt::sys::wait_interruptible(self.signal).is_err();
        if let Some(d) = deadline {
            let _ = timer_cancel(self.timer);
            if expired(d) {
                return Ok(Wake::Expired);
            }
        }
        Ok(if interrupted {
            Wake::Interrupted
        } else {
            Wake::Signalled
        })
    }
}

#[thread_local]
static CURRENT: Cell<Option<Parker>> = Cell::new(None);

pub(crate) fn current() -> Result<Parker, Errno> {
    if let Some(p) = CURRENT.get() {
        return Ok(p);
    }
    let p = Parker::create()?;
    CURRENT.set(Some(p));
    Ok(p)
}

pub(crate) fn release() {
    if let Some(p) = CURRENT.take() {
        p.destroy();
    }
}

pub(crate) fn deadline_after_ns(ns: u64) -> u64 {
    hxrt::time::ticks().saturating_add(hxrt::time::ns_to_ticks(ns))
}
