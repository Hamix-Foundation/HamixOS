use core::cell::Cell;

use hxproto::{Cap, vfs};
use hxrt::ipc::Notification;
use hxrt::sys::abi::CPtr;

use crate::errno::{EAGAIN, EINTR, Errno};
use crate::signal::{self, Interrupted};
use crate::{park, pthread, state};

const FRUITLESS_WAKES: u32 = 3;

#[thread_local]
static CAUGHT: Cell<u64> = Cell::new(0);
#[thread_local]
static ALERT: Cell<CPtr> = Cell::new(0);

pub(crate) fn signal_caught() {
    CAUGHT.set(CAUGHT.get() + 1);
    if ALERT.get() != 0 {
        Notification(ALERT.get()).signal();
    }
}

pub(crate) fn caught() -> u64 {
    CAUGHT.get()
}

pub(crate) struct Attention {
    previous: CPtr,
}

impl Attention {
    pub fn on(signal: CPtr) -> Self {
        Self {
            previous: ALERT.replace(signal),
        }
    }
}

impl Drop for Attention {
    fn drop(&mut self) {
        ALERT.set(self.previous);
    }
}

pub(crate) fn may_happen() -> bool {
    !hxrt::signal::on_main_thread() || signal::catches_any()
}

pub(crate) fn since(before: u64) -> bool {
    pthread::testcancel();
    caught() != before
}

fn fails_after(before: &mut u64) -> bool {
    pthread::deliver_directed();
    let changed = caught() != *before;
    *before = caught();
    changed && matches!(signal::after_interruption(), Interrupted::Fail)
}

pub(crate) fn fails_since(before: &mut u64) -> bool {
    pthread::testcancel();
    fails_after(before)
}

pub(crate) fn until_done<T>(
    file: CPtr,
    event: u16,
    mut attempt: impl FnMut(bool) -> Result<T, Errno>,
) -> Result<T, Errno> {
    if !may_happen() {
        return attempt(true);
    }
    let mut before = caught();
    let mut fruitless = 0;
    loop {
        match attempt(false) {
            Err(Errno(EAGAIN)) => {}
            outcome => return outcome,
        }
        let parker = park::current()?;
        pthread::prepare_cancellable_wait();
        let _attention = Attention::on(parker.signal);
        if fails_since(&mut before) {
            return Err(Errno(EINTR));
        }
        if state::file(file).poll(event, Some(Cap::Slot(parker.waker)))? != 0 {
            fruitless += 1;
            if fruitless == FRUITLESS_WAKES {
                return attempt(true);
            }
            continue;
        }
        parker.sleep(None)?;
    }
}

pub(crate) fn until_locked(file: &vfs::Client, wanted: vfs::FileLock, whole: bool) -> Result<(), Errno> {
    if !may_happen() {
        return Ok(file.lock(wanted, whole, true)?);
    }
    let mut before = caught();
    let parker = park::current()?;
    pthread::prepare_cancellable_wait();
    let _attention = Attention::on(parker.signal);
    let mark = 0u8;
    let ticket = &raw const mark as u64;
    while !file.await_lock(wanted, whole, ticket, Cap::Slot(parker.waker))? {
        let interrupted = pthread::cancel_pending() || {
            parker.sleep(None)?;
            pthread::cancel_pending() || fails_after(&mut before)
        };
        let waiting = file.leave_lock(ticket)?;
        pthread::testcancel();
        if !waiting {
            return Ok(file.lock(wanted, whole, false)?);
        }
        if interrupted {
            return Err(Errno(EINTR));
        }
    }
    Ok(())
}
