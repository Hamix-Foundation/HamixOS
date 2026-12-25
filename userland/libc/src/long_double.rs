use core::ffi::{c_char, c_int};

use crate::decimal::copy_float;
use crate::locale::LocaleT;
use crate::long::Long;
use crate::stdlib::parse_float;
use crate::wide::{WChar, parse_wide_float};

unsafe fn narrow(text: *const c_char, end: *mut *mut c_char) -> Long {
    unsafe { parse_float(text, end) }.unwrap_or(Long::ZERO.value())
}

unsafe fn wide(text: *const WChar, end: *mut *mut WChar) -> Long {
    unsafe { parse_wide_float(text, end) }.unwrap_or(Long::ZERO.value())
}

#[cfg(target_arch = "x86_64")]
macro_rules! parsing {
    ($name:ident($text:ty, $end:ty $(, $rest:ty)?) => $parse:ident) => {
        #[unsafe(no_mangle)]
        #[unsafe(naked)]
        pub unsafe extern "C" fn $name(_: $text, _: $end $(, _: $rest)?) {
            extern "C" fn inner(text: $text, end: $end, out: *mut Long) {
                unsafe { out.write($parse(text, end)) };
            }
            core::arch::naked_asm!(
                "sub rsp, 24",
                "mov rdx, rsp",
                "call {inner}",
                "fld tbyte ptr [rsp]",
                "add rsp, 24",
                "ret",
                inner = sym inner,
            )
        }
    };
}

#[cfg(not(target_arch = "x86_64"))]
macro_rules! parsing {
    ($name:ident($text:ty, $end:ty $(, $rest:ty)?) => $parse:ident) => {
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(text: $text, end: $end $(, _: $rest)?) -> f128 {
            unsafe { $parse(text, end) }.0
        }
    };
}

parsing!(strtold(*const c_char, *mut *mut c_char) => narrow);
parsing!(strtold_l(*const c_char, *mut *mut c_char, LocaleT) => narrow);
parsing!(wcstold(*const WChar, *mut *mut WChar) => wide);

#[cfg(target_arch = "x86_64")]
#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "C" fn strfroml(_out: *mut c_char, _size: usize, _format: *const c_char) -> c_int {
    unsafe extern "C" fn inner(out: *mut c_char, size: usize, format: *const c_char, value: *const Long) -> c_int {
        unsafe { copy_float(out, size, format, value.read()) }
    }
    core::arch::naked_asm!("lea rcx, [rsp + 8]", "jmp {inner}", inner = sym inner)
}

#[cfg(not(target_arch = "x86_64"))]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn strfroml(out: *mut c_char, size: usize, format: *const c_char, value: f128) -> c_int {
    unsafe { copy_float(out, size, format, Long(value)) }
}
