use std::ffi::c_int;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::{Result, check, ffi};

pub const SIGHUP: i32 = 1;
pub const SIGINT: i32 = 2;
pub const SIGQUIT: i32 = 3;
pub const SIGKILL: i32 = 9;
pub const SIGPIPE: i32 = 13;
pub const SIGALRM: i32 = 14;
pub const SIGTERM: i32 = 15;
pub const SIGSTOP: i32 = 17;
pub const SIGTSTP: i32 = 18;
pub const SIGCONT: i32 = 19;
pub const SIGCHLD: i32 = 20;
pub const SIGTTIN: i32 = 21;
pub const SIGTTOU: i32 = 22;
pub const SIGWINCH: i32 = 28;
pub const COUNT: i32 = 32;

const SIG_DFL: usize = 0;
const SIG_IGN: usize = 1;
const SA_RESTART: c_int = 0x0002;

const NAMES: [&str; COUNT as usize] = [
    "", "HUP", "INT", "QUIT", "ILL", "TRAP", "ABRT", "EMT", "FPE", "KILL", "BUS", "SEGV", "SYS", "PIPE", "ALRM",
    "TERM", "URG", "STOP", "TSTP", "CONT", "CHLD", "TTIN", "TTOU", "IO", "XCPU", "XFSZ", "VTALRM", "PROF", "WINCH",
    "INFO", "USR1", "USR2",
];

pub fn name(number: i32) -> Option<&'static str> {
    usize::try_from(number)
        .ok()
        .and_then(|n| NAMES.get(n))
        .copied()
        .filter(|n| !n.is_empty())
}

pub fn number(name: &str) -> Option<i32> {
    if let Ok(n) = name.parse::<i32>() {
        return (0..COUNT).contains(&n).then_some(n);
    }
    let upper = name.to_ascii_uppercase();
    let bare = upper.strip_prefix("SIG").unwrap_or(&upper);
    NAMES
        .iter()
        .position(|&n| !n.is_empty() && n == bare)
        .and_then(|i| i32::try_from(i).ok())
}

pub fn describe(number: i32) -> String {
    let text = unsafe { ffi::strsignal(number) };
    match text.is_null() {
        true => format!("Signal {number}"),
        false => unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy().into_owned(),
    }
}

static PENDING: AtomicU32 = AtomicU32::new(0);

extern "C" fn record(number: c_int) {
    if (0..COUNT).contains(&number) {
        PENDING.fetch_or(1 << number, Ordering::SeqCst);
    }
}

fn install(number: i32, handler: usize) -> Result<()> {
    let mut action = ffi::SigAction {
        handler,
        flags: SA_RESTART,
        mask: ffi::SigSet::default(),
    };
    unsafe { ffi::sigemptyset(&mut action.mask) };
    check(unsafe { ffi::sigaction(number, &action, std::ptr::null_mut()) }).map(drop)
}

pub fn ignore(number: i32) -> Result<()> {
    install(number, SIG_IGN)
}

pub fn default(number: i32) -> Result<()> {
    install(number, SIG_DFL)
}

pub fn catch(number: i32) -> Result<()> {
    install(number, record as extern "C" fn(c_int) as usize)
}

pub fn take_pending() -> u32 {
    PENDING.swap(0, Ordering::SeqCst)
}
