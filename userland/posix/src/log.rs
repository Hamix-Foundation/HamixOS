use std::ffi::{CString, c_int};

use crate::{Result, c_string, ffi};

const LOG_PID: c_int = 0x01;
const LOG_PERROR: c_int = 0x20;
const FACILITY_SHIFT: c_int = 3;
const LOG_NOTICE: c_int = 5;
const LOG_USER: c_int = 1 << FACILITY_SHIFT;

pub const USER_NOTICE: c_int = LOG_USER | LOG_NOTICE;

const SEVERITIES: [&str; 8] = ["emerg", "alert", "crit", "err", "warning", "notice", "info", "debug"];
const FACILITIES: [&str; 12] = [
    "kern", "user", "mail", "daemon", "auth", "syslog", "lpr", "news", "uucp", "cron", "authpriv", "ftp",
];
const FIRST_LOCAL: usize = 16;
const LOCAL_FACILITIES: usize = 8;

fn severity(name: &str) -> Option<usize> {
    let name = match name {
        "panic" => "emerg",
        "error" => "err",
        "warn" => "warning",
        other => other,
    };
    SEVERITIES.iter().position(|known| *known == name)
}

fn facility(name: &str) -> Option<usize> {
    let local = name
        .strip_prefix("local")
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|&n| n < LOCAL_FACILITIES)
        .map(|n| FIRST_LOCAL + n);
    local.or_else(|| FACILITIES.iter().position(|known| *known == name))
}

pub fn priority(name: &str) -> Option<c_int> {
    let (facility, severity) = match name.split_once('.') {
        Some((of, level)) => (facility(of)?, severity(level)?),
        None => (facility("user")?, severity(name)?),
    };
    c_int::try_from(facility << FACILITY_SHIFT | severity).ok()
}

pub struct Log {
    _tag: CString,
}

impl Log {
    pub fn open(tag: &str, with_pid: bool, to_stderr: bool) -> Result<Self> {
        let tag = c_string(tag)?;
        let options = [(with_pid, LOG_PID), (to_stderr, LOG_PERROR)];
        let options = options.iter().filter(|(on, _)| *on).fold(0, |all, (_, bit)| all | bit);
        unsafe { ffi::openlog(tag.as_ptr(), options, LOG_USER) };
        Ok(Self { _tag: tag })
    }

    pub fn write(&self, priority: c_int, text: &str) {
        if let Ok(text) = c_string(&text.replace('\0', "?")) {
            unsafe { ffi::syslog(priority, c"%s".as_ptr(), text.as_ptr()) };
        }
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        unsafe { ffi::openlog(std::ptr::null(), 0, LOG_USER) };
    }
}
