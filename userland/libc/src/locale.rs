use alloc::boxed::Box;
use alloc::vec::Vec;
use core::cell::Cell;
use core::ffi::{CStr, c_char, c_int};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use hxrt::sync::Mutex;

use crate::errno::{self, EINVAL, ENOENT, ENOMEM, Errno};
use crate::spin::Spin;

pub const LC_ALL: c_int = 0;
pub const LC_COLLATE: c_int = 1;
pub const LC_CTYPE: c_int = 2;
pub const LC_MONETARY: c_int = 3;
pub const LC_NUMERIC: c_int = 4;
pub const LC_TIME: c_int = 5;
pub const LC_MESSAGES: c_int = 6;
pub const LC_ALL_MASK: c_int = (1 << CATEGORIES) - 1;

const CATEGORIES: usize = 6;
const NAME_BYTES: usize = 32;
const COMPOSITE_BYTES: usize = CATEGORIES * NAME_BYTES + CATEGORIES;
const ENVIRONMENT_NAMES: [&CStr; CATEGORIES] = [
    c"LC_COLLATE",
    c"LC_CTYPE",
    c"LC_MONETARY",
    c"LC_NUMERIC",
    c"LC_TIME",
    c"LC_MESSAGES",
];
const DEFAULT_NAME: &[u8] = b"C.UTF-8";

#[derive(Clone, Copy, PartialEq, Eq)]
struct Name {
    bytes: [u8; NAME_BYTES],
}

impl Name {
    const C: Self = Self::of(b"C");

    const fn of(text: &[u8]) -> Self {
        let mut bytes = [0; NAME_BYTES];
        let mut i = 0;
        while i < text.len() && i + 1 < NAME_BYTES {
            bytes[i] = text[i];
            i += 1;
        }
        Self { bytes }
    }

    fn text(&self) -> &[u8] {
        let end = self.bytes.iter().position(|&b| b == 0).unwrap_or(NAME_BYTES);
        &self.bytes[..end]
    }

    fn utf8(&self) -> bool {
        is_utf8(self.text())
    }
}

fn ends_with_ignore_case(text: &[u8], suffix: &[u8]) -> bool {
    text.len() >= suffix.len() && text[text.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

fn is_utf8(name: &[u8]) -> bool {
    ends_with_ignore_case(name, b".UTF-8") || ends_with_ignore_case(name, b".utf8")
}

fn known(name: &[u8]) -> Option<Name> {
    let fits = !name.is_empty() && name.len() < NAME_BYTES && !name.contains(&b';') && !name.contains(&b'/');
    let accepted = matches!(name, b"C" | b"POSIX") || is_utf8(name);
    (fits && accepted).then(|| Name::of(name))
}

pub struct Locale {
    utf8: bool,
    names: [Name; CATEGORIES],
}

pub type LocaleT = *const Locale;

pub const LC_GLOBAL_LOCALE: LocaleT = usize::MAX as LocaleT;

static GLOBAL: Spin<[Name; CATEGORIES]> = Spin::new([Name::C; CATEGORIES]);
static GLOBAL_UTF8: AtomicBool = AtomicBool::new(false);
static mut REPORTED: [u8; COMPOSITE_BYTES] = [0; COMPOSITE_BYTES];
static OBJECTS: AtomicPtr<Mutex<Vec<&'static Locale>>> = AtomicPtr::new(ptr::null_mut());

#[thread_local]
static THREAD: Cell<LocaleT> = Cell::new(LC_GLOBAL_LOCALE);

pub fn utf8() -> bool {
    let own = THREAD.get();
    match own == LC_GLOBAL_LOCALE {
        true => GLOBAL_UTF8.load(Ordering::Relaxed),
        false => unsafe { (*own).utf8 },
    }
}

pub fn max_bytes() -> usize {
    match utf8() {
        true => 4,
        false => 1,
    }
}

pub(crate) fn category_name(category: c_int) -> Option<&'static CStr> {
    let index = usize::try_from(category).ok()?.checked_sub(1)?;
    ENVIRONMENT_NAMES.get(index).copied()
}

fn current_names() -> [Name; CATEGORIES] {
    let own = THREAD.get();
    match own == LC_GLOBAL_LOCALE {
        true => GLOBAL.with(|names| *names),
        false => unsafe { (*own).names },
    }
}

pub(crate) fn category_locale(category: c_int) -> Option<Vec<u8>> {
    let index = usize::try_from(category).ok()?.checked_sub(1)?;
    current_names().get(index).map(|n| n.text().to_vec())
}

fn object(names: [Name; CATEGORIES]) -> Option<&'static Locale> {
    let mut objects = crate::state::lazy(&OBJECTS, Vec::new).ok()?.lock();
    if let Some(found) = objects.iter().find(|locale| locale.names == names) {
        return Some(found);
    }
    objects.try_reserve(1).ok()?;
    let utf8 = names[(LC_CTYPE - 1) as usize].utf8();
    let locale: &'static Locale = Box::leak(Box::new(Locale { utf8, names }));
    objects.push(locale);
    Some(locale)
}

fn handle(names: [Name; CATEGORIES]) -> LocaleT {
    match object(names) {
        Some(locale) => locale,
        None => {
            errno::set(Errno(ENOMEM));
            ptr::null()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn __mb_cur_max() -> usize {
    max_bytes()
}

fn environment(category: usize) -> Name {
    let lookup = |name: &CStr| {
        let value = unsafe { crate::env::getenv(name.as_ptr()) };
        (!value.is_null())
            .then(|| unsafe { CStr::from_ptr(value) }.to_bytes())
            .filter(|v| !v.is_empty())
    };
    let chosen = lookup(c"LC_ALL")
        .or_else(|| lookup(ENVIRONMENT_NAMES[category]))
        .or_else(|| lookup(c"LANG"))
        .unwrap_or(DEFAULT_NAME);
    known(chosen).unwrap_or_else(|| Name::of(DEFAULT_NAME))
}

fn requested(category: usize, text: &[u8]) -> Option<Name> {
    match text {
        b"" => Some(environment(category)),
        _ => known(text),
    }
}

fn parse_composite(text: &[u8]) -> Option<[Name; CATEGORIES]> {
    let mut parts = text.split(|&b| b == b';');
    let mut names = [Name::C; CATEGORIES];
    for slot in names.iter_mut() {
        *slot = known(parts.next()?)?;
    }
    parts.next().is_none().then_some(names)
}

fn report(names: &[Name]) -> *mut c_char {
    let first = names[0];
    let mut out = [0u8; COMPOSITE_BYTES];
    let mut at = 0;
    let parts: &[Name] = match names.iter().all(|n| *n == first) {
        true => &names[..1],
        false => names,
    };
    for (i, name) in parts.iter().enumerate() {
        if i > 0 {
            out[at] = b';';
            at += 1;
        }
        let text = name.text();
        out[at..at + text.len()].copy_from_slice(text);
        at += text.len();
    }
    unsafe {
        REPORTED = out;
        (&raw mut REPORTED).cast()
    }
}

fn apply(names: [Name; CATEGORIES]) {
    GLOBAL.with(|g| *g = names);
    GLOBAL_UTF8.store(names[(LC_CTYPE - 1) as usize].utf8(), Ordering::Relaxed);
}

fn set_locale(category: c_int, text: Option<&[u8]>) -> Option<*mut c_char> {
    let current = GLOBAL.with(|g| *g);
    let index = usize::try_from(category).ok().filter(|&c| c <= CATEGORIES)?;
    let Some(text) = text else {
        return Some(match index {
            0 => report(&current),
            i => report(&current[i - 1..i]),
        });
    };
    let mut names = current;
    match index {
        0 => {
            names = match parse_composite(text) {
                Some(parsed) => parsed,
                None => {
                    let mut all = [Name::C; CATEGORIES];
                    for (i, slot) in all.iter_mut().enumerate() {
                        *slot = requested(i, text)?;
                    }
                    all
                }
            }
        }
        i => names[i - 1] = requested(i - 1, text)?,
    }
    apply(names);
    set_locale(category, None)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setlocale(category: c_int, name: *const c_char) -> *mut c_char {
    let text = (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) }.to_bytes());
    set_locale(category, text).unwrap_or_default()
}

#[repr(C)]
pub struct Lconv {
    decimal_point: *const c_char,
    thousands_sep: *const c_char,
    grouping: *const c_char,
    int_curr_symbol: *const c_char,
    currency_symbol: *const c_char,
    mon_decimal_point: *const c_char,
    mon_thousands_sep: *const c_char,
    mon_grouping: *const c_char,
    positive_sign: *const c_char,
    negative_sign: *const c_char,
    int_frac_digits: c_char,
    frac_digits: c_char,
    p_cs_precedes: c_char,
    p_sep_by_space: c_char,
    n_cs_precedes: c_char,
    n_sep_by_space: c_char,
    p_sign_posn: c_char,
    n_sign_posn: c_char,
    int_p_cs_precedes: c_char,
    int_n_cs_precedes: c_char,
    int_p_sep_by_space: c_char,
    int_n_sep_by_space: c_char,
    int_p_sign_posn: c_char,
    int_n_sign_posn: c_char,
}

unsafe impl Sync for Lconv {}

const EMPTY: *const c_char = c"".as_ptr();
const UNSET: c_char = c_char::MAX;

static POSIX_CONVENTIONS: Lconv = Lconv {
    decimal_point: c".".as_ptr(),
    thousands_sep: EMPTY,
    grouping: EMPTY,
    int_curr_symbol: EMPTY,
    currency_symbol: EMPTY,
    mon_decimal_point: EMPTY,
    mon_thousands_sep: EMPTY,
    mon_grouping: EMPTY,
    positive_sign: EMPTY,
    negative_sign: EMPTY,
    int_frac_digits: UNSET,
    frac_digits: UNSET,
    p_cs_precedes: UNSET,
    p_sep_by_space: UNSET,
    n_cs_precedes: UNSET,
    n_sep_by_space: UNSET,
    p_sign_posn: UNSET,
    n_sign_posn: UNSET,
    int_p_cs_precedes: UNSET,
    int_n_cs_precedes: UNSET,
    int_p_sep_by_space: UNSET,
    int_n_sep_by_space: UNSET,
    int_p_sign_posn: UNSET,
    int_n_sign_posn: UNSET,
};

#[unsafe(no_mangle)]
pub extern "C" fn localeconv() -> *const Lconv {
    &POSIX_CONVENTIONS
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn newlocale(mask: c_int, name: *const c_char, base: LocaleT) -> LocaleT {
    if mask & !LC_ALL_MASK != 0 || name.is_null() {
        errno::set(Errno(EINVAL));
        return core::ptr::null();
    }
    let text = unsafe { CStr::from_ptr(name) }.to_bytes();
    let mut names = match base.is_null() {
        true => [Name::C; CATEGORIES],
        false if base == LC_GLOBAL_LOCALE => GLOBAL.with(|g| *g),
        false => unsafe { (*base).names },
    };
    for (index, slot) in names.iter_mut().enumerate() {
        if mask & (1 << index) == 0 {
            continue;
        }
        let Some(chosen) = requested(index, text) else {
            errno::set(Errno(ENOENT));
            return ptr::null();
        };
        *slot = chosen;
    }
    handle(names)
}

#[unsafe(no_mangle)]
pub extern "C" fn duplocale(locale: LocaleT) -> LocaleT {
    match locale == LC_GLOBAL_LOCALE {
        true => handle(GLOBAL.with(|g| *g)),
        false => locale,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn getlocalename_l(category: c_int, locale: LocaleT) -> *const c_char {
    let index = usize::try_from(category).ok().and_then(|c| c.checked_sub(1));
    let Some(index) = index.filter(|&i| i < CATEGORIES) else {
        errno::set(Errno(EINVAL));
        return ptr::null();
    };
    let object = match locale == LC_GLOBAL_LOCALE {
        true => handle(GLOBAL.with(|g| *g)),
        false => locale,
    };
    match unsafe { object.as_ref() } {
        Some(object) => object.names[index].bytes.as_ptr().cast(),
        None => ptr::null(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn freelocale(_locale: LocaleT) {}

#[unsafe(no_mangle)]
pub extern "C" fn uselocale(locale: LocaleT) -> LocaleT {
    let previous = THREAD.get();
    if !locale.is_null() {
        THREAD.set(locale);
    }
    previous
}

pub const CODESET: c_int = 0;
const LANGINFO: [&CStr; 57] = [
    c"",
    c"%a %b %e %H:%M:%S %Y",
    c"%m/%d/%y",
    c"%H:%M:%S",
    c"%I:%M:%S %p",
    c"AM",
    c"PM",
    c"Sunday",
    c"Monday",
    c"Tuesday",
    c"Wednesday",
    c"Thursday",
    c"Friday",
    c"Saturday",
    c"Sun",
    c"Mon",
    c"Tue",
    c"Wed",
    c"Thu",
    c"Fri",
    c"Sat",
    c"January",
    c"February",
    c"March",
    c"April",
    c"May",
    c"June",
    c"July",
    c"August",
    c"September",
    c"October",
    c"November",
    c"December",
    c"Jan",
    c"Feb",
    c"Mar",
    c"Apr",
    c"May",
    c"Jun",
    c"Jul",
    c"Aug",
    c"Sep",
    c"Oct",
    c"Nov",
    c"Dec",
    c"",
    c"",
    c"",
    c"",
    c"",
    c".",
    c"",
    c"^[yY]",
    c"^[nN]",
    c"yes",
    c"no",
    c"-",
];

#[unsafe(no_mangle)]
pub extern "C" fn nl_langinfo(item: c_int) -> *const c_char {
    match item {
        CODESET if utf8() => c"UTF-8".as_ptr(),
        CODESET => c"ASCII".as_ptr(),
        _ => usize::try_from(item)
            .ok()
            .and_then(|i| LANGINFO.get(i))
            .map_or(EMPTY, |s| s.as_ptr()),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn nl_langinfo_l(item: c_int, locale: LocaleT) -> *const c_char {
    let previous = uselocale(locale);
    let text = nl_langinfo(item);
    uselocale(previous);
    text
}

pub(crate) fn is_quiet() -> bool {
    GLOBAL.is_free() && crate::state::created(&OBJECTS).is_none_or(Mutex::is_free)
}
