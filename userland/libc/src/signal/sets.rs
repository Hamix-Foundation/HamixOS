use core::ffi::{c_char, c_int};

use super::{
    NSIG, SA_RESTART, SIG_BLOCK, SIG_DFL, SIG_IGN, SIG_UNBLOCK, SigAction, SigInfo, SigSet, bit, calling_thread_mask,
    checked, psignal, sigaction, sigprocmask, sigsuspend, status,
};
use crate::errno::{self, EINVAL, Errno};

const SIG_HOLD: usize = 3;
const SIG_ERR: usize = usize::MAX;

const NAMES: [&str; NSIG] = [
    "", "HUP", "INT", "QUIT", "ILL", "TRAP", "ABRT", "EMT", "FPE", "KILL", "BUS", "SEGV", "SYS", "PIPE", "ALRM",
    "TERM", "URG", "STOP", "TSTP", "CONT", "CHLD", "TTIN", "TTOU", "IO", "XCPU", "XFSZ", "VTALRM", "PROF", "WINCH",
    "INFO", "USR1", "USR2",
];

fn change_one(how: c_int, number: c_int) -> c_int {
    match checked(number) {
        Ok(n) => unsafe { sigprocmask(how, &SigSet::of(bit(n)), core::ptr::null_mut()) },
        Err(e) => status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sighold(number: c_int) -> c_int {
    change_one(SIG_BLOCK, number)
}

#[unsafe(no_mangle)]
pub extern "C" fn sigrelse(number: c_int) -> c_int {
    change_one(SIG_UNBLOCK, number)
}

fn install(number: c_int, handler: usize) -> Result<usize, Errno> {
    let new = SigAction {
        sa_handler: handler,
        sa_flags: SA_RESTART,
        sa_mask: SigSet::default(),
    };
    let mut old = SigAction {
        sa_handler: SIG_DFL,
        sa_flags: 0,
        sa_mask: SigSet::default(),
    };
    match unsafe { sigaction(number, &new, &mut old) } {
        0 => Ok(old.sa_handler),
        _ => Err(Errno(errno::get())),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn sigignore(number: c_int) -> c_int {
    status(install(number, SIG_IGN).map(drop))
}

#[unsafe(no_mangle)]
pub extern "C" fn sigpause(number: c_int) -> c_int {
    match checked(number) {
        Ok(n) => unsafe { sigsuspend(&SigSet::of(calling_thread_mask() & !bit(n))) },
        Err(e) => status(Err(e)),
    }
}

fn set(number: c_int, handler: usize) -> Result<usize, Errno> {
    let blocked = calling_thread_mask() & bit(checked(number)?) != 0;
    let old = match handler {
        SIG_HOLD => {
            let mut old = SigAction {
                sa_handler: SIG_DFL,
                sa_flags: 0,
                sa_mask: SigSet::default(),
            };
            unsafe { sigaction(number, core::ptr::null(), &mut old) };
            old.sa_handler
        }
        handler => install(number, handler)?,
    };
    match handler {
        SIG_HOLD => sighold(number),
        _ => sigrelse(number),
    };
    Ok(if blocked { SIG_HOLD } else { old })
}

#[unsafe(no_mangle)]
pub extern "C" fn sigset(number: c_int, handler: usize) -> usize {
    set(number, handler).unwrap_or_else(|e| {
        errno::set(e);
        SIG_ERR
    })
}

fn merge(out: *mut SigSet, a: *const SigSet, b: *const SigSet, join: impl Fn(u64, u64) -> u64) -> c_int {
    let merged = match unsafe { (a.as_ref(), b.as_ref()) } {
        (Some(a), Some(b)) if !out.is_null() => Ok(SigSet::of(join(a.mask(), b.mask()))),
        _ => Err(Errno(EINVAL)),
    };
    status(merged.map(|set| unsafe { out.write(set) }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigandset(out: *mut SigSet, a: *const SigSet, b: *const SigSet) -> c_int {
    merge(out, a, b, |a, b| a & b)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigorset(out: *mut SigSet, a: *const SigSet, b: *const SigSet) -> c_int {
    merge(out, a, b, |a, b| a | b)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigisemptyset(set: *const SigSet) -> c_int {
    match unsafe { set.as_ref() } {
        Some(set) => c_int::from(set.mask() == 0),
        None => status(Err(Errno(EINVAL))),
    }
}

pub(crate) fn short_name(number: c_int) -> *const c_char {
    let names: &[[u8; SIG2STR_ROOM]; NSIG] = &TERMINATED_NAMES;
    match checked(number) {
        Ok(n) => names[usize::from(n)].as_ptr().cast(),
        Err(_) => core::ptr::null(),
    }
}

const SIG2STR_ROOM: usize = 8;

pub(super) static TERMINATED_NAMES: [[u8; SIG2STR_ROOM]; NSIG] = {
    let mut names = [[0; SIG2STR_ROOM]; NSIG];
    let mut index = 0;
    while index < NSIG {
        let from = NAMES[index].as_bytes();
        let mut at = 0;
        while at < from.len() && at + 1 < SIG2STR_ROOM {
            names[index][at] = from[at];
            at += 1;
        }
        index += 1;
    }
    names
};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sig2str(number: c_int, out: *mut c_char) -> c_int {
    let Ok(n) = checked(number) else { return -1 };
    let name = NAMES[usize::from(n)];
    unsafe {
        core::ptr::copy_nonoverlapping(name.as_ptr().cast(), out, name.len());
        out.add(name.len()).write(0);
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn str2sig(name: *const c_char, out: *mut c_int) -> c_int {
    let Ok(name) = unsafe { core::ffi::CStr::from_ptr(name) }.to_str() else {
        return -1;
    };
    let numbered = name.parse().ok().filter(|&n| checked(n).is_ok());
    let known = || (1..NSIG).find(|&n| NAMES[n] == name).map(|n| n as c_int);
    match numbered.or_else(known) {
        Some(number) => {
            unsafe { out.write(number) };
            0
        }
        None => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn psiginfo(info: *const SigInfo, prefix: *const c_char) {
    if let Some(info) = unsafe { info.as_ref() } {
        unsafe { psignal(info.si_signo, prefix) };
    }
}
