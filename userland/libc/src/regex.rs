use alloc::boxed::Box;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr;

use hxregex::{Error, Options, Regex, Syntax};

pub const REG_EXTENDED: c_int = 0o1;
pub const REG_ICASE: c_int = 0o2;
pub const REG_NOSUB: c_int = 0o4;
pub const REG_NEWLINE: c_int = 0o10;
pub const REG_NOSPEC: c_int = 0o20;

pub const REG_NOTBOL: c_int = 0o1;
pub const REG_NOTEOL: c_int = 0o2;
pub const REG_STARTEND: c_int = 0o4;

pub const REG_NOMATCH: c_int = 1;
pub const REG_BADPAT: c_int = 2;
pub const REG_ECTYPE: c_int = 4;
pub const REG_EESCAPE: c_int = 5;
pub const REG_ESUBREG: c_int = 6;
pub const REG_EBRACK: c_int = 7;
pub const REG_EPAREN: c_int = 8;
pub const REG_EBRACE: c_int = 9;
pub const REG_BADBR: c_int = 10;
pub const REG_ERANGE: c_int = 11;
pub const REG_ESPACE: c_int = 12;
pub const REG_BADRPT: c_int = 13;

#[repr(C)]
pub struct RegexT {
    re_nsub: usize,
    compiled: *mut c_void,
    flags: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RegMatch {
    rm_so: i64,
    rm_eo: i64,
}

fn code(e: Error) -> c_int {
    match e {
        Error::BadPattern => REG_BADPAT,
        Error::BadBracket => REG_ERANGE,
        Error::BadClass => REG_ECTYPE,
        Error::BadEscape => REG_EESCAPE,
        Error::BadBackref => REG_ESUBREG,
        Error::UnbalancedParen => REG_EPAREN,
        Error::UnbalancedBracket => REG_EBRACK,
        Error::UnbalancedBrace => REG_EBRACE,
        Error::BadBrace => REG_BADBR,
        Error::BadRepeat => REG_BADRPT,
        Error::TooComplex | Error::TooManySteps => REG_ESPACE,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn regcomp(preg: *mut RegexT, pattern: *const c_char, flags: c_int) -> c_int {
    let (Some(preg), false) = (unsafe { preg.as_mut() }, pattern.is_null()) else {
        return REG_BADPAT;
    };
    let syntax = Syntax {
        extended: flags & REG_EXTENDED != 0,
        ignore_case: flags & REG_ICASE != 0,
        newline: flags & REG_NEWLINE != 0,
        literal: flags & REG_NOSPEC != 0,
    };
    match Regex::new(unsafe { CStr::from_ptr(pattern) }.to_bytes(), syntax) {
        Ok(regex) => {
            preg.re_nsub = regex.groups() - 1;
            preg.flags = flags;
            preg.compiled = Box::into_raw(Box::new(regex)).cast();
            0
        }
        Err(e) => code(e),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn regexec(
    preg: *const RegexT,
    text: *const c_char,
    count: usize,
    matches: *mut RegMatch,
    flags: c_int,
) -> c_int {
    let Some(preg) = (unsafe { preg.as_ref() }) else {
        return REG_BADPAT;
    };
    let Some(regex) = (unsafe { preg.compiled.cast::<Regex>().as_ref() }) else {
        return REG_BADPAT;
    };
    if text.is_null() {
        return REG_NOMATCH;
    }
    let wanted = match preg.flags & REG_NOSUB != 0 || matches.is_null() {
        true => 0,
        false => count,
    };
    let (base, bytes) = match flags & REG_STARTEND != 0 && !matches.is_null() {
        true => {
            let span = unsafe { *matches };
            let (Ok(start), Ok(end)) = (usize::try_from(span.rm_so), usize::try_from(span.rm_eo)) else {
                return REG_BADPAT;
            };
            if end < start {
                return REG_BADPAT;
            }
            let all = unsafe { core::slice::from_raw_parts(text.cast::<u8>(), end) };
            (start, &all[start..])
        }
        false => (0, unsafe { CStr::from_ptr(text) }.to_bytes()),
    };
    let options = Options {
        not_bol: flags & REG_NOTBOL != 0,
        not_eol: flags & REG_NOTEOL != 0,
    };
    match regex.find_groups(bytes, wanted, options) {
        Ok(Some(groups)) => {
            for i in 0..wanted {
                let span = match groups.get(i).copied().flatten() {
                    Some(m) => RegMatch {
                        rm_so: (base + m.start) as i64,
                        rm_eo: (base + m.end) as i64,
                    },
                    None => RegMatch { rm_so: -1, rm_eo: -1 },
                };
                unsafe { matches.add(i).write(span) };
            }
            0
        }
        Ok(None) => REG_NOMATCH,
        Err(e) => code(e),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn regfree(preg: *mut RegexT) {
    if let Some(preg) = unsafe { preg.as_mut() }
        && !preg.compiled.is_null()
    {
        drop(unsafe { Box::from_raw(preg.compiled.cast::<Regex>()) });
        preg.compiled = ptr::null_mut();
    }
}

fn message(error: c_int) -> &'static [u8] {
    match error {
        0 => b"success\0",
        REG_NOMATCH => b"regexec() failed to match\0",
        REG_BADPAT => b"invalid regular expression\0",
        REG_ECTYPE => b"invalid character class\0",
        REG_EESCAPE => b"trailing backslash (\\)\0",
        REG_ESUBREG => b"invalid backreference number\0",
        REG_EBRACK => b"brackets ([ ]) not balanced\0",
        REG_EPAREN => b"parentheses not balanced\0",
        REG_EBRACE => b"braces not balanced\0",
        REG_BADBR => b"invalid repetition count(s)\0",
        REG_ERANGE => b"invalid character range\0",
        REG_ESPACE => b"out of memory\0",
        REG_BADRPT => b"repetition-operator operand invalid\0",
        _ => b"unknown regexp error\0",
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn regerror(error: c_int, _preg: *const RegexT, out: *mut c_char, size: usize) -> usize {
    let text = message(error);
    if !out.is_null() && size > 0 {
        let n = (text.len() - 1).min(size - 1);
        unsafe {
            ptr::copy_nonoverlapping(text.as_ptr(), out.cast::<u8>(), n);
            *out.add(n) = 0;
        }
    }
    text.len()
}
