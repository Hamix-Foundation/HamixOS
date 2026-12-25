use core::ffi::{c_char, c_int};

use crate::errno::{self, EINVAL, Errno};
use crate::stdio::{Number, float_alone, snprintf};

const TEXT_BYTES: usize = 512;
const MOST_DIGITS: c_int = 340;

static mut TEXT: [c_char; TEXT_BYTES] = [0; TEXT_BYTES];

fn text() -> &'static mut [c_char; TEXT_BYTES] {
    let text = &raw mut TEXT;
    unsafe { &mut *text }
}

fn split(formatted: &[u8]) -> (alloc::vec::Vec<u8>, i32) {
    let (mantissa, exponent) = match formatted.iter().position(|&b| b == b'e') {
        Some(at) => (&formatted[..at], &formatted[at + 1..]),
        None => (formatted, &b"0"[..]),
    };
    let digits = mantissa.iter().copied().filter(u8::is_ascii_digit).collect();
    let exponent = core::str::from_utf8(exponent)
        .ok()
        .and_then(|e| e.parse().ok())
        .unwrap_or(0);
    (digits, exponent)
}

fn render(format: &core::ffi::CStr, precision: c_int, value: f64) -> alloc::vec::Vec<u8> {
    let mut out = [0 as c_char; TEXT_BYTES];
    let length = unsafe { snprintf(out.as_mut_ptr(), TEXT_BYTES, format.as_ptr(), precision, value) };
    let length = usize::try_from(length).unwrap_or(0).min(TEXT_BYTES - 1);
    out[..length].iter().map(|c| c.to_ne_bytes()[0]).collect()
}

fn publish(digits: &[u8]) -> *mut c_char {
    let text = text();
    let length = digits.len().min(TEXT_BYTES - 1);
    text.iter_mut()
        .zip(&digits[..length])
        .for_each(|(t, &d)| *t = d as c_char);
    text[length] = 0;
    text.as_mut_ptr()
}

fn convert(value: f64, digits: Digits, point: *mut c_int, sign: *mut c_int) -> *mut c_char {
    unsafe {
        sign.write(c_int::from(value.is_sign_negative() && !value.is_nan()));
        point.write(0);
    }
    let magnitude = value.abs();
    if !magnitude.is_finite() {
        return publish(if magnitude.is_nan() { b"nan" } else { b"inf" });
    }
    let (found, exponent) = match digits {
        Digits::Significant(count) if count <= 0 => return publish(b""),
        Digits::Significant(count) => {
            let (digits, exponent) = split(&render(c"%.*e", count.min(MOST_DIGITS) - 1, magnitude));
            (digits, if magnitude == 0.0 { 0 } else { exponent + 1 })
        }
        Digits::Fraction(count) => {
            let fixed = render(c"%.*f", count.clamp(0, MOST_DIGITS / 2), magnitude);
            let whole = fixed.iter().position(|&b| b == b'.').unwrap_or(fixed.len());
            let (digits, _) = split(&fixed);
            let zeros = digits.iter().take_while(|&&b| b == b'0').count();
            match zeros == digits.len() {
                true => (digits[whole..].to_vec(), 0),
                false => (digits[zeros..].to_vec(), whole as i32 - zeros as i32),
            }
        }
    };
    unsafe { point.write(exponent) };
    publish(&found)
}

enum Digits {
    Significant(c_int),
    Fraction(c_int),
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ecvt(value: f64, count: c_int, point: *mut c_int, sign: *mut c_int) -> *mut c_char {
    convert(value, Digits::Significant(count), point, sign)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fcvt(value: f64, count: c_int, point: *mut c_int, sign: *mut c_int) -> *mut c_char {
    convert(value, Digits::Fraction(count), point, sign)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gcvt(value: f64, count: c_int, out: *mut c_char) -> *mut c_char {
    let text = render(c"%.*g", count.clamp(1, MOST_DIGITS), value);
    unsafe {
        core::ptr::copy_nonoverlapping(text.as_ptr(), out.cast::<u8>(), text.len());
        out.add(text.len()).write(0);
    }
    out
}

fn float_format(format: &[u8]) -> Option<(u8, Option<usize>)> {
    let (&conversion, rest) = format.strip_prefix(b"%")?.split_last()?;
    let precision = match rest.split_first() {
        None => None,
        Some((b'.', digits)) if digits.iter().all(u8::is_ascii_digit) => Some(digits.iter().fold(0usize, |n, d| {
            n.saturating_mul(10).saturating_add(usize::from(d - b'0'))
        })),
        Some(_) => return None,
    };
    b"aAeEfFgG".contains(&conversion).then_some((conversion, precision))
}

pub(crate) unsafe fn copy_float(out: *mut c_char, size: usize, format: *const c_char, value: impl Number) -> c_int {
    let Some((conversion, precision)) = crate::path::c_bytes(format).ok().and_then(float_format) else {
        errno::set(Errno(EINVAL));
        return -1;
    };
    let text = float_alone(value, conversion, precision);
    if let Some(room) = size.checked_sub(1) {
        let kept = text.len().min(room);
        unsafe {
            core::ptr::copy_nonoverlapping(text.as_ptr(), out.cast::<u8>(), kept);
            out.add(kept).write(0);
        }
    }
    text.len() as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strfromd(out: *mut c_char, size: usize, format: *const c_char, value: f64) -> c_int {
    unsafe { copy_float(out, size, format, value) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strfromf(out: *mut c_char, size: usize, format: *const c_char, value: f32) -> c_int {
    unsafe { copy_float(out, size, format, f64::from(value)) }
}
