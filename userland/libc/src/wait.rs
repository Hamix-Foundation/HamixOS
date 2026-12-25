use core::ffi::c_int;

use hxproto::proc::signal::{SIGCHLD, SIGKILL};
use hxproto::proc::{
    ANY_CHILD, CONTINUED, ChildReport, EXITED, FAULTED, REPORT_CONTINUED, REPORT_ENDED, REPORT_STOPPED, SELF, SIGNALED,
    STOPPED,
};

use crate::errno::{self, EINTR, EINVAL, Errno};
use crate::interrupt::{self, Attention};
use crate::resource::Rusage;
use crate::signal::SigInfo;
use crate::state;

pub const WNOHANG: c_int = 1;
pub const WUNTRACED: c_int = 2;
pub const WCONTINUED: c_int = 4;
pub const WNOWAIT: c_int = 8;
pub const WEXITED: c_int = 16;
const OPTIONS: c_int = WNOHANG | WUNTRACED | WCONTINUED;
const REPORTS: c_int = WUNTRACED | WCONTINUED | WEXITED;
const P_PID: c_int = 0;
const P_PGID: c_int = 2;
const P_ALL: c_int = 7;
const STOPPED_STATUS: c_int = 0o177;
const CONTINUED_STATUS: c_int = 0x13;
const STATUS_MASK: i64 = 0xff;
const SIGNAL_MASK: i64 = 0x7f;

pub(crate) fn encode(how: u8, code: i64) -> c_int {
    match how {
        EXITED => ((code & STATUS_MASK) as c_int) << 8,
        FAULTED | SIGNALED => (code & SIGNAL_MASK) as c_int,
        STOPPED => ((code & SIGNAL_MASK) as c_int) << 8 | STOPPED_STATUS,
        CONTINUED => CONTINUED_STATUS,
        _ => c_int::from(SIGKILL),
    }
}

fn forget(pid: u64) {
    let child = state::lock().ok().and_then(|mut s| {
        let children = &mut s.processes().ok()?.children;
        let at = children.iter().position(|c| c.pid == pid)?;
        Some(children.swap_remove(at))
    });
    if let Some(child) = child {
        child.lent.into_iter().for_each(state::release);
    }
}

#[derive(Clone, Copy)]
enum Target {
    Child(u64),
    Group(u64),
}

fn target(pid: c_int) -> Target {
    match pid {
        -1 => Target::Child(ANY_CHILD),
        0 => Target::Group(SELF),
        p if p > 0 => Target::Child(p.unsigned_abs().into()),
        p => Target::Group(p.unsigned_abs().into()),
    }
}

fn reported(options: c_int) -> u8 {
    let stopped = if options & WUNTRACED != 0 { REPORT_STOPPED } else { 0 };
    let continued = if options & WCONTINUED != 0 { REPORT_CONTINUED } else { 0 };
    let ended = if options & WEXITED != 0 { REPORT_ENDED } else { 0 };
    stopped | continued | ended
}

fn ended(report: &ChildReport) -> bool {
    !matches!(report.how, STOPPED | CONTINUED)
}

fn next_report(wanted: Target, options: c_int) -> Result<Option<ChildReport>, Errno> {
    let (service, events) = {
        let mut s = state::lock()?;
        let p = s.processes()?;
        (p.service, p.events)
    };
    let client = state::proc_client(service);
    let (pid, group) = match wanted {
        Target::Child(pid) => (pid, false),
        Target::Group(group) => (group, true),
    };
    let keep = options & WNOWAIT != 0;
    let mut before = interrupt::caught();
    let _attention = Attention::on(events);
    loop {
        match client.report_child(pid, group, reported(options), keep)? {
            Some(report) => {
                if ended(&report) && !keep {
                    forget(report.pid);
                }
                return Ok(Some(report));
            }
            None if options & WNOHANG != 0 => return Ok(None),
            None => {
                if !interrupt::since(before) {
                    let _ = hxrt::sys::wait_interruptible(events);
                }
                if interrupt::fails_since(&mut before) {
                    return Err(Errno(EINTR));
                }
            }
        }
    }
}

fn wait_for(pid: c_int, status: *mut c_int, options: c_int, usage: *mut Rusage) -> Result<c_int, Errno> {
    if options & !OPTIONS != 0 {
        return Err(Errno(EINVAL));
    }
    let Some(report) = next_report(target(pid), options | WEXITED)? else {
        return Ok(0);
    };
    unsafe {
        if !status.is_null() {
            status.write(encode(report.how, report.code));
        }
        if !usage.is_null() {
            usage.write(Rusage::spent(report.cpu_us));
        }
    }
    Ok(report.pid as c_int)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int {
    crate::pthread::testcancel();
    errno::status(wait_for(pid, status, options, core::ptr::null_mut()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wait(status: *mut c_int) -> c_int {
    crate::pthread::testcancel();
    errno::status(wait_for(-1, status, 0, core::ptr::null_mut()))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wait3(status: *mut c_int, options: c_int, usage: *mut Rusage) -> c_int {
    unsafe { wait4(-1, status, options, usage) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wait4(pid: c_int, status: *mut c_int, options: c_int, usage: *mut Rusage) -> c_int {
    crate::pthread::testcancel();
    errno::status(wait_for(pid, status, options, usage))
}

fn named(kind: c_int, id: i64) -> Result<Target, Errno> {
    let positive = u64::try_from(id).ok().filter(|&id| id > 0);
    match (kind, positive) {
        (P_ALL, _) => Ok(Target::Child(ANY_CHILD)),
        (P_PID, Some(pid)) => Ok(Target::Child(pid)),
        (P_PGID, Some(group)) => Ok(Target::Group(group)),
        (P_PGID, None) if id == 0 => Ok(Target::Group(SELF)),
        _ => Err(Errno(EINVAL)),
    }
}

fn described(kind: c_int, id: i64, options: c_int) -> Result<SigInfo, Errno> {
    if options & !(OPTIONS | WNOWAIT | WEXITED) != 0 || options & REPORTS == 0 {
        return Err(Errno(EINVAL));
    }
    Ok(match next_report(named(kind, id)?, options)? {
        Some(report) => SigInfo::of_child(SIGCHLD, &report),
        None => SigInfo::empty(),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn waitid(kind: c_int, id: i64, info: *mut SigInfo, options: c_int) -> c_int {
    crate::pthread::testcancel();
    errno::status(described(kind, id, options).map(|found| {
        if !info.is_null() {
            unsafe { info.write(found) };
        }
        0
    }))
}

#[repr(C)]
pub struct WaitedUsage {
    own: Rusage,
    children: Rusage,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wait6(
    kind: c_int,
    id: i64,
    status: *mut c_int,
    options: c_int,
    usage: *mut WaitedUsage,
    info: *mut SigInfo,
) -> c_int {
    crate::pthread::testcancel();
    if options & !(OPTIONS | WNOWAIT | WEXITED) != 0 || options & REPORTS == 0 {
        return errno::status(Err(Errno(EINVAL)));
    }
    let found = named(kind, id).and_then(|wanted| next_report(wanted, options));
    errno::status(found.map(|report| {
        let Some(report) = report else {
            return 0;
        };
        unsafe {
            if !status.is_null() {
                status.write(encode(report.how, report.code));
            }
            if !usage.is_null() {
                usage.write(WaitedUsage {
                    own: Rusage::spent(report.cpu_us),
                    children: Rusage::spent(0),
                });
            }
            if !info.is_null() {
                info.write(SigInfo::of_child(SIGCHLD, &report));
            }
        }
        report.pid as c_int
    }))
}
