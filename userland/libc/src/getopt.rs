use core::ffi::{c_char, c_int};
use core::ptr;

use crate::stdio::write_stderr;

#[unsafe(no_mangle)]
pub static mut optarg: *mut c_char = ptr::null_mut();
#[unsafe(no_mangle)]
pub static mut optind: c_int = 1;
#[unsafe(no_mangle)]
pub static mut opterr: c_int = 1;
#[unsafe(no_mangle)]
pub static mut optopt: c_int = 0;
#[unsafe(no_mangle)]
pub static mut optreset: c_int = 0;

static mut NEXT: usize = 0;

const UNKNOWN: c_int = b'?' as c_int;
const MISSING: c_int = b':' as c_int;

unsafe fn byte(s: *const c_char, i: usize) -> u8 {
    unsafe { s.cast::<u8>().add(i).read() }
}

enum Takes {
    Nothing,
    Argument,
    AttachedArgument,
}

unsafe fn spec(options: *const c_char, c: u8) -> Option<Takes> {
    let mut i = usize::from(unsafe { byte(options, 0) } == b':');
    loop {
        match unsafe { byte(options, i) } {
            0 => return None,
            o if o == c && o != b':' => {
                return Some(match unsafe { byte(options, i + 1) } == b':' {
                    false => Takes::Nothing,
                    _ if unsafe { byte(options, i + 2) } == b':' => Takes::AttachedArgument,
                    _ => Takes::Argument,
                });
            }
            _ => i += 1,
        }
    }
}

unsafe fn complain(program: *const c_char, what: &str, c: u8) {
    let name = unsafe { core::ffi::CStr::from_ptr(program) }.to_bytes();
    write_stderr(name);
    write_stderr(what.as_bytes());
    write_stderr(&[c, b'\n']);
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getopt(argc: c_int, argv: *const *mut c_char, options: *const c_char) -> c_int {
    unsafe {
        if optreset != 0 || optind == 0 {
            optreset = 0;
            optind = optind.max(1);
            NEXT = 0;
        }
        optarg = ptr::null_mut();
        if optind >= argc || argv.is_null() {
            return -1;
        }
        let arg = *argv.add(optind as usize);
        let returns_operands = byte(options, 0) == b'-';
        let options = short_options(options);
        if NEXT == 0 {
            if returns_operands && !arg.is_null() && !is_option(arg) {
                optarg = arg;
                optind += 1;
                return NON_OPTION;
            }
            if arg.is_null() || byte(arg, 0) != b'-' || byte(arg, 1) == 0 {
                return -1;
            }
            if byte(arg, 1) == b'-' && byte(arg, 2) == 0 {
                optind += 1;
                return -1;
            }
            NEXT = 1;
        }
        let c = byte(arg, NEXT);
        NEXT += 1;
        let at_end = byte(arg, NEXT) == 0;
        let quiet = byte(options, 0) == b':' || opterr == 0;
        let advance = |end: bool| {
            if end {
                optind += 1;
                NEXT = 0;
            }
        };
        match spec(options, c) {
            None => {
                optopt = c_int::from(c);
                advance(at_end);
                if !quiet {
                    complain(*argv, ": illegal option -- ", c);
                }
                UNKNOWN
            }
            Some(Takes::Nothing) => {
                advance(at_end);
                c_int::from(c)
            }
            Some(Takes::Argument | Takes::AttachedArgument) if !at_end => {
                optarg = arg.add(NEXT);
                advance(true);
                c_int::from(c)
            }
            Some(Takes::AttachedArgument) => {
                advance(true);
                c_int::from(c)
            }
            Some(Takes::Argument) => {
                advance(true);
                if optind < argc {
                    optarg = *argv.add(optind as usize);
                    optind += 1;
                    return c_int::from(c);
                }
                optopt = c_int::from(c);
                if byte(options, 0) == b':' {
                    return MISSING;
                }
                if opterr != 0 {
                    complain(*argv, ": option requires an argument -- ", c);
                }
                UNKNOWN
            }
        }
    }
}

pub const NO_ARGUMENT: c_int = 0;
pub const REQUIRED_ARGUMENT: c_int = 1;
pub const OPTIONAL_ARGUMENT: c_int = 2;
const NON_OPTION: c_int = 1;

#[repr(C)]
pub struct LongOption {
    name: *const c_char,
    has_arg: c_int,
    flag: *mut c_int,
    val: c_int,
}

static mut SKIPPED: (c_int, c_int) = (0, 0);

unsafe fn is_option(arg: *const c_char) -> bool {
    !arg.is_null() && unsafe { byte(arg, 0) == b'-' && byte(arg, 1) != 0 }
}

unsafe fn rotate(argv: *const *mut c_char, from: c_int, middle: c_int, to: c_int) {
    let args = unsafe { core::slice::from_raw_parts_mut(argv as *mut *mut c_char, to as usize) };
    args[from as usize..to as usize].rotate_left((middle - from) as usize);
}

enum Order {
    Permute,
    Stop,
    Return,
}

fn order(options: *const c_char) -> Order {
    match unsafe { byte(options, 0) } {
        b'+' => Order::Stop,
        b'-' => Order::Return,
        _ if crate::env::lookup(b"POSIXLY_CORRECT").is_some() => Order::Stop,
        _ => Order::Permute,
    }
}

unsafe fn short_options(options: *const c_char) -> *const c_char {
    match unsafe { byte(options, 0) } {
        b'+' | b'-' => unsafe { options.add(1) },
        _ => options,
    }
}

unsafe fn find_long(longopts: *const LongOption, name: &[u8]) -> Result<usize, bool> {
    let mut found = None;
    let mut i = 0;
    loop {
        let option = unsafe { &*longopts.add(i) };
        if option.name.is_null() {
            break;
        }
        let candidate = unsafe { core::ffi::CStr::from_ptr(option.name) }.to_bytes();
        if candidate == name {
            return Ok(i);
        }
        if candidate.starts_with(name) {
            if found.is_some() {
                return Err(true);
            }
            found = Some(i);
        }
        i += 1;
    }
    found.ok_or(false)
}

unsafe fn report(argv: *const *mut c_char, what: &str, name: &[u8]) {
    if unsafe { opterr } != 0 {
        let program = unsafe { core::ffi::CStr::from_ptr(*argv) }.to_bytes();
        write_stderr(program);
        write_stderr(what.as_bytes());
        write_stderr(name);
        write_stderr(b"\n");
    }
}

unsafe fn long_option(
    argc: c_int,
    argv: *const *mut c_char,
    options: *const c_char,
    longopts: *const LongOption,
    index: *mut c_int,
    text: *mut c_char,
) -> c_int {
    unsafe {
        let all = core::ffi::CStr::from_ptr(text).to_bytes();
        let (name, value) = match all.iter().position(|&b| b == b'=') {
            Some(eq) => (&all[..eq], Some(text.add(eq + 1))),
            None => (all, None),
        };
        optind += 1;
        let missing = if byte(short_options(options), 0) == b':' {
            MISSING
        } else {
            UNKNOWN
        };
        let i = match find_long(longopts, name) {
            Ok(i) => i,
            Err(ambiguous) => {
                optopt = 0;
                let what = if ambiguous {
                    ": ambiguous option -- "
                } else {
                    ": unrecognized option -- "
                };
                report(argv, what, name);
                return UNKNOWN;
            }
        };
        let option = &*longopts.add(i);
        match (option.has_arg, value) {
            (NO_ARGUMENT, Some(_)) => {
                optopt = option.val;
                report(argv, ": option doesn't take an argument -- ", name);
                return UNKNOWN;
            }
            (REQUIRED_ARGUMENT, None) if optind < argc => {
                optarg = *argv.add(optind as usize);
                optind += 1;
            }
            (REQUIRED_ARGUMENT, None) => {
                optopt = option.val;
                report(argv, ": option requires an argument -- ", name);
                return missing;
            }
            (_, value) => optarg = value.unwrap_or(ptr::null_mut()),
        }
        if !index.is_null() {
            *index = i as c_int;
        }
        match option.flag.is_null() {
            true => option.val,
            false => {
                *option.flag = option.val;
                0
            }
        }
    }
}

unsafe fn long_only_match(longopts: *const LongOption, arg: *mut c_char) -> bool {
    let text = unsafe { core::ffi::CStr::from_ptr(arg.add(1)) }.to_bytes();
    let name = text.split(|&b| b == b'=').next().unwrap_or(text);
    let single_short = name.len() == 1;
    !single_short && unsafe { find_long(longopts, name) }.is_ok()
}

unsafe fn getopt_any(
    argc: c_int,
    argv: *const *mut c_char,
    options: *const c_char,
    longopts: *const LongOption,
    index: *mut c_int,
    long_only: bool,
) -> c_int {
    unsafe {
        if optreset != 0 || optind == 0 {
            optreset = 0;
            optind = optind.max(1);
            NEXT = 0;
            SKIPPED = (optind, optind);
        }
        if SKIPPED.1 != optind && SKIPPED.0 == SKIPPED.1 {
            SKIPPED = (optind, optind);
        }
        if NEXT == 0 {
            optarg = ptr::null_mut();
            let mode = order(options);
            let start = optind;
            while optind < argc && !is_option(*argv.add(optind as usize)) {
                match mode {
                    Order::Stop => return -1,
                    Order::Return => {
                        optarg = *argv.add(optind as usize);
                        optind += 1;
                        return NON_OPTION;
                    }
                    Order::Permute => optind += 1,
                }
            }
            if optind > start {
                let first = if SKIPPED.1 == start { SKIPPED.0 } else { start };
                SKIPPED = (first, optind);
            }
            if optind >= argc {
                optind = SKIPPED.0.min(argc);
                SKIPPED = (optind, optind);
                return -1;
            }
            let arg = *argv.add(optind as usize);
            if byte(arg, 1) == b'-' && byte(arg, 2) == 0 {
                let (first, _) = SKIPPED;
                optind += 1;
                if first < optind - 1 {
                    rotate(argv, first, optind - 1, optind);
                    optind = first + 1;
                }
                SKIPPED = (optind, optind);
                return -1;
            }
        }
        let options_start = optind;
        let arg = *argv.add(optind as usize);
        let result = match NEXT == 0 && !longopts.is_null() {
            true if byte(arg, 1) == b'-' => long_option(argc, argv, options, longopts, index, arg.add(2)),
            true if long_only && long_only_match(longopts, arg) => {
                long_option(argc, argv, options, longopts, index, arg.add(1))
            }
            _ => getopt(argc, argv, short_options(options)),
        };
        let (first, end) = SKIPPED;
        if NEXT == 0 && first < end && end == options_start {
            rotate(argv, first, end, optind);
            let moved = optind - end;
            SKIPPED = (first + moved, optind);
        } else if first == end {
            SKIPPED = (optind, optind);
        }
        result
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getopt_long(
    argc: c_int,
    argv: *const *mut c_char,
    options: *const c_char,
    longopts: *const LongOption,
    index: *mut c_int,
) -> c_int {
    unsafe { getopt_any(argc, argv, options, longopts, index, false) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getopt_long_only(
    argc: c_int,
    argv: *const *mut c_char,
    options: *const c_char,
    longopts: *const LongOption,
    index: *mut c_int,
) -> c_int {
    unsafe { getopt_any(argc, argv, options, longopts, index, true) }
}
