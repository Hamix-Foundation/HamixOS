use core::ffi::{c_char, c_int, c_long, c_longlong, c_uint};
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};

use crate::stdlib::strtoll;

pub const RAND_MAX: c_int = 0x7fff_fffd;
const PARK_MILLER_MODULUS: i64 = 0x7fff_ffff;
const PARK_MILLER_MULTIPLIER: i64 = 16807;
const SCHRAGE_QUOTIENT: i64 = 127_773;
const SCHRAGE_REMAINDER: i64 = 2836;

static SEED: AtomicU32 = AtomicU32::new(1);

#[repr(C)]
pub struct Div {
    quot: c_int,
    rem: c_int,
}

#[repr(C)]
pub struct LongDiv {
    quot: c_long,
    rem: c_long,
}

#[repr(C)]
pub struct LongLongDiv {
    quot: c_longlong,
    rem: c_longlong,
}

#[unsafe(no_mangle)]
pub extern "C" fn abs(n: c_int) -> c_int {
    n.wrapping_abs()
}

#[unsafe(no_mangle)]
pub extern "C" fn labs(n: c_long) -> c_long {
    n.wrapping_abs()
}

#[unsafe(no_mangle)]
pub extern "C" fn llabs(n: c_longlong) -> c_longlong {
    n.wrapping_abs()
}

#[unsafe(no_mangle)]
pub extern "C" fn div(a: c_int, b: c_int) -> Div {
    Div {
        quot: a.wrapping_div(b),
        rem: a.wrapping_rem(b),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ldiv(a: c_long, b: c_long) -> LongDiv {
    LongDiv {
        quot: a.wrapping_div(b),
        rem: a.wrapping_rem(b),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn lldiv(a: c_longlong, b: c_longlong) -> LongLongDiv {
    LongLongDiv {
        quot: a.wrapping_div(b),
        rem: a.wrapping_rem(b),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atoll(text: *const c_char) -> c_longlong {
    unsafe { strtoll(text, ptr::null_mut(), 10) }
}

fn park_miller(state: u32) -> (u32, c_int) {
    let x = i64::from(state) % (PARK_MILLER_MODULUS - 1) + 1;
    let (high, low) = (x / SCHRAGE_QUOTIENT, x % SCHRAGE_QUOTIENT);
    let mut next = PARK_MILLER_MULTIPLIER * low - SCHRAGE_REMAINDER * high;
    if next < 0 {
        next += PARK_MILLER_MODULUS;
    }
    let value = (next - 1) as u32;
    (value, value as c_int)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rand_r(seed: *mut c_uint) -> c_int {
    let Some(state) = (unsafe { seed.as_mut() }) else {
        return 0;
    };
    let (next, value) = park_miller(*state);
    *state = next;
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn rand() -> c_int {
    let mut value = 0;
    let _ = SEED.try_update(Ordering::Relaxed, Ordering::Relaxed, |state| {
        let (next, v) = park_miller(state);
        value = v;
        Some(next)
    });
    value
}

#[unsafe(no_mangle)]
pub extern "C" fn srand(seed: c_uint) {
    SEED.store(seed, Ordering::Relaxed);
}
