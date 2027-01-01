use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};
use core::ptr;

use crate::malloc::{free, malloc};
use crate::stdio::{EOF, getc, pclose, popen};

const WRDE_APPEND: c_int = 0x1;
const WRDE_DOOFFS: c_int = 0x2;
const WRDE_NOCMD: c_int = 0x4;
const WRDE_REUSE: c_int = 0x8;
const WRDE_SHOWERR: c_int = 0x10;
const WRDE_UNDEF: c_int = 0x20;

const WRDE_BADCHAR: c_int = 1;
const WRDE_BADVAL: c_int = 2;
const WRDE_CMDSUB: c_int = 3;
const WRDE_NOSPACE: c_int = 4;
const WRDE_SYNTAX: c_int = 6;

const SEPARATORS: &[u8] = b"|&;<>{}\n";
const PROBE: &[u8] = b"x";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Single,
    Double,
    Backquote,
    Command,
    Arithmetic,
    Parameter,
    Parenthesis,
}

fn check(text: &[u8], flags: c_int) -> Result<(), c_int> {
    let mut open: Vec<Open> = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let inside = open.last().copied();
        let mut used = 1;
        match (inside, rest[0]) {
            (Some(Open::Single), b'\'') => drop(open.pop()),
            (Some(Open::Single), _) => {}
            (_, b'\\') => used = 2,
            (Some(Open::Double), b'"') | (Some(Open::Backquote), b'`') => drop(open.pop()),
            (_, b'$') if rest.starts_with(b"$((") => {
                open.push(Open::Arithmetic);
                used = 3;
            }
            (_, b'$') if rest.starts_with(b"$(") => {
                substitution_allowed(flags)?;
                open.push(Open::Command);
                used = 2;
            }
            (_, b'$') if rest.starts_with(b"${") => {
                open.push(Open::Parameter);
                used = 2;
            }
            (_, b'`') => {
                substitution_allowed(flags)?;
                open.push(Open::Backquote);
            }
            (Some(Open::Double), _) => {}
            (_, b'\'') => open.push(Open::Single),
            (_, b'"') => open.push(Open::Double),
            (Some(Open::Parameter), b'}') | (Some(Open::Command | Open::Parenthesis), b')') => drop(open.pop()),
            (Some(Open::Arithmetic), b')') if rest.starts_with(b"))") => {
                open.pop();
                used = 2;
            }
            (Some(Open::Command | Open::Parenthesis | Open::Arithmetic), b'(') => open.push(Open::Parenthesis),
            (None, b'(' | b')') => return Err(WRDE_SYNTAX),
            (None, b) if SEPARATORS.contains(&b) => return Err(WRDE_BADCHAR),
            _ => {}
        }
        at += used;
    }
    match open.is_empty() && at == text.len() {
        true => Ok(()),
        false => Err(WRDE_SYNTAX),
    }
}

fn substitution_allowed(flags: c_int) -> Result<(), c_int> {
    match flags & WRDE_NOCMD {
        0 => Ok(()),
        _ => Err(WRDE_CMDSUB),
    }
}

fn shell_command(text: &[u8], flags: c_int) -> Vec<u8> {
    let mut command = Vec::new();
    if flags & WRDE_SHOWERR == 0 {
        command.extend_from_slice(b"exec 2>/dev/null\n");
    }
    if flags & WRDE_UNDEF != 0 {
        command.extend_from_slice(b"set -u\n");
    }
    command.extend_from_slice(b"printf '%s\\0' x ");
    command.extend_from_slice(text);
    command.push(0);
    command
}

fn words_of(text: &[u8], flags: c_int) -> Result<Vec<Vec<u8>>, c_int> {
    let command = shell_command(text, flags);
    let stream = unsafe { popen(command.as_ptr().cast(), c"r".as_ptr()) };
    if stream.is_null() {
        return Err(WRDE_NOSPACE);
    }
    let mut output = Vec::new();
    loop {
        match unsafe { getc(stream) } {
            EOF => break,
            b if output.try_reserve(1).is_ok() => output.push(b as u8),
            _ => {
                unsafe { pclose(stream) };
                return Err(WRDE_NOSPACE);
            }
        }
    }
    let status = unsafe { pclose(stream) };
    let mut words = output.split(|&b| b == 0);
    if status != 0 || words.next() != Some(PROBE) {
        return Err(if flags & WRDE_UNDEF != 0 {
            WRDE_BADVAL
        } else {
            WRDE_SYNTAX
        });
    }
    let mut words: Vec<Vec<u8>> = words.map(<[u8]>::to_vec).collect();
    words.pop();
    Ok(words)
}

#[repr(C)]
pub struct WordExp {
    we_wordc: usize,
    we_wordv: *mut *mut c_char,
    we_offs: usize,
}

fn copied(text: &[u8]) -> Result<*mut c_char, c_int> {
    let copy = malloc(text.len() + 1).cast::<u8>();
    if copy.is_null() {
        return Err(WRDE_NOSPACE);
    }
    unsafe {
        ptr::copy_nonoverlapping(text.as_ptr(), copy, text.len());
        copy.add(text.len()).write(0);
    }
    Ok(copy.cast())
}

fn old_words(out: &WordExp) -> Vec<*mut c_char> {
    if out.we_wordv.is_null() {
        return Vec::new();
    }
    (0..out.we_wordc)
        .map(|i| unsafe { *out.we_wordv.add(out.we_offs + i) })
        .collect()
}

fn expand(text: &[u8], out: &mut WordExp, flags: c_int) -> Result<(), c_int> {
    check(text, flags)?;
    let names = words_of(text, flags)?;
    let reserved = if flags & WRDE_DOOFFS != 0 { out.we_offs } else { 0 };
    let mut words = match flags & WRDE_APPEND {
        0 => Vec::new(),
        _ => old_words(out),
    };
    let kept = words.len();
    let table = malloc((reserved + kept + names.len() + 1) * size_of::<*mut c_char>()).cast::<*mut c_char>();
    if table.is_null() {
        return Err(WRDE_NOSPACE);
    }
    for name in &names {
        match copied(name) {
            Ok(word) => words.push(word),
            Err(e) => {
                words[kept..].iter().for_each(|&w| unsafe { free(w.cast()) });
                unsafe { free(table.cast()) };
                return Err(e);
            }
        }
    }
    let nothing = core::iter::repeat_n(ptr::null_mut(), reserved);
    let entries = nothing.chain(words.iter().copied()).chain([ptr::null_mut()]);
    entries
        .enumerate()
        .for_each(|(i, entry)| unsafe { table.add(i).write(entry) });
    if flags & WRDE_APPEND != 0 {
        unsafe { free(out.we_wordv.cast()) };
    }
    *out = WordExp {
        we_wordc: words.len(),
        we_wordv: table,
        we_offs: reserved,
    };
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wordexp(text: *const c_char, out: *mut WordExp, flags: c_int) -> c_int {
    let Some(out) = (unsafe { out.as_mut() }) else {
        return WRDE_NOSPACE;
    };
    if text.is_null() {
        return WRDE_SYNTAX;
    }
    if flags & WRDE_REUSE != 0 {
        unsafe { wordfree(out) };
    }
    if flags & WRDE_APPEND == 0 {
        out.we_wordc = 0;
        out.we_wordv = ptr::null_mut();
    }
    expand(unsafe { CStr::from_ptr(text) }.to_bytes(), out, flags)
        .err()
        .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wordfree(out: *mut WordExp) {
    if let Some(out) = unsafe { out.as_mut() } {
        old_words(out).into_iter().for_each(|w| unsafe { free(w.cast()) });
        unsafe { free(out.we_wordv.cast()) };
        out.we_wordv = ptr::null_mut();
        out.we_wordc = 0;
    }
}
