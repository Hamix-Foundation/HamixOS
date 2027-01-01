use alloc::vec::Vec;
use core::ffi::{CStr, VaList, c_char, c_int};
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

use crate::stdio::write_stderr;

static NAME: AtomicPtr<c_char> = AtomicPtr::new(c"".as_ptr().cast_mut());

#[unsafe(no_mangle)]
pub static __progname: AtomicPtr<c_char> = AtomicPtr::new(c"".as_ptr().cast_mut());

#[unsafe(no_mangle)]
pub static program_invocation_name: AtomicPtr<c_char> = AtomicPtr::new(c"".as_ptr().cast_mut());

#[unsafe(no_mangle)]
pub static program_invocation_short_name: AtomicPtr<c_char> = AtomicPtr::new(c"".as_ptr().cast_mut());

pub(crate) fn full_name() -> *const c_char {
    NAME.load(Ordering::Acquire)
}

fn remember(name: *const c_char) {
    NAME.store(name.cast_mut(), Ordering::Release);
    let short = getprogname().cast_mut();
    __progname.store(short, Ordering::Release);
    program_invocation_name.store(name.cast_mut(), Ordering::Release);
    program_invocation_short_name.store(short, Ordering::Release);
}

#[unsafe(no_mangle)]
pub static mut __stack_chk_guard: usize = 0x2f8a_5c31_7e64_d90b_u64 as usize;

static GUARD_SET: AtomicUsize = AtomicUsize::new(0);

pub fn init(argv0: *const c_char) {
    if !argv0.is_null() {
        remember(argv0);
    }
    if GUARD_SET.swap(1, Ordering::AcqRel) == 0 {
        let fresh = (hxrt::random::u64() as usize) & !0xff;
        unsafe { (&raw mut __stack_chk_guard).write_volatile(fresh) };
    }
}

fn short(name: &[u8]) -> &[u8] {
    name.rsplit(|&b| b == b'/').next().unwrap_or(name)
}

#[unsafe(no_mangle)]
pub extern "C" fn getprogname() -> *const c_char {
    let full = NAME.load(Ordering::Acquire);
    let bytes = unsafe { CStr::from_ptr(full) }.to_bytes();
    let offset = bytes.len() - short(bytes).len();
    unsafe { full.add(offset) }
}

#[unsafe(no_mangle)]
pub extern "C" fn setprogname(name: *const c_char) {
    if !name.is_null() {
        remember(name);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn __stack_chk_fail() -> ! {
    write_stderr(b"stack overflow detected; terminated\n");
    crate::signal::abort_process()
}

#[unsafe(no_mangle)]
pub extern "C" fn __chk_fail() -> ! {
    write_stderr(b"buffer overflow detected; terminated\n");
    crate::signal::abort_process()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __assert(
    function: *const c_char,
    file: *const c_char,
    line: c_int,
    expression: *const c_char,
) -> ! {
    let text = |p: *const c_char| match p.is_null() {
        true => &b"?"[..],
        false => unsafe { CStr::from_ptr(p) }.to_bytes(),
    };
    let mut message = Vec::new();
    message.extend_from_slice(b"Assertion failed: (");
    message.extend_from_slice(text(expression));
    message.extend_from_slice(b"), function ");
    message.extend_from_slice(text(function));
    message.extend_from_slice(b", file ");
    message.extend_from_slice(text(file));
    message.extend_from_slice(b", line ");
    message.extend_from_slice(alloc::format!("{line}").as_bytes());
    message.extend_from_slice(b".\n");
    write_stderr(&message);
    crate::signal::abort_process()
}

unsafe fn report(code: Option<c_int>, fmt: *const c_char, args: Option<&mut VaList>) {
    crate::stdio::flush_all();
    let mut line = Vec::new();
    line.extend_from_slice(unsafe { CStr::from_ptr(getprogname()) }.to_bytes());
    line.extend_from_slice(b": ");
    if let (false, Some(args)) = (fmt.is_null(), args) {
        if let Ok(text) = unsafe { crate::stdio::formatted(fmt, args) } {
            line.extend_from_slice(&text);
        }
        if code.is_some() {
            line.extend_from_slice(b": ");
        }
    }
    if let Some(code) = code {
        line.extend_from_slice(crate::string::message(code).to_bytes());
    }
    line.push(b'\n');
    write_stderr(&line);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vwarn(fmt: *const c_char, mut args: VaList) {
    unsafe { report(Some(crate::errno::get()), fmt, Some(&mut args)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vwarnx(fmt: *const c_char, mut args: VaList) {
    unsafe { report(None, fmt, Some(&mut args)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vwarnc(code: c_int, fmt: *const c_char, mut args: VaList) {
    unsafe { report(Some(code), fmt, Some(&mut args)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn warn(fmt: *const c_char, args: ...) {
    unsafe { vwarn(fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn warnx(fmt: *const c_char, args: ...) {
    unsafe { vwarnx(fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn warnc(code: c_int, fmt: *const c_char, args: ...) {
    unsafe { vwarnc(code, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn verr(status: c_int, fmt: *const c_char, args: VaList) -> ! {
    unsafe { vwarn(fmt, args) };
    crate::stdlib::exit(status)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn verrx(status: c_int, fmt: *const c_char, args: VaList) -> ! {
    unsafe { vwarnx(fmt, args) };
    crate::stdlib::exit(status)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn verrc(status: c_int, code: c_int, fmt: *const c_char, args: VaList) -> ! {
    unsafe { vwarnc(code, fmt, args) };
    crate::stdlib::exit(status)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn err(status: c_int, fmt: *const c_char, args: ...) -> ! {
    unsafe { verr(status, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn errx(status: c_int, fmt: *const c_char, args: ...) -> ! {
    unsafe { verrx(status, fmt, args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn errc(status: c_int, code: c_int, fmt: *const c_char, args: ...) -> ! {
    unsafe { verrc(status, code, fmt, args) }
}
