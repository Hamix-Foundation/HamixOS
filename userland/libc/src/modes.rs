use core::ffi::{c_char, c_int, c_long, c_void};
use core::ptr;

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::errno::{self, EINVAL, Errno};
use crate::path::c_bytes;

const SET_IDS: u16 = 0o6000;
const STICKY: u16 = 0o1000;
const EVERYONE: u16 = 0o777;
const ANY_EXECUTE: u16 = 0o111;
const DIRECTORY: u16 = 0o040000;
const TYPE_MASK: u16 = 0o170000;
const ALL_BITS: u16 = 0o7777;

#[derive(Clone, Copy)]
enum Permissions {
    Bits { bits: u16, execute_if_any: bool },
    Copied { shift: u32 },
}

#[derive(Clone, Copy)]
struct Change {
    who: u16,
    masked: u16,
    operator: u8,
    permissions: Permissions,
}

pub struct Modes {
    changes: Vec<Change>,
}

impl Change {
    fn value(self, mode: u16) -> u16 {
        let wanted = match self.permissions {
            Permissions::Bits { bits, execute_if_any } => {
                let execute = execute_if_any && (mode & TYPE_MASK == DIRECTORY || mode & ANY_EXECUTE != 0);
                if execute { bits | ANY_EXECUTE } else { bits }
            }
            Permissions::Copied { shift } => (mode >> shift & 7) * ANY_EXECUTE,
        };
        wanted & self.who & !self.masked
    }

    fn apply(self, mode: u16) -> u16 {
        let value = self.value(mode);
        match self.operator {
            b'+' => mode | value,
            b'-' => mode & !value,
            _ => mode & !(self.who & !STICKY) | value,
        }
    }
}

fn octal(text: &[u8]) -> Option<Vec<Change>> {
    let text = core::str::from_utf8(text).ok()?;
    let bits = u16::from_str_radix(text, 8).ok().filter(|bits| *bits <= ALL_BITS)?;
    Some(Vec::from([
        Change {
            who: ALL_BITS,
            masked: 0,
            operator: b'-',
            permissions: Permissions::Bits {
                bits: ALL_BITS,
                execute_if_any: false,
            },
        },
        Change {
            who: ALL_BITS,
            masked: 0,
            operator: b'+',
            permissions: Permissions::Bits {
                bits,
                execute_if_any: false,
            },
        },
    ]))
}

fn who_of(text: &[u8]) -> (u16, usize) {
    let named = text.iter().take_while(|b| b"ugoa".contains(b)).count();
    let who = text[..named].iter().fold(0, |who, b| {
        who | match b {
            b'u' => 0o4700,
            b'g' => 0o2070,
            b'o' => 0o007,
            _ => SET_IDS | EVERYONE,
        }
    });
    (who, named)
}

fn permissions_of(text: &[u8]) -> Option<(Permissions, usize)> {
    let copied = match text.first() {
        Some(b'u') => Some(6),
        Some(b'g') => Some(3),
        Some(b'o') => Some(0),
        _ => None,
    };
    if let Some(shift) = copied {
        return Some((Permissions::Copied { shift }, 1));
    }
    let end = text.iter().position(|b| b"+-=,".contains(b)).unwrap_or(text.len());
    let mut execute_if_any = false;
    let mut bits = 0;
    for b in &text[..end] {
        bits |= match b {
            b'r' => 0o444,
            b'w' => 0o222,
            b'x' => ANY_EXECUTE,
            b's' => SET_IDS,
            b't' => STICKY,
            b'X' => {
                execute_if_any = true;
                0
            }
            _ => return None,
        };
    }
    Some((Permissions::Bits { bits, execute_if_any }, end))
}

fn symbolic(text: &[u8], mask: u16) -> Option<Vec<Change>> {
    let mut changes = Vec::new();
    for clause in text.split(|&b| b == b',') {
        let (named, used) = who_of(clause);
        let (who, masked) = match named {
            0 => (ALL_BITS, mask),
            who => (who | STICKY, 0),
        };
        let mut rest = &clause[used..];
        if rest.is_empty() {
            return None;
        }
        while let Some((&operator, after)) = rest.split_first() {
            if !b"+-=".contains(&operator) {
                return None;
            }
            let (permissions, used) = permissions_of(after)?;
            changes.push(Change {
                who,
                masked,
                operator,
                permissions,
            });
            rest = &after[used..];
        }
    }
    Some(changes)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setmode(text: *const c_char) -> *mut c_void {
    let parsed = c_bytes(text).ok().filter(|t| !t.is_empty()).and_then(|t| match t[0] {
        b'0'..=b'7' => octal(t),
        _ => symbolic(t, crate::perm::current()),
    });
    match parsed {
        Some(changes) => Box::into_raw(Box::new(Modes { changes })).cast(),
        None => {
            errno::set(Errno(EINVAL));
            ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getmode(modes: *const c_void, mode: u16) -> u16 {
    match unsafe { modes.cast::<Modes>().as_ref() } {
        Some(modes) => modes.changes.iter().fold(mode, |mode, change| change.apply(mode)),
        None => mode,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn freemode(modes: *mut c_void) {
    if !modes.is_null() {
        drop(unsafe { Box::from_raw(modes.cast::<Modes>()) });
    }
}

const DEFAULT_BLOCK: c_long = 512;
const LARGEST_BLOCK: c_long = 1 << 30;

fn block_size(text: &[u8]) -> Option<c_long> {
    let digits = text.iter().take_while(|b| b.is_ascii_digit()).count();
    let count: c_long = match digits {
        0 => 1,
        _ => core::str::from_utf8(&text[..digits]).ok()?.parse().ok()?,
    };
    let unit: c_long = match &text[digits..] {
        b"" => 1,
        b"K" | b"k" => 1 << 10,
        b"M" | b"m" => 1 << 20,
        b"G" | b"g" => 1 << 30,
        _ => return None,
    };
    let size = count.checked_mul(unit)?;
    Some(size.clamp(DEFAULT_BLOCK, LARGEST_BLOCK) / DEFAULT_BLOCK * DEFAULT_BLOCK)
}

static mut BLOCK_HEADER: [c_char; 32] = [0; 32];

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getbsize(header_length: *mut c_int, block: *mut c_long) -> *mut c_char {
    let size = crate::env::value(b"BLOCKSIZE")
        .and_then(block_size)
        .unwrap_or(DEFAULT_BLOCK);
    let header = match size {
        s if s % (1 << 30) == 0 => alloc::format!("{}G-blocks", s >> 30),
        s if s % (1 << 20) == 0 => alloc::format!("{}M-blocks", s >> 20),
        s if s % (1 << 10) == 0 => alloc::format!("{}K-blocks", s >> 10),
        s => alloc::format!("{s}-blocks"),
    };
    let out = (&raw mut BLOCK_HEADER).cast::<c_char>();
    unsafe {
        ptr::copy_nonoverlapping(header.as_ptr().cast(), out, header.len());
        out.add(header.len()).write(0);
        header_length.write(header.len() as c_int);
        block.write(size);
    }
    out
}
