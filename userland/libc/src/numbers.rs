use core::ffi::{CStr, c_char, c_int, c_long, c_longlong};
use core::ptr::null_mut;

use crate::errno::{self, EINVAL, ERANGE, Errno};
use crate::stdlib::{strtoimax, strtoumax};

const RADIX64_BITS: u32 = 6;
const RADIX64_DIGITS: usize = 6;
const RADIX64: &[u8; 64] = b"./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

const HN_DECIMAL: c_int = 0x01;
const HN_NOSPACE: c_int = 0x02;
const HN_B: c_int = 0x04;
const HN_DIVISOR_1000: c_int = 0x08;
const HN_IEC_PREFIXES: c_int = 0x10;
const HN_GETSCALE: c_int = 0x10;
const HN_AUTOSCALE: c_int = 0x20;
const PREFIXES: &[u8; 6] = b"KMGTPE";
const BINARY_STEP: u128 = 1024;
const DECIMAL_STEP: u128 = 1000;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtonum(
    text: *const c_char,
    least: c_longlong,
    greatest: c_longlong,
    problem: *mut *const c_char,
) -> c_longlong {
    let saved = errno::get();
    let parsed = if least > greatest {
        Err((c"invalid", EINVAL))
    } else {
        errno::set(Errno(0));
        let mut end = null_mut();
        let value = unsafe { strtoimax(text, &raw mut end, 10) };
        let overflowed = errno::get() == ERANGE;
        match () {
            () if core::ptr::eq(end, text) || unsafe { *end } != 0 => Err((c"invalid", EINVAL)),
            () if value < least || (overflowed && value < 0) => Err((c"too small", ERANGE)),
            () if value > greatest || overflowed => Err((c"too large", ERANGE)),
            () => Ok(value),
        }
    };
    let (value, reason, code) = match parsed {
        Ok(value) => (value, core::ptr::null(), saved),
        Err((reason, code)) => (0, reason.as_ptr(), code),
    };
    errno::set(Errno(code));
    if !problem.is_null() {
        unsafe { problem.write(reason) };
    }
    value
}

fn verdict(text: *const c_char, end: *mut c_char, in_range: bool) -> c_int {
    use crate::errno::{ECANCELED, ENOTSUP};
    match errno::get() {
        _ if core::ptr::eq(end, text) => ECANCELED,
        ERANGE => ERANGE,
        _ if !in_range => ERANGE,
        EINVAL => EINVAL,
        _ if unsafe { *end } != 0 => ENOTSUP,
        _ => 0,
    }
}

macro_rules! bounded {
    ($name:ident, $number:ty, $parse:ident) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(
            text: *const c_char,
            end: *mut *mut c_char,
            base: c_int,
            least: $number,
            greatest: $number,
            status: *mut c_int,
        ) -> $number {
            let saved = errno::get();
            errno::set(Errno(0));
            let mut stop = text.cast_mut();
            let value = unsafe { $parse(text, &raw mut stop, base) };
            let kept = value.max(least).min(greatest);
            let code = verdict(text, stop, kept == value);
            errno::set(Errno(saved));
            if !end.is_null() {
                unsafe { end.write(stop) };
            }
            if !status.is_null() {
                unsafe { status.write(code) };
            }
            kept
        }
    };
}

bounded!(strtoi, i64, strtoimax);
bounded!(strtou, u64, strtoumax);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn a64l(text: *const c_char) -> c_long {
    let mut value = 0u32;
    for i in 0..RADIX64_DIGITS {
        let byte = unsafe { *text.add(i).cast::<u8>() };
        let Some(digit) = RADIX64.iter().position(|&d| d == byte) else {
            break;
        };
        value |= (digit as u32).wrapping_shl(RADIX64_BITS * i as u32);
    }
    c_long::from(value.cast_signed())
}

static mut RADIX64_TEXT: [c_char; RADIX64_DIGITS + 1] = [0; RADIX64_DIGITS + 1];

#[unsafe(no_mangle)]
pub extern "C" fn l64a(value: c_long) -> *mut c_char {
    let mut left = value as u32;
    let out = (&raw mut RADIX64_TEXT).cast::<c_char>();
    let mut length = 0;
    while left != 0 {
        let digit = RADIX64[(left & ((1 << RADIX64_BITS) - 1)) as usize];
        unsafe { out.add(length).write(digit as c_char) };
        left >>= RADIX64_BITS;
        length += 1;
    }
    unsafe { out.add(length).write(0) };
    out
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn expand_number(text: *const c_char, out: *mut u64) -> c_int {
    let saved = errno::get();
    errno::set(Errno(0));
    let mut end = null_mut();
    let value = unsafe { strtoumax(text, &raw mut end, 0) };
    if errno::get() != 0 {
        return -1;
    }
    if core::ptr::eq(end, text) {
        return errno::status(Err(Errno(EINVAL)));
    }
    let suffix = unsafe { CStr::from_ptr(end) }.to_bytes().to_ascii_uppercase();
    let unit = suffix.strip_suffix(b"B").unwrap_or(&suffix);
    let power = match unit {
        [] => Some(0),
        &[prefix] => PREFIXES.iter().position(|&p| p == prefix).map(|at| at + 1),
        _ => None,
    };
    let expanded = power.ok_or(Errno(EINVAL)).and_then(|power| {
        (u128::from(value) << (10 * power as u32))
            .try_into()
            .map_err(|_| Errno(ERANGE))
    });
    match expanded {
        Ok(number) => {
            errno::set(Errno(saved));
            unsafe { out.write(number) };
            0
        }
        Err(e) => errno::status(Err(e)),
    }
}

struct Units {
    step: u128,
    iec: bool,
    bytes: bool,
    spaced: bool,
}

impl Units {
    fn of(flags: c_int) -> Self {
        Self {
            step: if flags & HN_DIVISOR_1000 != 0 {
                DECIMAL_STEP
            } else {
                BINARY_STEP
            },
            iec: flags & HN_IEC_PREFIXES != 0,
            bytes: flags & HN_B != 0,
            spaced: flags & HN_NOSPACE == 0,
        }
    }

    fn suffix(&self, scale: usize) -> alloc::string::String {
        let mut text = alloc::string::String::new();
        if scale > 0 {
            text.push(match (PREFIXES[scale - 1], self.step == DECIMAL_STEP) {
                (b'K', true) => 'k',
                (prefix, _) => char::from(prefix),
            });
            if self.iec {
                text.push('i');
            }
        }
        if self.bytes {
            text.push('B');
        }
        if self.spaced && !text.is_empty() {
            text.insert(0, ' ');
        }
        text
    }
}

fn scaled(value: u128, divisor: u128, tenths: bool) -> alloc::string::String {
    match tenths {
        true => {
            let rounded = (value * 10 + divisor / 2) / divisor;
            alloc::format!("{}.{}", rounded / 10, rounded % 10)
        }
        false => alloc::format!("{}", (value + divisor / 2) / divisor),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn humanize_number(
    out: *mut c_char,
    size: usize,
    number: i64,
    unit: *const c_char,
    scale: c_int,
    flags: c_int,
) -> c_int {
    let units = Units::of(flags);
    let value = u128::from(number.unsigned_abs());
    let sign = if number < 0 { "-" } else { "" };
    let unit = match unit.is_null() {
        true => "",
        false => unsafe { CStr::from_ptr(unit) }.to_str().unwrap_or(""),
    };
    let divisor = |scale: usize| units.step.pow(scale as u32);
    let render = |scale: usize, tenths: bool| {
        let digits = scaled(value, divisor(scale), tenths);
        alloc::format!("{sign}{digits}{}{unit}", units.suffix(scale))
    };
    let automatic = scale & (HN_AUTOSCALE | HN_GETSCALE) != 0;
    let chosen = match usize::try_from(scale) {
        _ if automatic => (0..=PREFIXES.len()).find(|&s| render(s, false).len() < size),
        Ok(fixed) if fixed <= PREFIXES.len() => Some(fixed),
        _ => None,
    };
    let Some(chosen) = chosen else {
        return -1;
    };
    if scale & HN_GETSCALE != 0 {
        return chosen as c_int;
    }
    let wants_tenths = flags & HN_DECIMAL != 0 && chosen > 0 && value * 10 < divisor(chosen) * 995 / 10;
    let precise = wants_tenths.then(|| render(chosen, true)).filter(|t| t.len() < size);
    let text = precise.unwrap_or_else(|| render(chosen, false));
    if out.is_null() || size == 0 {
        return -1;
    }
    let kept = text.len().min(size - 1);
    unsafe {
        core::ptr::copy_nonoverlapping(text.as_ptr(), out.cast(), kept);
        out.add(kept).write(0);
    }
    text.len() as c_int
}

#[unsafe(no_mangle)]
pub extern "C" fn rpmatch(answer: *const c_char) -> c_int {
    match unsafe { answer.cast::<u8>().as_ref() }.map(u8::to_ascii_lowercase) {
        Some(b'y') => 1,
        Some(b'n') => 0,
        _ => -1,
    }
}
