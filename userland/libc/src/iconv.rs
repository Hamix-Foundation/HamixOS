use alloc::boxed::Box;
use core::ffi::{CStr, c_char, c_int};

use crate::errno::{self, E2BIG, EBADF, EILSEQ, EINVAL, Errno};

const REPLACEMENT: u32 = b'?' as u32;
const BYTE_ORDER_MARK: u32 = 0xfeff;
const SWAPPED_MARK: u32 = 0xfffe;
const MAX_SCALAR: u32 = 0x10_ffff;
const SURROGATES: core::ops::RangeInclusive<u32> = 0xd800..=0xdfff;
const HIGH_SURROGATES: core::ops::RangeInclusive<u32> = 0xd800..=0xdbff;
const LOW_SURROGATES: core::ops::RangeInclusive<u32> = 0xdc00..=0xdfff;
const FAILED: usize = usize::MAX;
const MAGIC: u32 = 0x6963_6e76;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Order {
    Big,
    Little,
    Marked,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Charset {
    Ascii,
    Latin1,
    Utf8,
    Utf16(Order),
    Utf32(Order),
}

pub struct Converter {
    magic: u32,
    from: Charset,
    to: Charset,
    input_order: Option<Order>,
}

enum Decoded {
    Scalar(u32, usize),
    Mark(Order, usize),
    Incomplete,
    Invalid,
}

fn charset(name: &[u8]) -> Option<Charset> {
    let base = name.split(|&b| b == b'/').next().unwrap_or(name);
    let mut folded = [0u8; 16];
    let length = base.len();
    if length > folded.len() {
        return None;
    }
    for (slot, &b) in folded.iter_mut().zip(base) {
        *slot = b.to_ascii_uppercase();
    }
    let native = match cfg!(target_endian = "little") {
        true => Order::Little,
        false => Order::Big,
    };
    Some(match &folded[..length] {
        b"ASCII" | b"US-ASCII" | b"ANSI_X3.4-1968" => Charset::Ascii,
        b"LATIN1" | b"ISO-8859-1" | b"ISO8859-1" | b"ISO_8859-1" => Charset::Latin1,
        b"UTF-8" | b"UTF8" => Charset::Utf8,
        b"UTF-16" | b"UTF16" => Charset::Utf16(Order::Marked),
        b"UTF-16BE" => Charset::Utf16(Order::Big),
        b"UTF-16LE" => Charset::Utf16(Order::Little),
        b"UTF-32" | b"UTF32" => Charset::Utf32(Order::Marked),
        b"UTF-32BE" | b"UCS-4BE" | b"UCS-4" => Charset::Utf32(Order::Big),
        b"UTF-32LE" | b"UCS-4LE" => Charset::Utf32(Order::Little),
        b"WCHAR_T" => Charset::Utf32(native),
        _ => return None,
    })
}

fn unit(bytes: &[u8], order: Order) -> u32 {
    let mut value = 0u32;
    match order {
        Order::Little => bytes.iter().rev().for_each(|&b| value = value << 8 | u32::from(b)),
        _ => bytes.iter().for_each(|&b| value = value << 8 | u32::from(b)),
    }
    value
}

fn decode_utf8(input: &[u8]) -> Decoded {
    let Some(&lead) = input.first() else {
        return Decoded::Incomplete;
    };
    let (length, initial, minimum) = match lead {
        0x00..=0x7f => return Decoded::Scalar(u32::from(lead), 1),
        0xc2..=0xdf => (2, u32::from(lead & 0x1f), 0x80),
        0xe0..=0xef => (3, u32::from(lead & 0x0f), 0x800),
        0xf0..=0xf4 => (4, u32::from(lead & 0x07), 0x1_0000),
        _ => return Decoded::Invalid,
    };
    let mut scalar = initial;
    for i in 1..length {
        let Some(&b) = input.get(i) else {
            return Decoded::Incomplete;
        };
        if b & 0xc0 != 0x80 {
            return Decoded::Invalid;
        }
        scalar = scalar << 6 | u32::from(b & 0x3f);
    }
    match scalar < minimum || scalar > MAX_SCALAR || SURROGATES.contains(&scalar) {
        true => Decoded::Invalid,
        false => Decoded::Scalar(scalar, length),
    }
}

fn decode_utf16(input: &[u8], order: Order, marked: bool) -> Decoded {
    let Some(first) = input.get(..2) else {
        return Decoded::Incomplete;
    };
    let high = unit(first, order);
    if marked {
        match unit(first, Order::Big) {
            BYTE_ORDER_MARK => return Decoded::Mark(Order::Big, 2),
            SWAPPED_MARK => return Decoded::Mark(Order::Little, 2),
            _ => {}
        }
    }
    if LOW_SURROGATES.contains(&high) {
        return Decoded::Invalid;
    }
    if !HIGH_SURROGATES.contains(&high) {
        return Decoded::Scalar(high, 2);
    }
    let Some(second) = input.get(2..4) else {
        return Decoded::Incomplete;
    };
    let low = unit(second, order);
    match LOW_SURROGATES.contains(&low) {
        true => Decoded::Scalar(0x1_0000 + ((high - 0xd800) << 10 | (low - 0xdc00)), 4),
        false => Decoded::Invalid,
    }
}

fn decode_utf32(input: &[u8], order: Order, marked: bool) -> Decoded {
    let Some(bytes) = input.get(..4) else {
        return Decoded::Incomplete;
    };
    if marked {
        match unit(bytes, Order::Big) {
            BYTE_ORDER_MARK => return Decoded::Mark(Order::Big, 4),
            0xfffe_0000 => return Decoded::Mark(Order::Little, 4),
            _ => {}
        }
    }
    let scalar = unit(bytes, order);
    match scalar > MAX_SCALAR || SURROGATES.contains(&scalar) {
        true => Decoded::Invalid,
        false => Decoded::Scalar(scalar, 4),
    }
}

fn resolved(order: Order, seen: Option<Order>) -> Order {
    match order {
        Order::Marked => seen.unwrap_or(Order::Big),
        fixed => fixed,
    }
}

impl Converter {
    fn decode(&self, input: &[u8]) -> Decoded {
        let unmarked = self.input_order.is_none();
        match self.from {
            Charset::Ascii => match input.first() {
                None => Decoded::Incomplete,
                Some(&b) if b < 0x80 => Decoded::Scalar(u32::from(b), 1),
                Some(_) => Decoded::Invalid,
            },
            Charset::Latin1 => match input.first() {
                None => Decoded::Incomplete,
                Some(&b) => Decoded::Scalar(u32::from(b), 1),
            },
            Charset::Utf8 => decode_utf8(input),
            Charset::Utf16(order) => decode_utf16(
                input,
                resolved(order, self.input_order),
                order == Order::Marked && unmarked,
            ),
            Charset::Utf32(order) => decode_utf32(
                input,
                resolved(order, self.input_order),
                order == Order::Marked && unmarked,
            ),
        }
    }

    fn encode(&self, scalar: u32, out: &mut [u8; 4]) -> (usize, bool) {
        let put = |out: &mut [u8; 4], at: usize, value: u32, width: usize, order: Order| {
            for i in 0..width {
                let shift = match order {
                    Order::Little => 8 * i,
                    _ => 8 * (width - 1 - i),
                };
                out[at + i] = (value >> shift) as u8;
            }
        };
        match self.to {
            Charset::Ascii | Charset::Latin1 => {
                let limit = if self.to == Charset::Ascii { 0x80 } else { 0x100 };
                let exact = scalar < limit;
                out[0] = if exact { scalar as u8 } else { REPLACEMENT as u8 };
                (1, !exact)
            }
            Charset::Utf8 => {
                let c = char::from_u32(scalar).unwrap_or(char::REPLACEMENT_CHARACTER);
                (c.encode_utf8(out).len(), false)
            }
            Charset::Utf16(order) => {
                let order = resolved(order, None);
                match scalar {
                    0..=0xffff => {
                        put(out, 0, scalar, 2, order);
                        (2, false)
                    }
                    _ => {
                        let offset = scalar - 0x1_0000;
                        put(out, 0, 0xd800 | offset >> 10, 2, order);
                        put(out, 2, 0xdc00 | (offset & 0x3ff), 2, order);
                        (4, false)
                    }
                }
            }
            Charset::Utf32(order) => {
                put(out, 0, scalar, 4, resolved(order, None));
                (4, false)
            }
        }
    }

    fn run(&mut self, input: &mut &[u8], output: &mut &mut [u8]) -> Result<usize, Errno> {
        let mut inexact = 0;
        while !input.is_empty() {
            let (scalar, used) = match self.decode(input) {
                Decoded::Scalar(s, used) => (s, used),
                Decoded::Mark(order, used) => {
                    self.input_order = Some(order);
                    *input = &input[used..];
                    continue;
                }
                Decoded::Incomplete => return Err(Errno(EINVAL)),
                Decoded::Invalid => return Err(Errno(EILSEQ)),
            };
            let mut encoded = [0u8; 4];
            let (length, lossy) = self.encode(scalar, &mut encoded);
            if output.len() < length {
                return Err(Errno(E2BIG));
            }
            let (head, tail) = core::mem::take(output).split_at_mut(length);
            head.copy_from_slice(&encoded[..length]);
            *output = tail;
            *input = &input[used..];
            if self.input_order.is_none()
                && matches!(self.from, Charset::Utf16(Order::Marked) | Charset::Utf32(Order::Marked))
            {
                self.input_order = Some(Order::Big);
            }
            inexact += usize::from(lossy);
        }
        Ok(inexact)
    }
}

unsafe fn converter<'a>(cd: *mut Converter) -> Result<&'a mut Converter, Errno> {
    if cd as usize == FAILED {
        return Err(Errno(EBADF));
    }
    match unsafe { cd.as_mut() } {
        Some(c) if c.magic == MAGIC => Ok(c),
        _ => Err(Errno(EBADF)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn iconv_open(to: *const c_char, from: *const c_char) -> *mut Converter {
    let named = |p: *const c_char| match p.is_null() {
        true => None,
        false => charset(unsafe { CStr::from_ptr(p) }.to_bytes()),
    };
    match (named(to), named(from)) {
        (Some(to), Some(from)) => Box::into_raw(Box::new(Converter {
            magic: MAGIC,
            from,
            to,
            input_order: None,
        })),
        _ => {
            errno::set(Errno(EINVAL));
            FAILED as *mut Converter
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn iconv_close(cd: *mut Converter) -> c_int {
    match unsafe { converter(cd) } {
        Ok(c) => {
            c.magic = 0;
            drop(unsafe { Box::from_raw(cd) });
            0
        }
        Err(e) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn iconv(
    cd: *mut Converter,
    in_buffer: *mut *mut c_char,
    in_left: *mut usize,
    out_buffer: *mut *mut c_char,
    out_left: *mut usize,
) -> usize {
    let converted = (|| {
        let c = unsafe { converter(cd) }?;
        if in_buffer.is_null() || unsafe { (*in_buffer).is_null() } {
            c.input_order = None;
            return Ok(0);
        }
        if in_left.is_null() || out_buffer.is_null() || out_left.is_null() || unsafe { (*out_buffer).is_null() } {
            return Err(Errno(EINVAL));
        }
        let (start_in, start_out) = unsafe { (*in_buffer, *out_buffer) };
        let mut input = unsafe { core::slice::from_raw_parts(start_in.cast::<u8>(), *in_left) };
        let mut output = unsafe { core::slice::from_raw_parts_mut(start_out.cast::<u8>(), *out_left) };
        let outcome = c.run(&mut input, &mut output);
        let consumed = unsafe { *in_left } - input.len();
        let produced = unsafe { *out_left } - output.len();
        unsafe {
            *in_buffer = start_in.add(consumed);
            *in_left = input.len();
            *out_buffer = start_out.add(produced);
            *out_left = output.len();
        }
        outcome
    })();
    converted.unwrap_or_else(|e| {
        errno::set(e);
        FAILED
    })
}
