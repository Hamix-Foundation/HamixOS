use alloc::vec::Vec;
use core::ffi::{CStr, VaList, c_char, c_int};
use core::sync::atomic::{AtomicI32, AtomicPtr, Ordering};

use crate::program::getprogname;
use crate::stdio::{formatted, write_stderr};
use crate::unistd::getpid;

const LOG_PRIMASK: c_int = 0x07;
const LOG_PID: c_int = 0x01;
const LOG_PERROR: c_int = 0x20;
const EVERY_PRIORITY: c_int = 0xff;

static IDENT: AtomicPtr<c_char> = AtomicPtr::new(core::ptr::null_mut());
static OPTIONS: AtomicI32 = AtomicI32::new(0);
static MASK: AtomicI32 = AtomicI32::new(EVERY_PRIORITY);

#[unsafe(no_mangle)]
pub extern "C" fn openlog(ident: *const c_char, options: c_int, _facility: c_int) {
    IDENT.store(ident.cast_mut(), Ordering::Release);
    OPTIONS.store(options, Ordering::Release);
}

#[unsafe(no_mangle)]
pub extern "C" fn closelog() {
    IDENT.store(core::ptr::null_mut(), Ordering::Release);
    OPTIONS.store(0, Ordering::Release);
}

#[unsafe(no_mangle)]
pub extern "C" fn setlogmask(mask: c_int) -> c_int {
    match mask {
        0 => MASK.load(Ordering::Acquire),
        _ => MASK.swap(mask, Ordering::AcqRel),
    }
}

fn prefix() -> Vec<u8> {
    let ident = IDENT.load(Ordering::Acquire);
    let name = match ident.is_null() {
        true => getprogname(),
        false => ident,
    };
    let mut line = unsafe { CStr::from_ptr(name) }.to_bytes().to_vec();
    if OPTIONS.load(Ordering::Acquire) & LOG_PID != 0 {
        line.extend_from_slice(alloc::format!("[{}]", getpid()).as_bytes());
    }
    line.extend_from_slice(b": ");
    line
}

fn append_visible(line: &mut Vec<u8>, text: &[u8]) {
    for &b in text.strip_suffix(b"\n").unwrap_or(text) {
        match b {
            b'\t' | b' '..=b'~' | 0x80.. => line.push(b),
            _ => line.extend_from_slice(alloc::format!("\\{b:03o}").as_bytes()),
        }
    }
    line.push(b'\n');
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vsyslog(priority: c_int, format: *const c_char, mut args: VaList) {
    if MASK.load(Ordering::Acquire) & (1 << (priority & LOG_PRIMASK)) == 0 {
        return;
    }
    let Ok(text) = (unsafe { formatted(format, &mut args) }) else {
        return;
    };
    let mut line = prefix();
    append_visible(&mut line, &text);
    hxrt::io::print(format_args!("{}", alloc::string::String::from_utf8_lossy(&line)));
    if OPTIONS.load(Ordering::Acquire) & LOG_PERROR != 0 {
        write_stderr(&line);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn syslog(priority: c_int, format: *const c_char, args: ...) {
    unsafe { vsyslog(priority, format, args) }
}
