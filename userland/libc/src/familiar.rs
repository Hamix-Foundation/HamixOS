use core::ffi::{c_char, c_int};

use crate::wide::WChar;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tmpnam_r(out: *mut c_char) -> *mut c_char {
    match out.is_null() {
        true => out,
        false => unsafe { crate::temp::tmpnam(out) },
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstoq(text: *const WChar, end: *mut *mut WChar, base: c_int) -> i64 {
    unsafe { crate::wide::wcstoll(text, end, base) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstouq(text: *const WChar, end: *mut *mut WChar, base: c_int) -> u64 {
    unsafe { crate::wide::wcstoull(text, end, base) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcswcs(text: *const WChar, needle: *const WChar) -> *mut WChar {
    unsafe { crate::wide::wcsstr(text, needle) }
}

#[unsafe(no_mangle)]
pub extern "C" fn isnumber(c: c_int) -> c_int {
    crate::ctype::isdigit(c)
}

#[unsafe(no_mangle)]
pub extern "C" fn ishexnumber(c: c_int) -> c_int {
    crate::ctype::isxdigit(c)
}
