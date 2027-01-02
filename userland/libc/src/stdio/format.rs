use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::ffi::{CStr, VaList, c_char, c_int, c_long, c_uint, c_void};
use core::iter::repeat_n;

use crate::errno::{EILSEQ, EINVAL, ENOMEM, EOVERFLOW, Errno};
use crate::long::Long;
use crate::long::text::{self, Binary};
use crate::wide::WChar;

#[derive(Clone, Copy, Default)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alternate: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
    counts_characters: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Length {
    Char,
    Short,
    Int,
    Long,
    LongLong,
    Size,
    Max,
    Diff,
    LongDouble,
}

struct Parser<'a> {
    fmt: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.fmt.get(self.at).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.at += 1;
        Some(b)
    }

    fn number(&mut self) -> usize {
        let mut n: usize = 0;
        while let Some(d) = self.peek().filter(u8::is_ascii_digit) {
            n = n.saturating_mul(10).saturating_add(usize::from(d - b'0'));
            self.at += 1;
        }
        n
    }
}

fn pad(out: &mut Vec<u8>, byte: u8, count: usize) {
    out.extend(repeat_n(byte, count));
}

fn emit(out: &mut Vec<u8>, spec: &Spec, prefix: &[u8], body: &[u8], zero_pad: bool) {
    let len = prefix.len() + body.len();
    let fill = spec.width.saturating_sub(len);
    match (spec.left, zero_pad) {
        (true, _) => {
            out.extend_from_slice(prefix);
            out.extend_from_slice(body);
            pad(out, b' ', fill);
        }
        (false, true) => {
            out.extend_from_slice(prefix);
            pad(out, b'0', fill);
            out.extend_from_slice(body);
        }
        (false, false) => {
            pad(out, b' ', fill);
            out.extend_from_slice(prefix);
            out.extend_from_slice(body);
        }
    }
}

const LONGEST_INTEGER: usize = 22;

struct Digits {
    buffer: [u8; LONGEST_INTEGER],
    start: usize,
}

impl Digits {
    fn new(mut value: u64, conversion: u8) -> Self {
        let table: &[u8; 16] = if conversion == b'X' {
            b"0123456789ABCDEF"
        } else {
            b"0123456789abcdef"
        };
        let mut buffer = [0; LONGEST_INTEGER];
        let mut start = LONGEST_INTEGER;
        let mut push = |digit: u64| {
            start -= 1;
            buffer[start] = table[digit as usize];
        };
        match conversion {
            b'o' => {
                while value != 0 {
                    push(value & 7);
                    value >>= 3;
                }
            }
            b'x' | b'X' | b'p' => {
                while value != 0 {
                    push(value & 15);
                    value >>= 4;
                }
            }
            _ => {
                while value != 0 {
                    push(value % 10);
                    value /= 10;
                }
            }
        }
        Self { buffer, start }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.buffer[self.start..]
    }
}

fn sign(spec: &Spec, negative: bool) -> &'static [u8] {
    match (negative, spec.plus, spec.space) {
        (true, _, _) => b"-",
        (false, true, _) => b"+",
        (false, false, true) => b" ",
        _ => b"",
    }
}

fn integer(out: &mut Vec<u8>, spec: &Spec, negative: bool, magnitude: u64, conversion: u8) {
    let digits = Digits::new(magnitude, conversion);
    let body = digits.as_bytes();
    let mut zeros = spec.precision.unwrap_or(1).saturating_sub(body.len());
    if conversion == b'o' && spec.alternate && zeros == 0 && body.first() != Some(&b'0') {
        zeros = 1;
    }
    let radix: &[u8] = match conversion {
        b'p' => b"0x",
        b'x' if spec.alternate && magnitude != 0 => b"0x",
        b'X' if spec.alternate && magnitude != 0 => b"0X",
        _ => b"",
    };
    let sign = match conversion {
        b'd' | b'i' => sign(spec, negative),
        _ => b"",
    };
    let fill = spec
        .width
        .saturating_sub((sign.len() + radix.len() + body.len()).saturating_add(zeros));
    let zero_fill = spec.zero && spec.precision.is_none() && !spec.left;
    if !spec.left && !zero_fill {
        pad(out, b' ', fill);
    }
    out.extend_from_slice(sign);
    out.extend_from_slice(radix);
    if zero_fill {
        pad(out, b'0', fill);
    }
    pad(out, b'0', zeros);
    out.extend_from_slice(body);
    if spec.left {
        pad(out, b' ', fill);
    }
}

fn exponent_form(text: &str, upper: bool) -> String {
    let (mantissa, exponent) = text.split_once('e').unwrap_or((text, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let e = if upper { 'E' } else { 'e' };
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{mantissa}{e}{sign}{:02}", exponent.unsigned_abs())
}

fn strip_zeros(text: &str) -> String {
    let (number, exponent) = match text.find(['e', 'E']) {
        Some(at) => text.split_at(at),
        None => (text, ""),
    };
    let number = match number.contains('.') {
        true => number.trim_end_matches('0').trim_end_matches('.'),
        false => number,
    };
    format!("{number}{exponent}")
}

fn with_point(text: String) -> String {
    match text.contains('.') {
        true => text,
        false => match text.find(['e', 'E']) {
            Some(at) => format!("{}.{}", &text[..at], &text[at..]),
            None => format!("{text}."),
        },
    }
}

const LONGEST_EXACT_FRACTION: usize = 1100;

pub(crate) trait Number: Copy {
    fn is_nan(self) -> bool;
    fn is_infinite(self) -> bool;
    fn is_negative(self) -> bool;
    fn magnitude(self) -> Self;
    fn fixed(self, precision: usize) -> String;
    fn scientific(self, precision: usize) -> String;
    fn binary(self) -> Binary;
}

impl Number for f64 {
    fn is_nan(self) -> bool {
        f64::is_nan(self)
    }

    fn is_infinite(self) -> bool {
        f64::is_infinite(self)
    }

    fn is_negative(self) -> bool {
        self.is_sign_negative()
    }

    fn magnitude(self) -> Self {
        self.abs()
    }

    fn fixed(self, precision: usize) -> String {
        let kept = precision.min(LONGEST_EXACT_FRACTION);
        let mut text = format!("{self:.kept$}");
        text.extend(repeat_n('0', precision - kept));
        text
    }

    fn scientific(self, precision: usize) -> String {
        let kept = precision.min(LONGEST_EXACT_FRACTION);
        let mut text = format!("{self:.kept$e}");
        let exponent = text.split_off(text.find('e').unwrap_or(text.len()));
        text.extend(repeat_n('0', precision - kept));
        text + &exponent
    }

    fn binary(self) -> Binary {
        let bits = self.to_bits();
        let raw_exponent = ((bits >> FRACTION_BITS) & 0x7ff) as i32;
        let fraction = bits & ((1 << FRACTION_BITS) - 1);
        let shift = fraction.leading_zeros() - (63 - FRACTION_BITS);
        let (exponent, fraction) = match (raw_exponent, fraction) {
            (0, 0) => (0, 0),
            (0, _) => (
                1 - EXPONENT_BIAS - shift as i32,
                (fraction << shift) & ((1 << FRACTION_BITS) - 1),
            ),
            _ => (raw_exponent - EXPONENT_BIAS, fraction),
        };
        Binary {
            exponent,
            fraction: u128::from(fraction),
            digits: FRACTION_DIGITS,
            is_zero: self == 0.0,
        }
    }
}

impl Number for Long {
    fn is_nan(self) -> bool {
        Long::is_nan(self)
    }

    fn is_infinite(self) -> bool {
        Long::is_infinite(self)
    }

    fn is_negative(self) -> bool {
        Long::is_negative(self)
    }

    fn magnitude(self) -> Self {
        self.abs()
    }

    fn fixed(self, precision: usize) -> String {
        text::fixed(self, precision)
    }

    fn scientific(self, precision: usize) -> String {
        text::scientific(self, precision)
    }

    fn binary(self) -> Binary {
        text::binary(self)
    }
}

fn float_text(value: impl Number, conversion: u8, precision: usize, alternate: bool) -> String {
    let upper = conversion.is_ascii_uppercase();
    let text = match conversion.to_ascii_lowercase() {
        b'f' => value.fixed(precision),
        b'e' => exponent_form(&value.scientific(precision), upper),
        _ => {
            let p = precision.max(1);
            let probe = value.scientific(p - 1);
            let x: i64 = probe.split_once('e').and_then(|(_, e)| e.parse().ok()).unwrap_or(0);
            let text = match x >= -4 && x < p as i64 {
                true => value.fixed((p as i64 - 1 - x) as usize),
                false => exponent_form(&probe, upper),
            };
            match alternate {
                true => text,
                false => strip_zeros(&text),
            }
        }
    };
    match alternate {
        true => with_point(text),
        false => text,
    }
}

fn float(out: &mut Vec<u8>, spec: &Spec, value: impl Number, conversion: u8) {
    let upper = conversion.is_ascii_uppercase();
    let prefix = sign(spec, value.is_negative() && !value.is_nan());
    if value.is_nan() || value.is_infinite() {
        let word: &[u8] = match (value.is_nan(), upper) {
            (true, false) => b"nan",
            (true, true) => b"NAN",
            (false, false) => b"inf",
            (false, true) => b"INF",
        };
        return emit(out, spec, prefix, word, false);
    }
    if matches!(conversion, b'a' | b'A') {
        let (radix, body) = hexadecimal(value.binary(), spec.precision, spec.alternate, upper);
        let mut full = Vec::from(prefix);
        full.extend_from_slice(radix);
        return emit(out, spec, &full, &body, spec.zero && !spec.left);
    }
    let text = float_text(
        value.magnitude(),
        conversion,
        spec.precision.unwrap_or(6),
        spec.alternate,
    );
    emit(out, spec, prefix, text.as_bytes(), spec.zero);
}

pub(crate) fn float_alone(value: impl Number, conversion: u8, precision: Option<usize>) -> Vec<u8> {
    let mut out = Vec::new();
    let spec = Spec {
        precision,
        ..Spec::default()
    };
    float(&mut out, &spec, value, conversion);
    out
}

#[cfg(target_arch = "x86_64")]
unsafe fn long_double(args: &mut VaList) -> Long {
    #[repr(C)]
    struct Arguments {
        register_offsets: [c_uint; 2],
        overflow: *const u8,
        registers: *const u8,
    }
    const _: () = assert!(size_of::<Arguments>() == size_of::<VaList>());
    unsafe {
        let args = &mut *(&raw mut *args).cast::<Arguments>();
        let at = args
            .overflow
            .add(args.overflow.align_offset(align_of::<Long>()))
            .cast::<Long>();
        args.overflow = at.add(1).cast();
        at.read()
    }
}

#[cfg(not(target_arch = "x86_64"))]
unsafe fn long_double(args: &mut VaList) -> Long {
    Long(unsafe { args.next_arg::<f128>() })
}

const FRACTION_BITS: u32 = 52;
const FRACTION_DIGITS: usize = 13;
const EXPONENT_BIAS: i32 = 1023;

fn hexadecimal(value: Binary, precision: Option<usize>, alternate: bool, upper: bool) -> (&'static [u8], Vec<u8>) {
    let Binary {
        mut exponent,
        mut fraction,
        digits: whole,
        is_zero,
    } = value;
    let mut lead = u8::from(!is_zero);
    let kept = precision.unwrap_or(whole).min(whole);
    if kept < whole {
        let drop = 4 * (whole - kept) as u32;
        let half = 1u128 << (drop - 1);
        let rest = fraction & ((1 << drop) - 1);
        fraction >>= drop;
        let odd = (fraction & 1) == 1 || (kept == 0 && lead == 1);
        if rest > half || (rest == half && odd) {
            fraction += 1;
            if fraction >> (4 * kept) != 0 {
                fraction = 0;
                lead += 1;
            }
        }
        if lead == 2 {
            lead = 1;
            exponent += 1;
        }
    }
    let table: &[u8; 16] = if upper {
        b"0123456789ABCDEF"
    } else {
        b"0123456789abcdef"
    };
    let mut body = Vec::from([table[lead as usize]]);
    let mut digits: Vec<u8> = (0..kept)
        .map(|i| table[((fraction >> (4 * (kept - 1 - i))) & 0xf) as usize])
        .collect();
    match precision {
        None => {
            while digits.last() == Some(&b'0') {
                digits.pop();
            }
        }
        Some(p) => digits.extend(repeat_n(b'0', p.saturating_sub(kept))),
    }
    if !digits.is_empty() || alternate {
        body.push(b'.');
    }
    body.extend_from_slice(&digits);
    body.push(if upper { b'P' } else { b'p' });
    body.push(if exponent < 0 { b'-' } else { b'+' });
    body.extend_from_slice(exponent.unsigned_abs().to_string().as_bytes());
    let radix: &[u8] = if upper { b"0X" } else { b"0x" };
    (radix, body)
}

unsafe fn signed(args: &mut VaList, length: Length) -> i64 {
    unsafe {
        match length {
            Length::Char => i64::from(args.next_arg::<c_int>() as i8),
            Length::Short => i64::from(args.next_arg::<c_int>() as i16),
            Length::Int => i64::from(args.next_arg::<c_int>()),
            Length::Long => args.next_arg::<c_long>(),
            Length::LongLong | Length::Max | Length::LongDouble => args.next_arg::<i64>(),
            Length::Size | Length::Diff => args.next_arg::<isize>() as i64,
        }
    }
}

unsafe fn unsigned(args: &mut VaList, length: Length) -> u64 {
    unsafe {
        match length {
            Length::Char => u64::from(args.next_arg::<c_uint>() as u8),
            Length::Short => u64::from(args.next_arg::<c_uint>() as u16),
            Length::Int => u64::from(args.next_arg::<c_uint>()),
            Length::Long => args.next_arg::<core::ffi::c_ulong>(),
            Length::LongLong | Length::Max | Length::LongDouble => args.next_arg::<u64>(),
            Length::Size | Length::Diff => args.next_arg::<usize>() as u64,
        }
    }
}

fn length(p: &mut Parser) -> Length {
    match p.peek() {
        Some(b'h') => {
            p.at += 1;
            match p.peek() {
                Some(b'h') => {
                    p.at += 1;
                    Length::Char
                }
                _ => Length::Short,
            }
        }
        Some(b'l') => {
            p.at += 1;
            match p.peek() {
                Some(b'l') => {
                    p.at += 1;
                    Length::LongLong
                }
                _ => Length::Long,
            }
        }
        Some(b'z') => {
            p.at += 1;
            Length::Size
        }
        Some(b'j') => {
            p.at += 1;
            Length::Max
        }
        Some(b't') => {
            p.at += 1;
            Length::Diff
        }
        Some(b'L') => {
            p.at += 1;
            Length::LongDouble
        }
        _ => Length::Int,
    }
}

unsafe fn spec(p: &mut Parser, args: &mut VaList) -> Spec {
    let mut s = Spec::default();
    while let Some(flag) = p.peek() {
        match flag {
            b'-' => s.left = true,
            b'+' => s.plus = true,
            b' ' => s.space = true,
            b'#' => s.alternate = true,
            b'0' => s.zero = true,
            _ => break,
        }
        p.at += 1;
    }
    if p.peek() == Some(b'*') {
        p.at += 1;
        let w = unsafe { args.next_arg::<c_int>() };
        s.left |= w < 0;
        s.width = w.unsigned_abs() as usize;
    } else {
        s.width = p.number();
    }
    if p.peek() == Some(b'.') {
        p.at += 1;
        if p.peek() == Some(b'*') {
            p.at += 1;
            let prec = unsafe { args.next_arg::<c_int>() };
            s.precision = usize::try_from(prec).ok();
        } else {
            s.precision = Some(p.number());
        }
    }
    s
}

fn characters(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| b & 0xc0 != 0x80).count()
}

fn emit_text(out: &mut Vec<u8>, spec: &Spec, text: &[u8]) {
    let continuations = match spec.counts_characters {
        true => text.len() - characters(text),
        false => 0,
    };
    let spec = Spec {
        width: spec.width.saturating_add(continuations),
        ..*spec
    };
    emit(out, &spec, b"", text, false);
}

unsafe fn first_characters<'a>(text: *const c_char, limit: usize) -> &'a [u8] {
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes();
    let end = bytes
        .iter()
        .enumerate()
        .filter(|&(_, &b)| b & 0xc0 != 0x80)
        .nth(limit)
        .map_or(bytes.len(), |(at, _)| at);
    &bytes[..end]
}

unsafe fn string(out: &mut Vec<u8>, spec: &Spec, text: *const c_char) {
    let bytes: &[u8] = match text.is_null() {
        true => b"(null)",
        false => match spec.precision {
            Some(limit) if spec.counts_characters => unsafe { first_characters(text, limit) },
            Some(limit) => {
                let n = unsafe { crate::string::strnlen(text, limit) };
                unsafe { core::slice::from_raw_parts(text.cast::<u8>(), n) }
            }
            None => unsafe { CStr::from_ptr(text) }.to_bytes(),
        },
    };
    emit_text(out, spec, bytes);
}

fn encoded(c: WChar) -> Result<([u8; 4], usize), Errno> {
    let ch = char::from_u32(c).ok_or(Errno(EILSEQ))?;
    let mut buf = [0u8; 4];
    let len = ch.encode_utf8(&mut buf).len();
    Ok((buf, len))
}

unsafe fn wide_string(out: &mut Vec<u8>, spec: &Spec, text: *const WChar) -> Result<(), Errno> {
    if text.is_null() {
        emit(out, spec, b"", b"(null)", false);
        return Ok(());
    }
    let limit = spec.precision.unwrap_or(usize::MAX);
    let mut bytes = Vec::new();
    let mut at = text;
    loop {
        let c = unsafe { at.read() };
        if c == 0 {
            break;
        }
        let (buf, len) = encoded(c)?;
        let used = match spec.counts_characters {
            true => characters(&bytes) + 1,
            false => bytes.len() + len,
        };
        if used > limit {
            break;
        }
        bytes.extend_from_slice(&buf[..len]);
        at = unsafe { at.add(1) };
    }
    emit_text(out, spec, &bytes);
    Ok(())
}

const LONGEST_OUTPUT: usize = c_int::MAX as usize;

fn reserve(out: &mut Vec<u8>, spec: &Spec, conversion: u8) -> Result<(), Errno> {
    let precision = match conversion {
        b's' | b'c' | b'p' | b'%' => 0,
        _ => spec.precision.unwrap_or(0),
    };
    let field = spec.width.max(precision);
    if field > LONGEST_OUTPUT.saturating_sub(out.len()) {
        return Err(Errno(EOVERFLOW));
    }
    out.try_reserve(field).map_err(|_| Errno(ENOMEM))
}

pub unsafe fn format(out: &mut Vec<u8>, fmt: *const c_char, args: &mut VaList) -> Result<(), Errno> {
    unsafe { format_counting(out, fmt, args, false) }
}

pub unsafe fn format_counting(
    out: &mut Vec<u8>,
    fmt: *const c_char,
    args: &mut VaList,
    counts_characters: bool,
) -> Result<(), Errno> {
    if fmt.is_null() {
        return Err(Errno(EINVAL));
    }
    let mut p = Parser {
        fmt: unsafe { CStr::from_ptr(fmt) }.to_bytes(),
        at: 0,
    };
    while let Some(b) = p.bump() {
        if b != b'%' {
            let rest = &p.fmt[p.at..];
            let plain = rest.iter().position(|&next| next == b'%').unwrap_or(rest.len());
            out.extend_from_slice(&p.fmt[p.at - 1..p.at + plain]);
            p.at += plain;
            continue;
        }
        let s = Spec {
            counts_characters,
            ..unsafe { spec(&mut p, args) }
        };
        let len = length(&mut p);
        let conversion = p.bump().ok_or(Errno(EINVAL))?;
        reserve(out, &s, conversion)?;
        match conversion {
            b'%' => out.push(b'%'),
            b'd' | b'i' => {
                let v = unsafe { signed(args, len) };
                integer(out, &s, v < 0, v.unsigned_abs(), conversion);
            }
            b'u' | b'o' | b'x' | b'X' => {
                let v = unsafe { unsigned(args, len) };
                integer(out, &s, false, v, conversion);
            }
            b'c' if len == Length::Long => {
                let (buf, n) = encoded(unsafe { args.next_arg::<c_uint>() })?;
                emit_text(out, &s, &buf[..n]);
            }
            b'c' => {
                let c = unsafe { args.next_arg::<c_int>() } as u8;
                emit(out, &s, b"", &[c], false);
            }
            b's' if len == Length::Long => unsafe { wide_string(out, &s, args.next_arg::<*const WChar>())? },
            b's' => unsafe { string(out, &s, args.next_arg::<*const c_char>()) },
            b'p' => {
                let v = unsafe { args.next_arg::<*const c_void>() } as usize as u64;
                integer(out, &Spec { precision: None, ..s }, false, v, b'p');
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' if len == Length::LongDouble => {
                float(out, &s, unsafe { long_double(args) }, conversion);
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => {
                let v = unsafe { args.next_arg::<f64>() };
                float(out, &s, v, conversion);
            }
            b'n' => crate::stdlib::abort(),
            _ => return Err(Errno(EINVAL)),
        }
    }
    Ok(())
}
