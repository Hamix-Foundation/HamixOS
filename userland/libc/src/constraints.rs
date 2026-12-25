use core::ffi::{CStr, c_char, c_int, c_void};
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::errno::{E2BIG, EINVAL, ERANGE};
use crate::program::getprogname;

const RSIZE_MAX: usize = usize::MAX >> 1;

pub type Handler = unsafe extern "C" fn(*const c_char, *mut c_void, c_int);

static HANDLER: AtomicUsize = AtomicUsize::new(0);

#[unsafe(no_mangle)]
pub extern "C" fn set_constraint_handler_s(handler: Option<Handler>) -> Option<Handler> {
    let wanted = handler.map_or(0, |handler| handler as usize);
    let before = HANDLER.swap(wanted, Ordering::AcqRel);
    unsafe { core::mem::transmute::<usize, Option<Handler>>(before) }
}

fn violated(message: &CStr, error: c_int) -> c_int {
    let handler = HANDLER.load(Ordering::Acquire);
    if let Some(handler) = unsafe { core::mem::transmute::<usize, Option<Handler>>(handler) } {
        unsafe { handler(message.as_ptr(), core::ptr::null_mut(), error) };
    }
    error
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn abort_handler_s(message: *const c_char, _object: *mut c_void, _error: c_int) {
    let text = |p: *const c_char| match p.is_null() {
        true => &b""[..],
        false => unsafe { CStr::from_ptr(p) }.to_bytes(),
    };
    for part in [text(getprogname()), b": ", text(message), b"\n"] {
        unsafe { crate::unistd::write(2, part.as_ptr().cast(), part.len()) };
    }
    crate::stdlib::abort()
}

#[unsafe(no_mangle)]
pub extern "C" fn ignore_handler_s(_message: *const c_char, _object: *mut c_void, _error: c_int) {}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn memset_s(out: *mut c_void, room: usize, byte: c_int, count: usize) -> c_int {
    if out.is_null() {
        return violated(c"memset_s : s is NULL", EINVAL);
    }
    if room > RSIZE_MAX {
        return violated(c"memset_s : smax > RSIZE_MAX", E2BIG);
    }
    for i in 0..count.min(room) {
        unsafe { out.cast::<u8>().add(i).write_volatile(byte as u8) };
    }
    match count {
        n if n > RSIZE_MAX => violated(c"memset_s : n > RSIZE_MAX", E2BIG),
        n if n > room => violated(c"memset_s : n > smax", ERANGE),
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strnlen_s(text: *const c_char, most: usize) -> usize {
    match text.is_null() {
        true => 0,
        false => unsafe { crate::string::strnlen(text, most) },
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn explicit_memset(out: *mut c_void, byte: c_int, count: usize) -> *mut c_void {
    for i in 0..count {
        unsafe { out.cast::<u8>().add(i).write_volatile(byte as u8) };
    }
    out
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn consttime_memequal(a: *const c_void, b: *const c_void, count: usize) -> c_int {
    c_int::from(unsafe { crate::textual::timingsafe_bcmp(a, b, count) } == 0)
}
