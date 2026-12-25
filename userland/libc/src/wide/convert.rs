use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long, c_ulong};
use core::ptr;

use crate::errno::{self, ENOMEM, Errno};
use crate::stdlib::{parse_float, strtoll, strtoull};
use crate::time::Tm;

use super::{WChar, length};

struct Narrow {
    bytes: Vec<u8>,
}

impl Narrow {
    unsafe fn ascii_prefix(text: *const WChar) -> Option<Self> {
        let mut bytes = Vec::new();
        let mut i = 0;
        loop {
            let c = unsafe { *text.add(i) };
            if c == 0 || c >= 0x80 {
                break;
            }
            bytes.try_reserve(1).ok()?;
            bytes.push(c as u8);
            i += 1;
        }
        bytes.try_reserve(1).ok()?;
        bytes.push(0);
        Some(Self { bytes })
    }

    fn as_ptr(&self) -> *const c_char {
        self.bytes.as_ptr().cast()
    }
}

unsafe fn parsed<T: Default>(
    text: *const WChar,
    end: *mut *mut WChar,
    parse: impl FnOnce(*const c_char, *mut *mut c_char) -> T,
) -> T {
    let Some(narrow) = (unsafe { Narrow::ascii_prefix(text) }) else {
        errno::set(Errno(ENOMEM));
        if !end.is_null() {
            unsafe { *end = text.cast_mut() };
        }
        return T::default();
    };
    let mut stop: *mut c_char = ptr::null_mut();
    let value = parse(narrow.as_ptr(), &mut stop);
    if !end.is_null() {
        let consumed = (stop as usize).saturating_sub(narrow.as_ptr() as usize);
        unsafe { *end = text.add(consumed).cast_mut() };
    }
    value
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstoll(text: *const WChar, end: *mut *mut WChar, base: c_int) -> i64 {
    unsafe { parsed(text, end, |t, e| strtoll(t, e, base)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstoull(text: *const WChar, end: *mut *mut WChar, base: c_int) -> u64 {
    unsafe { parsed(text, end, |t, e| strtoull(t, e, base)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstol(text: *const WChar, end: *mut *mut WChar, base: c_int) -> c_long {
    unsafe { wcstoll(text, end, base) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstoul(text: *const WChar, end: *mut *mut WChar, base: c_int) -> c_ulong {
    unsafe { wcstoull(text, end, base) }
}

pub(crate) unsafe fn parse_wide_float<F: hxmath::Float>(text: *const WChar, end: *mut *mut WChar) -> Option<F> {
    unsafe { parsed(text, end, |t, e| parse_float(t, e)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstod(text: *const WChar, end: *mut *mut WChar) -> f64 {
    unsafe { parse_wide_float(text, end) }.unwrap_or(0.0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstof(text: *const WChar, end: *mut *mut WChar) -> f32 {
    unsafe { parse_wide_float(text, end) }.unwrap_or(0.0)
}

pub(crate) fn to_utf8(text: &[WChar]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for &c in text {
        let ch = char::from_u32(c)?;
        let mut buf = [0u8; 4];
        let encoded = ch.encode_utf8(&mut buf).as_bytes();
        out.try_reserve(encoded.len()).ok()?;
        out.extend_from_slice(encoded);
    }
    out.try_reserve(1).ok()?;
    out.push(0);
    Some(out)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsftime(out: *mut WChar, size: usize, format: *const WChar, tm: *const Tm) -> usize {
    let format = unsafe { core::slice::from_raw_parts(format, length(format)) };
    let Some(narrow_format) = to_utf8(format) else {
        return 0;
    };
    let mut narrow = Vec::new();
    if narrow.try_reserve_exact(size.saturating_mul(4).max(1)).is_err() {
        return 0;
    }
    narrow.resize(narrow.capacity(), 0u8);
    let written = unsafe {
        crate::time::strftime(
            narrow.as_mut_ptr().cast(),
            narrow.len(),
            narrow_format.as_ptr().cast(),
            tm,
        )
    };
    if written == 0 && !narrow_format.starts_with(b"\0") {
        return 0;
    }
    let Ok(text) = core::str::from_utf8(&narrow[..written]) else {
        return 0;
    };
    let mut count = 0;
    for ch in text.chars() {
        if count + 1 >= size {
            return 0;
        }
        unsafe { *out.add(count) = ch as WChar };
        count += 1;
    }
    if size == 0 {
        return 0;
    }
    unsafe { *out.add(count) = 0 };
    count
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstoimax(text: *const WChar, end: *mut *mut WChar, base: c_int) -> i64 {
    unsafe { wcstoll(text, end, base) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcstoumax(text: *const WChar, end: *mut *mut WChar, base: c_int) -> u64 {
    unsafe { wcstoull(text, end, base) }
}
