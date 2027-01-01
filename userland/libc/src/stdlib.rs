use alloc::vec::Vec;
use core::ffi::{c_char, c_int, c_long, c_ulong, c_void};
use core::ptr;

use crate::errno::{self, EINVAL, ERANGE, Errno};

use crate::state;

#[derive(Clone, Copy)]
pub enum ExitHandler {
    Plain(extern "C" fn()),
    WithArgument {
        run: extern "C" fn(*mut c_void),
        argument: *mut c_void,
        object: *mut c_void,
    },
}

unsafe impl Send for ExitHandler {}

impl ExitHandler {
    fn run(self) {
        match self {
            Self::Plain(f) => f(),
            Self::WithArgument { run, argument, .. } => run(argument),
        }
    }

    fn belongs_to(&self, object: *mut c_void) -> bool {
        match self {
            Self::Plain(_) => object.is_null(),
            Self::WithArgument { object: owner, .. } => object.is_null() || *owner == object,
        }
    }
}

fn register<T>(list: impl FnOnce(&mut state::State) -> &mut Vec<T>, handler: T) -> c_int {
    match state::lock() {
        Ok(mut s) => {
            let list = list(&mut s);
            match list.try_reserve(1) {
                Ok(()) => {
                    list.push(handler);
                    0
                }
                Err(_) => -1,
            }
        }
        Err(_) => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn atexit(handler: extern "C" fn()) -> c_int {
    register(|s| &mut s.exit_handlers, ExitHandler::Plain(handler))
}

#[unsafe(no_mangle)]
pub extern "C" fn __cxa_atexit(run: extern "C" fn(*mut c_void), argument: *mut c_void, object: *mut c_void) -> c_int {
    register(
        |s| &mut s.exit_handlers,
        ExitHandler::WithArgument { run, argument, object },
    )
}

fn run_exit_handlers(object: *mut c_void) {
    loop {
        let next = state::lock().ok().and_then(|mut s| {
            let at = s.exit_handlers.iter().rposition(|h| h.belongs_to(object))?;
            Some(s.exit_handlers.remove(at))
        });
        match next {
            Some(handler) => handler.run(),
            None => break,
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn __cxa_finalize(object: *mut c_void) {
    run_exit_handlers(object);
}

#[unsafe(no_mangle)]
pub extern "C" fn exit(status: c_int) -> ! {
    crate::pthread::run_thread_exits();
    run_exit_handlers(ptr::null_mut());
    crate::stdio::flush_all();
    crate::unistd::_exit(status)
}

#[unsafe(no_mangle)]
pub extern "C" fn at_quick_exit(handler: extern "C" fn()) -> c_int {
    register(|s| &mut s.quick_exit_handlers, handler)
}

#[unsafe(no_mangle)]
pub extern "C" fn quick_exit(status: c_int) -> ! {
    while let Some(handler) = state::lock().ok().and_then(|mut s| s.quick_exit_handlers.pop()) {
        handler();
    }
    hxrt::exit(status)
}

#[unsafe(no_mangle)]
pub extern "C" fn _Exit(status: c_int) -> ! {
    hxrt::exit(status)
}

#[unsafe(no_mangle)]
pub extern "C" fn abort() -> ! {
    crate::signal::abort_process()
}

fn digit(b: u8) -> Option<u32> {
    match b {
        b'0'..=b'9' => Some(u32::from(b - b'0')),
        b'a'..=b'z' => Some(u32::from(b - b'a') + 10),
        b'A'..=b'Z' => Some(u32::from(b - b'A') + 10),
        _ => None,
    }
}

struct Parsed {
    negative: bool,
    magnitude: u64,
    overflow: bool,
    end: usize,
}

unsafe fn parse(text: *const c_char, base: c_int) -> Result<Parsed, Errno> {
    let at = |i: usize| unsafe { text.cast::<u8>().add(i).read() };
    let mut i = 0;
    while matches!(at(i), b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    let negative = at(i) == b'-';
    if matches!(at(i), b'-' | b'+') {
        i += 1;
    }
    let hex_prefix = at(i) == b'0' && matches!(at(i + 1), b'x' | b'X') && digit(at(i + 2)).is_some_and(|d| d < 16);
    let base = match base {
        0 if hex_prefix => 16,
        0 if at(i) == b'0' => 8,
        0 => 10,
        2..=36 => base as u32,
        _ => return Err(Errno(EINVAL)),
    };
    if base == 16 && hex_prefix {
        i += 2;
    }
    let start = i;
    let mut magnitude: u64 = 0;
    let mut overflow = false;
    while let Some(d) = digit(at(i)).filter(|&d| d < base) {
        match magnitude
            .checked_mul(u64::from(base))
            .and_then(|m| m.checked_add(u64::from(d)))
        {
            Some(m) => magnitude = m,
            None => overflow = true,
        }
        i += 1;
    }
    Ok(Parsed {
        negative,
        magnitude,
        overflow,
        end: if i == start { 0 } else { i },
    })
}

unsafe fn rejected(text: *const c_char, end: *mut *mut c_char, e: Errno) -> i64 {
    if !end.is_null() {
        unsafe { *end = text.cast_mut() };
    }
    errno::set(e);
    0
}

unsafe fn finish(text: *const c_char, end: *mut *mut c_char, parsed: &Parsed) {
    if !end.is_null() {
        unsafe { *end = text.add(parsed.end).cast_mut() };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtoll(text: *const c_char, end: *mut *mut c_char, base: c_int) -> i64 {
    let parsed = match unsafe { parse(text, base) } {
        Ok(p) => p,
        Err(e) => return unsafe { rejected(text, end, e) },
    };
    unsafe { finish(text, end, &parsed) };
    let limit = if parsed.negative {
        i64::MIN.unsigned_abs()
    } else {
        i64::MAX as u64
    };
    if parsed.overflow || parsed.magnitude > limit {
        errno::set(Errno(ERANGE));
        return if parsed.negative { i64::MIN } else { i64::MAX };
    }
    match parsed.negative {
        true => (parsed.magnitude as i64).wrapping_neg(),
        false => parsed.magnitude as i64,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtoull(text: *const c_char, end: *mut *mut c_char, base: c_int) -> u64 {
    let parsed = match unsafe { parse(text, base) } {
        Ok(p) => p,
        Err(e) => return unsafe { rejected(text, end, e) } as u64,
    };
    unsafe { finish(text, end, &parsed) };
    if parsed.overflow {
        errno::set(Errno(ERANGE));
        return u64::MAX;
    }
    match parsed.negative {
        true => parsed.magnitude.wrapping_neg(),
        false => parsed.magnitude,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtol(text: *const c_char, end: *mut *mut c_char, base: c_int) -> c_long {
    unsafe { strtoll(text, end, base) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtoul(text: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulong {
    unsafe { strtoull(text, end, base) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atoi(text: *const c_char) -> c_int {
    unsafe { strtol(text, ptr::null_mut(), 10) as c_int }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atol(text: *const c_char) -> c_long {
    unsafe { strtol(text, ptr::null_mut(), 10) }
}

pub(crate) unsafe fn parse_float<F: hxmath::Float>(text: *const c_char, end: *mut *mut c_char) -> Option<F> {
    let bytes = unsafe { core::ffi::CStr::from_ptr(text) }.to_bytes();
    let parsed = hxmath::parse::<F>(bytes);
    if !end.is_null() {
        unsafe { *end = text.add(parsed.map_or(0, |p| p.length)).cast_mut() };
    }
    let parsed = parsed?;
    if parsed.out_of_range {
        errno::set(Errno(ERANGE));
    }
    Some(parsed.value)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtod(text: *const c_char, end: *mut *mut c_char) -> f64 {
    unsafe { parse_float(text, end) }.unwrap_or(0.0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtof(text: *const c_char, end: *mut *mut c_char) -> f32 {
    unsafe { parse_float(text, end) }.unwrap_or(0.0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn atof(text: *const c_char) -> f64 {
    unsafe { strtod(text, ptr::null_mut()) }
}

fn resolve(name: *const c_char, out: *mut c_char) -> Result<*mut c_char, Errno> {
    let bytes = crate::path::c_bytes(name)?;
    if bytes.is_empty() {
        return Err(Errno(crate::errno::ENOENT));
    }
    let cwd = crate::cwd::current_path()?;
    let mut full = crate::link::canonical(bytes, cwd.as_bytes())?;
    if full.len() >= hxproto::vfs::LONGEST_PATH {
        return Err(Errno(crate::errno::ENAMETOOLONG));
    }
    full.push(0);
    let target = match out.is_null() {
        true => crate::malloc::heap_bytes(full.len()).cast::<c_char>(),
        false => out,
    };
    if target.is_null() {
        return Err(Errno(crate::errno::ENOMEM));
    }
    unsafe { ptr::copy_nonoverlapping(full.as_ptr().cast::<c_char>(), target, full.len()) };
    Ok(target)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn realpath(name: *const c_char, out: *mut c_char) -> *mut c_char {
    resolve(name, out).unwrap_or_else(|e| {
        errno::set(e);
        ptr::null_mut()
    })
}

pub type IntMax = i64;

#[repr(C)]
pub struct IntMaxDiv {
    pub quot: IntMax,
    pub rem: IntMax,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtoimax(text: *const c_char, end: *mut *mut c_char, base: c_int) -> IntMax {
    unsafe { strtoll(text, end, base) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strtoumax(text: *const c_char, end: *mut *mut c_char, base: c_int) -> u64 {
    unsafe { strtoull(text, end, base) }
}

#[unsafe(no_mangle)]
pub extern "C" fn imaxabs(n: IntMax) -> IntMax {
    n.wrapping_abs()
}

#[unsafe(no_mangle)]
pub extern "C" fn imaxdiv(a: IntMax, b: IntMax) -> IntMaxDiv {
    IntMaxDiv {
        quot: a.checked_div(b).unwrap_or(0),
        rem: a.checked_rem(b).unwrap_or(0),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn canonicalize_file_name(name: *const c_char) -> *mut c_char {
    unsafe { realpath(name, ptr::null_mut()) }
}

#[unsafe(no_mangle)]
pub extern "C" fn get_current_dir_name() -> *mut c_char {
    unsafe { crate::unistd::getcwd(ptr::null_mut(), 0) }
}
