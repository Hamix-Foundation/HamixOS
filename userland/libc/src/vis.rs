use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};

use crate::errno::{self, EINVAL, ENOSPC, Errno};

const VIS_OCTAL: c_int = 0x01;
const VIS_CSTYLE: c_int = 0x02;
const VIS_SP: c_int = 0x04;
const VIS_TAB: c_int = 0x08;
const VIS_NL: c_int = 0x10;
const VIS_SAFE: c_int = 0x20;
const VIS_NOSLASH: c_int = 0x40;
const VIS_GLOB: c_int = 0x100;
const VIS_DQ: c_int = 0x8000;
const LONGEST: usize = 4;

fn kept(c: u8, flags: c_int) -> bool {
    match c {
        b' ' => flags & VIS_SP == 0,
        b'\t' => flags & VIS_TAB == 0,
        b'\n' => flags & VIS_NL == 0,
        b'"' => flags & VIS_DQ == 0,
        b'*' | b'?' | b'[' | b'#' => flags & VIS_GLOB == 0,
        0x08 | 0x07 | b'\r' => flags & VIS_SAFE != 0,
        _ => c.is_ascii_graphic(),
    }
}

fn letter(c: u8) -> Option<u8> {
    Some(match c {
        b'\n' => b'n',
        b'\r' => b'r',
        0x08 => b'b',
        0x07 => b'a',
        0x0b => b'v',
        b'\t' => b't',
        0x0c => b'f',
        b' ' => b's',
        _ => return None,
    })
}

fn encode(c: u8, flags: c_int, next: u8, out: &mut Vec<u8>) {
    if kept(c, flags) {
        if c == b'\\' && flags & VIS_NOSLASH == 0 {
            out.push(b'\\');
        }
        out.push(c);
        return;
    }
    let octal = |out: &mut Vec<u8>| out.extend([b'\\', b'0' + (c >> 6), b'0' + (c >> 3 & 7), b'0' + (c & 7)]);
    if flags & VIS_CSTYLE != 0 {
        if let Some(letter) = letter(c) {
            out.extend([b'\\', letter]);
            return;
        }
        if c == 0 {
            match (b'0'..=b'7').contains(&next) {
                true => out.extend(b"\\000"),
                false => out.extend(b"\\0"),
            }
            return;
        }
    }
    if flags & VIS_OCTAL != 0 || c & 0x7f == b' ' || c.is_ascii_graphic() {
        return octal(out);
    }
    if flags & VIS_NOSLASH == 0 {
        out.push(b'\\');
    }
    let low = c & 0x7f;
    if c & 0x80 != 0 {
        out.push(b'M');
    }
    match low {
        0x7f => out.extend(b"^?"),
        l if l < b' ' => out.extend([b'^', l + b'@']),
        l => out.extend([b'-', l]),
    }
}

fn encode_all(text: &[u8], flags: c_int) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * LONGEST);
    for (i, &c) in text.iter().enumerate() {
        encode(c, flags, text.get(i + 1).copied().unwrap_or(0), &mut out);
    }
    out
}

fn put(text: &[u8], out: *mut c_char) -> *mut c_char {
    unsafe {
        core::ptr::copy_nonoverlapping(text.as_ptr(), out.cast(), text.len());
        let end = out.add(text.len());
        end.write(0);
        end
    }
}

fn put_within(text: &[u8], out: *mut c_char, size: usize) -> c_int {
    if text.len() >= size {
        return errno::status(Err(Errno(ENOSPC)));
    }
    put(text, out);
    text.len() as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vis(out: *mut c_char, c: c_int, flags: c_int, next: c_int) -> *mut c_char {
    let mut encoded = Vec::with_capacity(LONGEST);
    encode(c as u8, flags, next as u8, &mut encoded);
    put(&encoded, out)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strvis(out: *mut c_char, text: *const c_char, flags: c_int) -> c_int {
    let encoded = encode_all(unsafe { CStr::from_ptr(text) }.to_bytes(), flags);
    put(&encoded, out);
    encoded.len() as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strnvis(out: *mut c_char, size: usize, text: *const c_char, flags: c_int) -> c_int {
    put_within(
        &encode_all(unsafe { CStr::from_ptr(text) }.to_bytes(), flags),
        out,
        size,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strvisx(out: *mut c_char, text: *const c_char, length: usize, flags: c_int) -> c_int {
    let encoded = encode_all(unsafe { core::slice::from_raw_parts(text.cast(), length) }, flags);
    put(&encoded, out);
    encoded.len() as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strnvisx(
    out: *mut c_char,
    size: usize,
    text: *const c_char,
    length: usize,
    flags: c_int,
) -> c_int {
    put_within(
        &encode_all(unsafe { core::slice::from_raw_parts(text.cast(), length) }, flags),
        out,
        size,
    )
}

fn control(c: u8) -> u8 {
    match c {
        b'?' => 0x7f,
        c => c & 0x1f,
    }
}

fn octal(text: &[u8]) -> Option<(u8, usize)> {
    let digits = text.iter().take(3).take_while(|d| (b'0'..=b'7').contains(d)).count();
    let value = text[..digits].iter().fold(0u32, |v, d| v << 3 | u32::from(d - b'0'));
    (digits > 0).then_some((value as u8, digits))
}

fn decode_escape(text: &[u8]) -> Option<(Option<u8>, usize)> {
    let one = |c: u8| Some((Some(c), 1));
    match text {
        [b'0'..=b'7', ..] => octal(text).map(|(c, used)| (Some(c), used)),
        [b'M', b'-', c, ..] => Some((Some(c | 0x80), 3)),
        [b'M', b'^', c, ..] => Some((Some(control(*c) | 0x80), 3)),
        [b'^', c, ..] => Some((Some(control(*c)), 2)),
        [b'n', ..] => one(b'\n'),
        [b'r', ..] => one(b'\r'),
        [b'b', ..] => one(0x08),
        [b'a', ..] => one(0x07),
        [b'v', ..] => one(0x0b),
        [b't', ..] => one(b'\t'),
        [b'f', ..] => one(0x0c),
        [b's', ..] => one(b' '),
        [b'E', ..] => one(0x1b),
        [b'\n' | b'$', ..] => Some((None, 1)),
        [c @ (b'\\' | b'"' | b'*' | b'?' | b'[' | b'#'), ..] => one(*c),
        _ => None,
    }
}

fn decode(mut text: &[u8]) -> Result<Vec<u8>, Errno> {
    let mut out = Vec::with_capacity(text.len());
    while let Some((&c, rest)) = text.split_first() {
        text = rest;
        if c != b'\\' {
            out.push(c);
            continue;
        }
        let (decoded, used) = decode_escape(text).ok_or(Errno(EINVAL))?;
        out.extend(decoded);
        text = &text[used..];
    }
    Ok(out)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strunvis(out: *mut c_char, text: *const c_char) -> c_int {
    match decode(unsafe { CStr::from_ptr(text) }.to_bytes()) {
        Ok(decoded) => {
            put(&decoded, out);
            decoded.len() as c_int
        }
        Err(e) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strnunvis(out: *mut c_char, size: usize, text: *const c_char) -> c_int {
    match decode(unsafe { CStr::from_ptr(text) }.to_bytes()) {
        Ok(decoded) => put_within(&decoded, out, size),
        Err(e) => errno::status(Err(e)),
    }
}

const VIS_NOESCAPE: c_int = 0x0400;
const UNVIS_VALID: c_int = 1;
const UNVIS_VALIDPUSH: c_int = 2;
const UNVIS_NOCHAR: c_int = 3;
const UNVIS_SYNBAD: c_int = -1;
const UNVIS_END: c_int = 1;
const PENDING_SHIFT: u32 = 8;
const LONGEST_ESCAPE: usize = 3;

struct Pending {
    bytes: [u8; LONGEST_ESCAPE],
    count: usize,
    started: bool,
}

impl Pending {
    const fn unpack(state: c_int) -> Self {
        let [flags, a, b, c] = (state as u32).to_le_bytes();
        Self {
            bytes: [a, b, c],
            count: (flags >> 1) as usize & LONGEST_ESCAPE,
            started: flags & 1 != 0,
        }
    }

    fn pack(&self) -> c_int {
        let held = self.bytes[..self.count].iter().rev();
        let bytes = held.fold(0u32, |all, &b| all << PENDING_SHIFT | u32::from(b));
        (bytes << PENDING_SHIFT | (self.count as u32) << 1 | u32::from(self.started)) as c_int
    }

    fn may_continue(&self) -> bool {
        match &self.bytes[..self.count] {
            [] | [b'M'] | [b'M', b'-' | b'^'] | [b'^'] => true,
            digits => digits.iter().all(|d| (b'0'..=b'7').contains(d)) && digits.len() < LONGEST_ESCAPE,
        }
    }

    fn finish(&self) -> Option<Option<u8>> {
        let text = &self.bytes[..self.count];
        decode_escape(text)
            .filter(|&(_, used)| used == text.len())
            .map(|(c, _)| c)
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn unvis(out: *mut c_char, c: c_int, state: *mut c_int, flag: c_int) -> c_int {
    let mut pending = Pending::unpack(unsafe { state.read() });
    let put = |decoded: Option<u8>, valid: c_int| match decoded {
        Some(byte) => {
            unsafe { out.write(byte as c_char) };
            valid
        }
        None => UNVIS_NOCHAR,
    };
    let settle = |pending: Pending| unsafe { state.write(pending.pack()) };
    let idle = || Pending::unpack(0);
    if flag & UNVIS_END != 0 {
        settle(idle());
        return match pending.started {
            false => UNVIS_NOCHAR,
            true => pending.finish().map_or(UNVIS_SYNBAD, |c| put(c, UNVIS_VALID)),
        };
    }
    let c = c as u8;
    if !pending.started {
        if c != b'\\' {
            return put(Some(c), UNVIS_VALID);
        }
        pending.started = true;
        settle(pending);
        return 0;
    }
    let digits = pending.count > 0 && pending.bytes[0].is_ascii_digit();
    if digits && !(b'0'..=b'7').contains(&c) {
        settle(idle());
        return pending.finish().map_or(UNVIS_SYNBAD, |c| put(c, UNVIS_VALIDPUSH));
    }
    pending.bytes[pending.count] = c;
    pending.count += 1;
    if pending.may_continue() {
        settle(pending);
        return 0;
    }
    settle(idle());
    pending.finish().map_or(UNVIS_SYNBAD, |c| put(c, UNVIS_VALID))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strunvisx(out: *mut c_char, text: *const c_char, flags: c_int) -> c_int {
    match flags & VIS_NOESCAPE {
        0 => unsafe { strunvis(out, text) },
        _ => {
            let text = unsafe { CStr::from_ptr(text) }.to_bytes();
            put(text, out);
            text.len() as c_int
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nvis(out: *mut c_char, size: usize, c: c_int, flags: c_int, next: c_int) -> *mut c_char {
    let mut encoded = Vec::with_capacity(LONGEST);
    encode(c as u8, flags, next as u8, &mut encoded);
    match encoded.len() < size {
        true => put(&encoded, out),
        false => {
            errno::set(Errno(ENOSPC));
            core::ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn stravis(out: *mut *mut c_char, text: *const c_char, flags: c_int) -> c_int {
    let encoded = encode_all(unsafe { CStr::from_ptr(text) }.to_bytes(), flags);
    let copy = crate::malloc::malloc(encoded.len() + 1).cast::<c_char>();
    unsafe { out.write(copy) };
    if copy.is_null() {
        return errno::status(Err(Errno(crate::errno::ENOMEM)));
    }
    put(&encoded, copy);
    encoded.len() as c_int
}
