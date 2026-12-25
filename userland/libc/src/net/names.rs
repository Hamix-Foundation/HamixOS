use core::ffi::{c_char, c_int};
use core::slice;

use crate::errno::{self, EMSGSIZE, Errno};

const MAX_NAME_BYTES: usize = 255;
const MAX_LABEL_BYTES: usize = 63;
const MAX_LABELS: usize = 128;
const POINTER: u8 = 0xc0;
const POINTER_OFFSET: usize = 0x3fff;
const POINTER_BYTES: usize = 2;
const ESCAPED: &[u8] = b".\\\"$();@";

struct Text<'a> {
    room: &'a mut [u8],
    used: usize,
}

impl Text<'_> {
    fn push(&mut self, byte: u8) -> Option<()> {
        *self.room.get_mut(self.used)? = byte;
        self.used += 1;
        Some(())
    }

    fn push_label(&mut self, label: &[u8]) -> Option<()> {
        if self.used > 0 {
            self.push(b'.')?;
        }
        for &byte in label {
            match byte {
                _ if ESCAPED.contains(&byte) => {
                    self.push(b'\\')?;
                    self.push(byte)?;
                }
                b'!'..=b'~' => self.push(byte)?,
                _ => {
                    self.push(b'\\')?;
                    for unit in [100, 10, 1] {
                        self.push(b'0' + byte / unit % 10)?;
                    }
                }
            }
        }
        Some(())
    }
}

enum Step<'a> {
    Label(&'a [u8]),
    Jump(usize),
    End,
}

fn step(message: &[u8], at: usize) -> Option<(Step<'_>, usize)> {
    let first = *message.get(at)?;
    match first & POINTER {
        0 if first == 0 => Some((Step::End, at + 1)),
        0 => {
            let end = at + 1 + usize::from(first);
            Some((Step::Label(message.get(at + 1..end)?), end))
        }
        POINTER => {
            let low = *message.get(at + 1)?;
            let target = usize::from(u16::from_be_bytes([first, low])) & POINTER_OFFSET;
            Some((Step::Jump(target), at + POINTER_BYTES))
        }
        _ => None,
    }
}

pub(super) fn skip_name(message: &[u8], mut at: usize) -> Option<usize> {
    loop {
        match step(message, at)? {
            (Step::Label(_), next) => at = next,
            (_, next) => return Some(next),
        }
    }
}

fn expand(message: &[u8], start: usize, out: &mut [u8]) -> Option<usize> {
    let mut text = Text { room: out, used: 0 };
    let mut at = start;
    let mut limit = start;
    let mut consumed = None;
    let mut encoded = 0;
    loop {
        let (found, next) = step(message, at)?;
        match found {
            Step::Label(label) => {
                encoded += label.len() + 1;
                if encoded > MAX_NAME_BYTES {
                    return None;
                }
                text.push_label(label)?;
                at = next;
            }
            Step::Jump(target) if target < limit => {
                consumed.get_or_insert(next);
                limit = target;
                at = target;
            }
            Step::Jump(_) => return None,
            Step::End => {
                text.push(0)?;
                return Some(consumed.unwrap_or(next) - start);
            }
        }
    }
}

fn next_byte(text: &[u8]) -> Option<(u8, bool, &[u8])> {
    match text {
        [b'\\', a @ b'0'..=b'9', b @ b'0'..=b'9', c @ b'0'..=b'9', rest @ ..] => {
            let value = [a, b, c].into_iter().fold(0, |v: u32, d| v * 10 + u32::from(d - b'0'));
            Some((u8::try_from(value).ok()?, true, rest))
        }
        [b'\\', byte, rest @ ..] => Some((*byte, true, rest)),
        [b'\\'] | [] => None,
        [byte, rest @ ..] => Some((*byte, false, rest)),
    }
}

fn encode(mut text: &[u8], out: &mut [u8; MAX_NAME_BYTES]) -> Option<usize> {
    if text == b"." {
        text = b"";
    }
    let mut used = 0;
    while !text.is_empty() {
        let length_at = used;
        used += 1;
        while !text.is_empty() {
            let (byte, escaped, rest) = next_byte(text)?;
            text = rest;
            if byte == b'.' && !escaped {
                break;
            }
            *out.get_mut(used)? = byte;
            used += 1;
        }
        let length = used - length_at - 1;
        if !(1..=MAX_LABEL_BYTES).contains(&length) {
            return None;
        }
        *out.get_mut(length_at)? = length as u8;
    }
    *out.get_mut(used)? = 0;
    Some(used + 1)
}

fn same_name(message: &[u8], mut at: usize, name: &[u8]) -> bool {
    let mut wanted = 0;
    for _ in 0..MAX_LABELS {
        let Some((found, next)) = step(message, at) else {
            return false;
        };
        let expected = name.get(wanted).map_or(0, |&n| usize::from(n));
        match found {
            Step::End => return expected == 0,
            Step::Jump(target) if target < at => at = target,
            Step::Jump(_) => return false,
            Step::Label(label) => {
                let same = name
                    .get(wanted + 1..wanted + 1 + expected)
                    .is_some_and(|wanted| wanted.eq_ignore_ascii_case(label));
                if !same {
                    return false;
                }
                wanted += expected + 1;
                at = next;
            }
        }
    }
    false
}

fn invalid() -> c_int {
    errno::status(Err(Errno(EMSGSIZE)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dn_expand(
    message: *const u8,
    end: *const u8,
    name: *const u8,
    out: *mut c_char,
    room: c_int,
) -> c_int {
    let total = (end as usize).saturating_sub(message as usize);
    let start = (name as usize).wrapping_sub(message as usize);
    let room = usize::try_from(room).unwrap_or(0);
    if start >= total || room == 0 {
        return invalid();
    }
    let message = unsafe { slice::from_raw_parts(message, total) };
    let out = unsafe { slice::from_raw_parts_mut(out.cast::<u8>(), room) };
    expand(message, start, out).map_or_else(invalid, |used| used as c_int)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dn_skipname(name: *const u8, end: *const u8) -> c_int {
    let left = (end as usize).saturating_sub(name as usize);
    if left == 0 {
        return invalid();
    }
    let bytes = unsafe { slice::from_raw_parts(name, left) };
    skip_name(bytes, 0).map_or_else(invalid, |next| next as c_int)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ns_name_skip(name: *mut *const u8, end: *const u8) -> c_int {
    let used = unsafe { dn_skipname(*name, end) };
    match usize::try_from(used) {
        Ok(used) => {
            unsafe { *name = (*name).add(used) };
            0
        }
        Err(_) => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ns_name_uncompress(
    message: *const u8,
    end: *const u8,
    name: *const u8,
    out: *mut c_char,
    room: usize,
) -> c_int {
    unsafe { dn_expand(message, end, name, out, c_int::try_from(room).unwrap_or(c_int::MAX)) }
}

unsafe fn remembered(names: *mut *const u8, last: *mut *const u8) -> (usize, usize) {
    if names.is_null() || last <= names {
        return (0, 0);
    }
    let room = unsafe { last.offset_from(names) } as usize;
    let used = (0..room).take_while(|&i| !unsafe { *names.add(i) }.is_null()).count();
    (used, room)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn dn_comp(
    text: *const c_char,
    out: *mut u8,
    room: c_int,
    names: *mut *const u8,
    last: *mut *const u8,
) -> c_int {
    let mut encoded = [0; MAX_NAME_BYTES];
    let text = unsafe { core::ffi::CStr::from_ptr(text) }.to_bytes();
    let Some(length) = encode(text, &mut encoded) else {
        return invalid();
    };
    let (used, slots) = unsafe { remembered(names, last) };
    let message = match used {
        0 => out.cast_const(),
        _ => unsafe { *names },
    };
    let written = (out as usize).saturating_sub(message as usize);
    let before = match used {
        0 => &[][..],
        _ => unsafe { slice::from_raw_parts(message, written) },
    };
    let earlier = |suffix: &[u8]| {
        (1..used)
            .map(|i| (unsafe { *names.add(i) } as usize).wrapping_sub(message as usize))
            .find(|&at| at <= POINTER_OFFSET && same_name(before, at, suffix))
    };
    let mut kept = 0;
    let mut pointer = None;
    while encoded[kept] != 0 {
        pointer = earlier(&encoded[kept..length]);
        if pointer.is_some() {
            break;
        }
        kept += 1 + usize::from(encoded[kept]);
    }
    let tail = pointer.map(|at| (at as u16 | u16::from(POINTER) << 8).to_be_bytes());
    let tail = tail.as_ref().map_or(&[0][..], |bytes| &bytes[..]);
    if usize::try_from(room).unwrap_or(0) < kept + tail.len() {
        return invalid();
    }
    unsafe {
        core::ptr::copy_nonoverlapping(encoded.as_ptr(), out, kept);
        core::ptr::copy_nonoverlapping(tail.as_ptr(), out.add(kept), tail.len());
    }
    if used > 0 {
        let labels = core::iter::successors(Some(0), |&at| Some(at + 1 + usize::from(encoded[at])));
        let fresh = labels.take_while(|&at| at < kept);
        for (at, slot) in fresh.zip(used..slots.saturating_sub(1)) {
            unsafe {
                names.add(slot).write(out.add(at));
                names.add(slot + 1).write(core::ptr::null());
            }
        }
    }
    (kept + tail.len()) as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ns_get16(from: *const u8) -> u32 {
    u32::from(u16::from_be_bytes(unsafe { from.cast::<[u8; 2]>().read() }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ns_get32(from: *const u8) -> u64 {
    u64::from(u32::from_be_bytes(unsafe { from.cast::<[u8; 4]>().read() }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ns_put16(value: u32, to: *mut u8) {
    unsafe { to.cast::<[u8; 2]>().write((value as u16).to_be_bytes()) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ns_put32(value: u64, to: *mut u8) {
    unsafe { to.cast::<[u8; 4]>().write((value as u32).to_be_bytes()) };
}
