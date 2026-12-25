use core::ffi::{VaList, c_char, c_int};

use super::scan::{Input, Text, scan, scan_wide};
use super::{__stdinp, EOF, File, Stream, flush_stdout_for, with};

struct Buffered<'a>(&'a mut Stream);

impl Input for Buffered<'_> {
    fn peek(&mut self) -> Option<u8> {
        let s = &mut *self.0;
        if s.taken == s.input.len() && !s.refill().unwrap_or(false) {
            return None;
        }
        Some(s.input[s.taken])
    }

    fn bump(&mut self) {
        self.0.taken += 1;
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vfscanf(f: *mut File, fmt: *const c_char, mut args: VaList) -> c_int {
    flush_stdout_for(f);
    with(f, |s| unsafe { scan(&mut Buffered(s), fmt, &mut args) }).unwrap_or(EOF)
}

pub(super) unsafe fn scan_characters(f: *mut File, fmt: *const c_char, mut args: VaList) -> c_int {
    flush_stdout_for(f);
    with(f, |s| unsafe { scan_wide(&mut Buffered(s), fmt, &mut args) }).unwrap_or(EOF)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fscanf(f: *mut File, fmt: *const c_char, args: ...) -> c_int {
    unsafe { vfscanf(f, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vscanf(fmt: *const c_char, args: VaList) -> c_int {
    unsafe { vfscanf(__stdinp, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn scanf(fmt: *const c_char, args: ...) -> c_int {
    unsafe { vfscanf(__stdinp, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vsscanf(text: *const c_char, fmt: *const c_char, mut args: VaList) -> c_int {
    unsafe { scan(&mut Text::new(text), fmt, &mut args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sscanf(text: *const c_char, fmt: *const c_char, args: ...) -> c_int {
    unsafe { vsscanf(text, fmt, args) }
}
