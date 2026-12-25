use core::ffi::{c_int, c_uint};
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use hxproto::proc::signal::{SIGCONT, SIGKILL};
use hxproto::proc::{CONTINUED, EXITED, FAULTED, NO_SENDER, QUEUED, ReceivedSignal, SENT, SIGNALED, STOPPED};

use super::{NSIG, SI_KERNEL, SI_NOINFO, SI_QUEUE, SI_USER, proc_service};
use crate::state;

pub const CLD_EXITED: c_int = 1;
pub const CLD_KILLED: c_int = 2;
pub const CLD_STOPPED: c_int = 5;
pub const CLD_CONTINUED: c_int = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Origin {
    pub code: c_int,
    pub pid: c_int,
    pub uid: c_uint,
    pub status: c_int,
    pub value: usize,
}

impl Origin {
    pub const UNKNOWN: Self = Self::local(SI_NOINFO);

    pub const fn local(code: c_int) -> Self {
        Self {
            code,
            pid: 0,
            uid: 0,
            status: 0,
            value: 0,
        }
    }

    pub fn received(signal: &ReceivedSignal) -> Self {
        let detail = signal.code as c_int;
        let (code, status) = match signal.how {
            SENT if signal.pid == NO_SENDER => (SI_KERNEL, 0),
            SENT => (SI_USER, 0),
            QUEUED => (SI_QUEUE, 0),
            EXITED => (CLD_EXITED, detail),
            SIGNALED | FAULTED => (CLD_KILLED, detail),
            STOPPED => (CLD_STOPPED, detail),
            CONTINUED => (CLD_CONTINUED, c_int::from(SIGCONT)),
            _ => (CLD_KILLED, c_int::from(SIGKILL)),
        };
        Self {
            code,
            pid: c_int::try_from(signal.pid).unwrap_or(0),
            uid: signal.uid,
            status,
            value: if signal.how == QUEUED { signal.code as usize } else { 0 },
        }
    }

    pub fn identified(self) -> Self {
        if !matches!(self.code, SI_USER | SI_QUEUE) || self.pid != 0 {
            return self;
        }
        let own = proc_service().ok().and_then(|service| {
            let client = state::proc_client(service);
            let pid = c_int::try_from(client.getpid().ok()?).ok()?;
            Some((pid, client.credentials().ok()?.uid))
        });
        match own {
            Some((pid, uid)) => Self { pid, uid, ..self },
            None => self,
        }
    }
}

struct Slot {
    sender: AtomicU64,
    detail: AtomicU64,
    value: AtomicUsize,
}

static ORIGINS: [Slot; NSIG] = [const {
    Slot {
        sender: AtomicU64::new(0),
        detail: AtomicU64::new(0),
        value: AtomicUsize::new(0),
    }
}; NSIG];

const fn pair(high: u32, low: u32) -> u64 {
    (high as u64) << u32::BITS | low as u64
}

const fn halves(pair: u64) -> (u32, u32) {
    ((pair >> u32::BITS) as u32, pair as u32)
}

pub fn record(number: u8, origin: Origin) {
    let slot = &ORIGINS[usize::from(number)];
    slot.value.store(origin.value, Ordering::Release);
    slot.sender
        .store(pair(origin.pid.cast_unsigned(), origin.uid), Ordering::Release);
    slot.detail.store(
        pair(origin.code.cast_unsigned(), origin.status.cast_unsigned()),
        Ordering::Release,
    );
}

pub fn take(number: u8) -> Origin {
    let slot = &ORIGINS[usize::from(number)];
    let (code, status) = halves(slot.detail.swap(0, Ordering::AcqRel));
    let (pid, uid) = halves(slot.sender.swap(0, Ordering::AcqRel));
    Origin {
        code: code.cast_signed(),
        pid: pid.cast_signed(),
        uid,
        status: status.cast_signed(),
        value: slot.value.swap(0, Ordering::AcqRel),
    }
}
