use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::ffi::{CStr, VaList, c_char, c_int, c_uint};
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

fn signed(raw: u64, length: Length) -> i64 {
    match length {
        Length::Char => i64::from(raw as i8),
        Length::Short => i64::from(raw as i16),
        Length::Int => i64::from(raw as i32),
        _ => raw as i64,
    }
}

fn unsigned(raw: u64, length: Length) -> u64 {
    match length {
        Length::Char => u64::from(raw as u8),
        Length::Short => u64::from(raw as u16),
        Length::Int => u64::from(raw as u32),
        _ => raw,
    }
}

const MOST_INDEXED: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Word,
    Wide,
    Double,
    Extended,
}

#[derive(Clone, Copy)]
enum Value {
    Word(u64),
    Double(f64),
    Extended(Long),
}

unsafe fn next_value(args: &mut VaList, class: Class) -> Value {
    unsafe {
        match class {
            Class::Word => Value::Word(u64::from(args.next_arg::<c_uint>())),
            Class::Wide => Value::Word(args.next_arg::<u64>()),
            Class::Double => Value::Double(args.next_arg::<f64>()),
            Class::Extended => Value::Extended(long_double(args)),
        }
    }
}

enum Source<'a, 'list> {
    InOrder(&'a mut VaList<'list>),
    Indexed(Vec<Value>),
}

impl Source<'_, '_> {
    unsafe fn take(&mut self, index: Option<usize>, class: Class) -> Result<Value, Errno> {
        match (self, index) {
            (Self::InOrder(args), None) => Ok(unsafe { next_value(args, class) }),
            (Self::Indexed(values), Some(index)) => values.get(index - 1).copied().ok_or(Errno(EINVAL)),
            _ => Err(Errno(EINVAL)),
        }
    }

    unsafe fn integer(&mut self, index: Option<usize>, class: Class) -> Result<u64, Errno> {
        match unsafe { self.take(index, class) }? {
            Value::Word(raw) => Ok(raw),
            _ => Err(Errno(EINVAL)),
        }
    }

    unsafe fn double(&mut self, index: Option<usize>) -> Result<f64, Errno> {
        match unsafe { self.take(index, Class::Double) }? {
            Value::Double(value) => Ok(value),
            _ => Err(Errno(EINVAL)),
        }
    }

    unsafe fn extended(&mut self, index: Option<usize>) -> Result<Long, Errno> {
        match unsafe { self.take(index, Class::Extended) }? {
            Value::Extended(value) => Ok(value),
            _ => Err(Errno(EINVAL)),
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

#[derive(Clone, Copy)]
enum Amount {
    Given(usize),
    Argument(Option<usize>),
}

type Wanted = (Option<usize>, Class);

struct Directive {
    index: Option<usize>,
    flags: Spec,
    width: Amount,
    precision: Option<Amount>,
    length: Length,
    conversion: u8,
}

impl Parser<'_> {
    fn index(&mut self) -> Option<usize> {
        let before = self.at;
        let number = self.number();
        if number > 0 && self.peek() == Some(b'$') {
            self.at += 1;
            return Some(number);
        }
        self.at = before;
        None
    }

    fn amount(&mut self) -> Amount {
        if self.peek() == Some(b'*') {
            self.at += 1;
            return Amount::Argument(self.index());
        }
        Amount::Given(self.number())
    }

    fn directive(&mut self) -> Result<Directive, Errno> {
        let index = self.index();
        let mut flags = Spec::default();
        while let Some(flag) = self.peek() {
            match flag {
                b'-' => flags.left = true,
                b'+' => flags.plus = true,
                b' ' => flags.space = true,
                b'#' => flags.alternate = true,
                b'0' => flags.zero = true,
                _ => break,
            }
            self.at += 1;
        }
        let width = self.amount();
        let precision = (self.peek() == Some(b'.')).then(|| {
            self.at += 1;
            self.amount()
        });
        let length = length(self);
        let (length, conversion) = match self.bump().ok_or(Errno(EINVAL))? {
            b'C' => (Length::Long, b'c'),
            b'S' => (Length::Long, b's'),
            plain => (length, plain),
        };
        Ok(Directive {
            index,
            flags,
            width,
            precision,
            length,
            conversion,
        })
    }

    fn next_directive(&mut self) -> Option<Result<Directive, Errno>> {
        let rest = &self.fmt[self.at..];
        self.at += rest.iter().position(|&b| b == b'%')? + 1;
        Some(self.directive())
    }
}

fn class_of(conversion: u8, length: Length) -> Result<Option<Class>, Errno> {
    Ok(Some(match conversion {
        b'%' | b'm' => return Ok(None),
        b'd' | b'i' | b'u' | b'o' | b'x' | b'X' => match length {
            Length::Char | Length::Short | Length::Int => Class::Word,
            _ => Class::Wide,
        },
        b'c' => Class::Word,
        b's' | b'p' | b'n' => Class::Wide,
        b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => match length {
            Length::LongDouble => Class::Extended,
            _ => Class::Double,
        },
        _ => return Err(Errno(EINVAL)),
    }))
}

impl Directive {
    fn arguments(&self) -> Result<[Option<Wanted>; 3], Errno> {
        let star = |amount| match amount {
            Some(Amount::Argument(index)) => Some((index, Class::Word)),
            _ => None,
        };
        let value = class_of(self.conversion, self.length)?.map(|class| (self.index, class));
        Ok([star(Some(self.width)), star(self.precision), value])
    }
}

fn is_indexed(fmt: &[u8]) -> bool {
    let mut p = Parser { fmt, at: 0 };
    while let Some(Ok(directive)) = p.next_directive() {
        let Ok(arguments) = directive.arguments() else {
            return false;
        };
        if let Some((index, _)) = arguments.into_iter().flatten().next() {
            return index.is_some();
        }
    }
    false
}

unsafe fn indexed_values(fmt: &[u8], args: &mut VaList) -> Result<Vec<Value>, Errno> {
    let mut classes = [None; MOST_INDEXED];
    let mut count = 0;
    let mut p = Parser { fmt, at: 0 };
    while let Some(directive) = p.next_directive() {
        for (index, class) in directive?.arguments()?.into_iter().flatten() {
            let index = index.ok_or(Errno(EINVAL))?;
            let slot = classes.get_mut(index - 1).ok_or(Errno(EINVAL))?;
            if slot.replace(class).is_some_and(|before| before != class) {
                return Err(Errno(EINVAL));
            }
            count = count.max(index);
        }
    }
    let mut values = Vec::new();
    values.try_reserve(count).map_err(|_| Errno(ENOMEM))?;
    for class in &classes[..count] {
        let class = class.ok_or(Errno(EINVAL))?;
        values.push(unsafe { next_value(args, class) });
    }
    Ok(values)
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
    let fmt = unsafe { CStr::from_ptr(fmt) }.to_bytes();
    let mut source = match fmt.contains(&b'$') && is_indexed(fmt) {
        true => Source::Indexed(unsafe { indexed_values(fmt, args) }?),
        false => Source::InOrder(args),
    };
    let failure = crate::errno::get();
    let mut p = Parser { fmt, at: 0 };
    while let Some(b) = p.bump() {
        if b != b'%' {
            let rest = &p.fmt[p.at..];
            let plain = rest.iter().position(|&next| next == b'%').unwrap_or(rest.len());
            out.extend_from_slice(&p.fmt[p.at - 1..p.at + plain]);
            p.at += plain;
            continue;
        }
        let Directive {
            index,
            flags,
            width,
            precision,
            length: len,
            conversion,
        } = p.directive()?;
        let mut s = Spec {
            counts_characters,
            ..flags
        };
        s.width = match width {
            Amount::Given(width) => width,
            Amount::Argument(from) => {
                let width = unsafe { source.integer(from, Class::Word) }? as i32;
                s.left |= width < 0;
                width.unsigned_abs() as usize
            }
        };
        s.precision = match precision {
            None => None,
            Some(Amount::Given(precision)) => Some(precision),
            Some(Amount::Argument(from)) => usize::try_from(unsafe { source.integer(from, Class::Word) }? as i32).ok(),
        };
        reserve(out, &s, conversion)?;
        let class = class_of(conversion, len)?.unwrap_or(Class::Word);
        match conversion {
            b'%' => out.push(b'%'),
            b'm' => unsafe { string(out, &s, crate::string::strerror(failure)) },
            b'd' | b'i' => {
                let v = signed(unsafe { source.integer(index, class) }?, len);
                integer(out, &s, v < 0, v.unsigned_abs(), conversion);
            }
            b'u' | b'o' | b'x' | b'X' => {
                let v = unsigned(unsafe { source.integer(index, class) }?, len);
                integer(out, &s, false, v, conversion);
            }
            b'c' if len == Length::Long => {
                let (buf, n) = encoded(unsafe { source.integer(index, class) }? as c_uint)?;
                emit_text(out, &s, &buf[..n]);
            }
            b'c' => {
                let c = unsafe { source.integer(index, class) }? as u8;
                emit(out, &s, b"", &[c], false);
            }
            b's' => {
                let text = unsafe { source.integer(index, class) }? as usize;
                match len {
                    Length::Long => unsafe { wide_string(out, &s, text as *const WChar) }?,
                    _ => unsafe { string(out, &s, text as *const c_char) },
                }
            }
            b'p' => {
                let v = unsafe { source.integer(index, class) }?;
                integer(out, &Spec { precision: None, ..s }, false, v, b'p');
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' if len == Length::LongDouble => {
                float(out, &s, unsafe { source.extended(index) }?, conversion);
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A' => {
                let v = unsafe { source.double(index) }?;
                float(out, &s, v, conversion);
            }
            b'n' => crate::stdlib::abort(),
            _ => return Err(Errno(EINVAL)),
        }
    }
    Ok(())
}
