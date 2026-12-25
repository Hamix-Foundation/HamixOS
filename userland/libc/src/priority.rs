use core::ffi::c_int;

use hxproto::proc::{self, Error as ProcError, KINDEST, LEAST_KIND, NICE_GROUP, NICE_PROCESS, NICE_USER, SELF};

use crate::errno::{self, EINVAL, EPERM, ESRCH, Errno};
use crate::job::processes;
use crate::pthread::SchedParam;
use crate::time::Timespec;
use crate::unistd::getpid;

const PRIO_PROCESS: c_int = 0;
const PRIO_PGRP: c_int = 1;
const PRIO_USER: c_int = 2;
const MOST_FAVOURED_STEPS: u32 = 7;
const SCHED_OTHER: c_int = 2;
const SLICE_NS: i64 = 10_000_000;

fn exists(pid: c_int) -> Result<(), Errno> {
    match pid {
        0 => Ok(()),
        p if p < 0 => Err(Errno(EINVAL)),
        p if p == getpid() => Ok(()),
        p => match crate::signal::kill(p, 0) {
            0 => Ok(()),
            _ if errno::get() == EPERM => Ok(()),
            _ => Err(Errno(ESRCH)),
        },
    }
}

fn scope(which: c_int, who: c_int) -> Result<(u8, u64), Errno> {
    let who = u64::from(who as u32);
    match which {
        PRIO_PROCESS => Ok((NICE_PROCESS, who)),
        PRIO_PGRP => Ok((NICE_GROUP, who)),
        PRIO_USER if who == 0 => Ok((NICE_USER, crate::cred::getuid().into())),
        PRIO_USER => Ok((NICE_USER, who)),
        _ => Err(Errno(EINVAL)),
    }
}

fn failure(e: ProcError) -> Errno {
    match e {
        ProcError::NoChild => Errno(ESRCH),
        other => Errno::from(other),
    }
}

pub(crate) fn adopt_niceness(client: &proc::Client) {
    let Ok(niceness) = client.niceness(NICE_PROCESS, SELF) else {
        return;
    };
    let steps = niceness.unsigned_abs();
    let (mut numerator, mut denominator) = (1, 1);
    for _ in 0..steps.min(if niceness < 0 { MOST_FAVOURED_STEPS } else { steps }) {
        (numerator, denominator) = match niceness < 0 {
            true => (numerator * 5, denominator * 4),
            false => (numerator * 4, denominator * 5),
        };
    }
    let _ = hxrt::cputime::scale_slices(numerator, denominator);
}

#[unsafe(no_mangle)]
pub extern "C" fn getpriority(which: c_int, who: c_int) -> c_int {
    let found = scope(which, who).and_then(|(scope, who)| processes()?.niceness(scope, who).map_err(failure));
    errno::status(found)
}

#[unsafe(no_mangle)]
pub extern "C" fn setpriority(which: c_int, who: c_int, niceness: c_int) -> c_int {
    let changed = scope(which, who).and_then(|(scope, who)| {
        let changed = processes()?.set_niceness(scope, who, niceness);
        changed.map(|()| 0).map_err(failure)
    });
    errno::status(changed)
}

fn increase_niceness(increment: c_int) -> Result<c_int, Errno> {
    let client = processes()?;
    let own = client.niceness(NICE_PROCESS, SELF).map_err(failure)?;
    let wanted = own.saturating_add(increment).clamp(LEAST_KIND, KINDEST);
    client
        .set_niceness(NICE_PROCESS, SELF, wanted)
        .map(|()| wanted)
        .map_err(|_| Errno(EPERM))
}

#[unsafe(no_mangle)]
pub extern "C" fn nice(increment: c_int) -> c_int {
    errno::status(increase_niceness(increment))
}

#[unsafe(no_mangle)]
pub extern "C" fn sched_getscheduler(pid: c_int) -> c_int {
    errno::status(exists(pid).map(|()| SCHED_OTHER))
}

fn plain(param: *const SchedParam) -> Result<c_int, Errno> {
    match unsafe { param.as_ref() } {
        Some(param) if param.sched_priority == 0 => Ok(0),
        Some(_) => Err(Errno(EPERM)),
        None => Err(Errno(EINVAL)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sched_setscheduler(pid: c_int, policy: c_int, param: *const SchedParam) -> c_int {
    errno::status(exists(pid).and_then(|()| match policy {
        SCHED_OTHER => plain(param).map(|_| SCHED_OTHER),
        1 | 3 => Err(Errno(EPERM)),
        _ => Err(Errno(EINVAL)),
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sched_setparam(pid: c_int, param: *const SchedParam) -> c_int {
    errno::status(exists(pid).and_then(|()| plain(param)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sched_getparam(pid: c_int, param: *mut SchedParam) -> c_int {
    let read = exists(pid).and_then(|()| {
        let out = unsafe { param.as_mut() }.ok_or(Errno(EINVAL))?;
        out.sched_priority = 0;
        Ok(0)
    });
    errno::status(read)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sched_rr_get_interval(pid: c_int, out: *mut Timespec) -> c_int {
    let read = exists(pid).and_then(|()| {
        let out = unsafe { out.as_mut() }.ok_or(Errno(EINVAL))?;
        *out = Timespec::from_ns(SLICE_NS);
        Ok(0)
    });
    errno::status(read)
}
