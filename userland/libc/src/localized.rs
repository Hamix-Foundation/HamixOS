use core::ffi::{c_char, c_int, c_long, c_ulong};

use crate::ctype;
use crate::locale::LocaleT;
use crate::stdlib::{strtod, strtof};
use crate::string::{strcoll, strxfrm};
use crate::time::{Tm, strftime};
use crate::wide::{self, WCTrans, WCType, WChar, WInt};

macro_rules! byte_class {
    ($($name:ident => $base:ident),* $(,)?) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(c: c_int, _locale: LocaleT) -> c_int {
            ctype::$base(c)
        }
    )*};
}

macro_rules! wide_class {
    ($($name:ident => $base:ident),* $(,)?) => {$(
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(c: WInt, _locale: LocaleT) -> c_int {
            wide::$base(c)
        }
    )*};
}

byte_class! {
    isalnum_l => isalnum,
    isalpha_l => isalpha,
    isblank_l => isblank,
    iscntrl_l => iscntrl,
    isdigit_l => isdigit,
    isgraph_l => isgraph,
    islower_l => islower,
    isprint_l => isprint,
    ispunct_l => ispunct,
    isspace_l => isspace,
    isupper_l => isupper,
    isxdigit_l => isxdigit,
    tolower_l => tolower,
    toupper_l => toupper,
}

wide_class! {
    iswalnum_l => iswalnum,
    iswalpha_l => iswalpha,
    iswblank_l => iswblank,
    iswcntrl_l => iswcntrl,
    iswdigit_l => iswdigit,
    iswgraph_l => iswgraph,
    iswlower_l => iswlower,
    iswprint_l => iswprint,
    iswpunct_l => iswpunct,
    iswspace_l => iswspace,
    iswupper_l => iswupper,
    iswxdigit_l => iswxdigit,
}

#[unsafe(no_mangle)]
pub extern "C" fn towlower_l(c: WInt, _locale: LocaleT) -> WInt {
    wide::towlower(c)
}

#[unsafe(no_mangle)]
pub extern "C" fn towupper_l(c: WInt, _locale: LocaleT) -> WInt {
    wide::towupper(c)
}

#[unsafe(no_mangle)]
pub extern "C" fn iswctype_l(c: WInt, class: WCType, _locale: LocaleT) -> c_int {
    wide::iswctype(c, class)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wctype_l(name: *const c_char, _locale: LocaleT) -> WCType {
    unsafe { wide::wctype(name) }
}

#[unsafe(no_mangle)]
pub extern "C" fn towctrans_l(c: WInt, mapping: WCTrans, _locale: LocaleT) -> WInt {
    wide::towctrans(c, mapping)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wctrans_l(name: *const c_char, _locale: LocaleT) -> WCTrans {
    unsafe { wide::wctrans(name) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strcoll_l(a: *const c_char, b: *const c_char, _locale: LocaleT) -> c_int {
    unsafe { strcoll(a, b) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strxfrm_l(dst: *mut c_char, src: *const c_char, size: usize, _locale: LocaleT) -> usize {
    unsafe { strxfrm(dst, src, size) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcscoll_l(a: *const WChar, b: *const WChar, _locale: LocaleT) -> c_int {
    unsafe { wide::wcscoll(a, b) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wcsxfrm_l(dst: *mut WChar, src: *const WChar, size: usize, _locale: LocaleT) -> usize {
    unsafe { wide::wcsxfrm(dst, src, size) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strftime_l(
    out: *mut c_char,
    size: usize,
    format: *const c_char,
    tm: *const Tm,
    _locale: LocaleT,
) -> usize {
    unsafe { strftime(out, size, format, tm) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtod_l(text: *const c_char, end: *mut *mut c_char, _locale: LocaleT) -> f64 {
    unsafe { strtod(text, end) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtof_l(text: *const c_char, end: *mut *mut c_char, _locale: LocaleT) -> f32 {
    unsafe { strtof(text, end) }
}

macro_rules! integer {
    ($($name:ident => $base:ident -> $kind:ty),* $(,)?) => {$(
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $name(
            text: *const c_char,
            end: *mut *mut c_char,
            base: c_int,
            _locale: LocaleT,
        ) -> $kind {
            unsafe { crate::stdlib::$base(text, end, base) }
        }
    )*};
}

integer! {
    strtol_l => strtol -> c_long,
    strtoll_l => strtoll -> i64,
    strtoul_l => strtoul -> c_ulong,
    strtoull_l => strtoull -> u64,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strcasecmp_l(a: *const c_char, b: *const c_char, _locale: LocaleT) -> c_int {
    unsafe { crate::string::strcasecmp(a, b) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strncasecmp_l(a: *const c_char, b: *const c_char, count: usize, _locale: LocaleT) -> c_int {
    unsafe { crate::string::strncasecmp(a, b, count) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strcasestr_l(hay: *const c_char, needle: *const c_char, _locale: LocaleT) -> *mut c_char {
    unsafe { crate::bytes::strcasestr(hay, needle) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strptime_l(
    text: *const c_char,
    format: *const c_char,
    tm: *mut crate::time::Tm,
    _locale: LocaleT,
) -> *mut c_char {
    unsafe { crate::strptime::strptime(text, format, tm) }
}
