use alloc::vec::Vec;
use core::ffi::{VaList, c_char, c_int, c_void};

use hxmath::Float;

use crate::long::Long;
use crate::stdlib::{strtoll, strtoull};
use crate::wide::{MbState, WChar};

pub trait Input {
    fn peek(&mut self) -> Option<u8>;
    fn bump(&mut self);
}

pub struct Text {
    at: *const u8,
}

impl Text {
    pub fn new(text: *const c_char) -> Self {
        Self { at: text.cast() }
    }
}

impl Input for Text {
    fn peek(&mut self) -> Option<u8> {
        match unsafe { self.at.read() } {
            0 => None,
            b => Some(b),
        }
    }

    fn bump(&mut self) {
        self.at = unsafe { self.at.add(1) };
    }
}

const NUMBER_BYTES: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Size {
    Char,
    Short,
    Int,
    Long,
    LongDouble,
}

struct Reader<'a, I: Input> {
    input: &'a mut I,
    consumed: usize,
    characters: bool,
}

fn continues_character(b: u8) -> bool {
    b & 0xc0 == 0x80
}

impl<I: Input> Reader<'_, I> {
    fn peek(&mut self) -> Option<u8> {
        self.input.peek()
    }

    fn take(&mut self) -> Option<u8> {
        let b = self.input.peek()?;
        self.input.bump();
        if !(self.characters && continues_character(b)) {
            self.consumed += 1;
        }
        Some(b)
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(|b| b.is_ascii_whitespace()) {
            self.take();
        }
    }

    fn take_if(&mut self, buf: &mut Vec<u8>, limit: usize, accept: impl Fn(u8) -> bool) -> bool {
        match self.peek() {
            Some(b) if buf.len() < limit && accept(b) => {
                buf.push(b);
                self.take();
                true
            }
            _ => false,
        }
    }

    fn take_word(&mut self, buf: &mut Vec<u8>, limit: usize, word: &[u8]) -> usize {
        let mut matched = 0;
        for &w in word {
            if !self.take_if(buf, limit, |b| b.eq_ignore_ascii_case(&w)) {
                break;
            }
            matched += 1;
        }
        matched
    }
}

fn integer_text<I: Input>(r: &mut Reader<I>, limit: usize, base: u32) -> Option<(Vec<u8>, u32)> {
    let mut buf = Vec::new();
    buf.try_reserve(limit.min(NUMBER_BYTES) + 1).ok()?;
    let limit = limit.min(NUMBER_BYTES);
    r.take_if(&mut buf, limit, |b| b == b'+' || b == b'-');
    let mut base = base;
    let mut digits = 0;
    if matches!(base, 0 | 16) && r.take_if(&mut buf, limit, |b| b == b'0') {
        digits += 1;
        match r.take_if(&mut buf, limit, |b| b == b'x' || b == b'X') {
            true => {
                base = 16;
                digits = 0;
            }
            false if base == 0 => base = 8,
            false => {}
        }
    }
    let base = if base == 0 { 10 } else { base };
    while r.take_if(&mut buf, limit, |b| char::from(b).is_digit(base)) {
        digits += 1;
    }
    (digits > 0).then(|| {
        buf.push(0);
        (buf, base)
    })
}

fn float_text<I: Input>(r: &mut Reader<I>, limit: usize) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let limit = limit.min(NUMBER_BYTES);
    buf.try_reserve(limit + 1).ok()?;
    r.take_if(&mut buf, limit, |b| b == b'+' || b == b'-');
    match r.peek().map(|b| b.to_ascii_lowercase()) {
        Some(b'i') => {
            if r.take_word(&mut buf, limit, b"inf") == 3 {
                r.take_word(&mut buf, limit, b"inity");
            }
        }
        Some(b'n') => {
            if r.take_word(&mut buf, limit, b"nan") == 3 && r.take_if(&mut buf, limit, |b| b == b'(') {
                while r.take_if(&mut buf, limit, |b| b.is_ascii_alphanumeric() || b == b'_') {}
                r.take_if(&mut buf, limit, |b| b == b')');
            }
        }
        _ => {
            let mut hex = false;
            if r.take_if(&mut buf, limit, |b| b == b'0') {
                hex = r.take_if(&mut buf, limit, |b| b == b'x' || b == b'X');
            }
            let digit = |b: u8| match hex {
                true => b.is_ascii_hexdigit(),
                false => b.is_ascii_digit(),
            };
            while r.take_if(&mut buf, limit, digit) {}
            if r.take_if(&mut buf, limit, |b| b == b'.') {
                while r.take_if(&mut buf, limit, digit) {}
            }
            let marker = |b: u8| match hex {
                true => b == b'p' || b == b'P',
                false => b == b'e' || b == b'E',
            };
            if r.take_if(&mut buf, limit, marker) {
                r.take_if(&mut buf, limit, |b| b == b'+' || b == b'-');
                while r.take_if(&mut buf, limit, |b| b.is_ascii_digit()) {}
            }
        }
    }
    Some(buf)
}

struct Set {
    members: [bool; 256],
}

impl Set {
    fn parse(fmt: &[u8], mut at: usize) -> Option<(Self, usize)> {
        let negate = fmt.get(at) == Some(&b'^');
        if negate {
            at += 1;
        }
        let mut members = [false; 256];
        let mut first = true;
        loop {
            let b = *fmt.get(at)?;
            if b == b']' && !first {
                break;
            }
            first = false;
            match (fmt.get(at + 1), fmt.get(at + 2)) {
                (Some(b'-'), Some(&end)) if end != b']' && end >= b => {
                    (b..=end).for_each(|m| members[usize::from(m)] = true);
                    at += 3;
                }
                _ => {
                    members[usize::from(b)] = true;
                    at += 1;
                }
            }
        }
        if negate {
            members.iter_mut().for_each(|m| *m = !*m);
        }
        Some((Self { members }, at + 1))
    }

    fn contains(&self, b: u8) -> bool {
        self.members[usize::from(b)]
    }
}

const MOST_NUMBERED: usize = 64;

struct Targets<'a, 'list> {
    args: &'a mut VaList<'list>,
    numbered: Vec<*mut c_void>,
    chosen: usize,
}

impl Targets<'_, '_> {
    unsafe fn next<T>(&mut self) -> *mut T {
        match self.numbered.get(self.chosen.wrapping_sub(1)) {
            Some(&target) => target.cast(),
            None => unsafe { self.args.next_arg::<*mut T>() },
        }
    }
}

fn target_number(fmt: &[u8], at: &mut usize) -> Option<usize> {
    let digits = fmt.get(*at..)?.iter().take_while(|b| b.is_ascii_digit()).count();
    if digits == 0 || fmt.get(*at + digits) != Some(&b'$') {
        return None;
    }
    let number = fmt[*at..*at + digits].iter().fold(0usize, |n, &d| {
        n.saturating_mul(10).saturating_add(usize::from(d - b'0'))
    });
    *at += digits + 1;
    Some(number)
}

fn highest_target(fmt: &[u8]) -> usize {
    let (mut at, mut highest) = (0, 0);
    while let Some(&byte) = fmt.get(at) {
        at += 1;
        if byte != b'%' {
            continue;
        }
        if fmt.get(at) == Some(&b'%') {
            at += 1;
            continue;
        }
        highest = highest.max(target_number(fmt, &mut at).unwrap_or(0));
        while fmt.get(at).is_some_and(|b| *b == b'*' || b.is_ascii_digit()) {
            at += 1;
        }
        size_of_modifier(fmt, &mut at);
        if fmt.get(at) == Some(&b'[')
            && let Some((_, next)) = Set::parse(fmt, at + 1)
        {
            at = next;
        }
    }
    highest
}

unsafe fn store_signed(args: &mut Targets, size: Size, value: i64) {
    unsafe {
        match size {
            Size::Char => args.next::<i8>().write(value as i8),
            Size::Short => args.next::<i16>().write(value as i16),
            Size::Int => args.next::<i32>().write(value as i32),
            Size::Long | Size::LongDouble => args.next::<i64>().write(value),
        }
    }
}

fn whole_number<F: Float>(text: &[u8]) -> Option<F> {
    hxmath::parse::<F>(text)
        .filter(|p| p.length == text.len())
        .map(|p| p.value)
}

fn is_number(text: &[u8]) -> bool {
    whole_number::<f64>(text).is_some()
}

unsafe fn store_float(args: &mut Targets, size: Size, text: &[u8]) {
    fn store<F: Float>(at: *mut F, text: &[u8]) {
        if let Some(value) = whole_number(text) {
            unsafe { at.write_unaligned(value) };
        }
    }
    unsafe {
        match size {
            Size::Long => store(args.next::<f64>(), text),
            Size::LongDouble => store(args.next::<Long>(), text),
            _ => store(args.next::<f32>(), text),
        }
    }
}

fn size_of_modifier(fmt: &[u8], at: &mut usize) -> Size {
    let mut next = |b: u8| {
        let hit = fmt.get(*at) == Some(&b);
        if hit {
            *at += 1;
        }
        hit
    };
    match () {
        _ if next(b'h') => match next(b'h') {
            true => Size::Char,
            false => Size::Short,
        },
        _ if next(b'l') => {
            next(b'l');
            Size::Long
        }
        _ if next(b'j') || next(b'z') || next(b't') || next(b'q') => Size::Long,
        _ if next(b'L') => Size::LongDouble,
        _ => Size::Int,
    }
}

enum Step {
    Assigned,
    Skipped,
    Failed,
}

unsafe fn text_field<I: Input>(
    r: &mut Reader<I>,
    args: &mut Targets,
    assign: bool,
    wide: bool,
    width: usize,
    accept: impl Fn(u8) -> bool,
    terminate: bool,
) -> Step {
    let narrow_out = match (assign, wide) {
        (true, false) => unsafe { args.next::<u8>() },
        _ => core::ptr::null_mut(),
    };
    let wide_out = match (assign, wide) {
        (true, true) => unsafe { args.next::<WChar>() },
        _ => core::ptr::null_mut(),
    };
    let mut bytes = 0;
    let mut chars = 0;
    let mut state = MbState::default();
    while let Some(b) = r.peek().filter(|&b| accept(b)) {
        let continues = r.characters && !wide && continues_character(b);
        if chars >= width && !continues {
            break;
        }
        r.take();
        if !narrow_out.is_null() {
            unsafe { *narrow_out.add(bytes) = b };
        }
        bytes += 1;
        if !wide {
            chars += usize::from(!continues);
            continue;
        }
        match crate::wide::decode(|i| (i == 0).then_some(b), &mut state) {
            crate::wide::Decoded::Char(c, _) => {
                if !wide_out.is_null() {
                    unsafe { *wide_out.add(chars) = c };
                }
                chars += 1;
            }
            crate::wide::Decoded::Incomplete => {}
            crate::wide::Decoded::Invalid => return Step::Failed,
        }
    }
    if chars == 0 || (!terminate && chars < width) {
        return Step::Failed;
    }
    if terminate {
        if !narrow_out.is_null() {
            unsafe { *narrow_out.add(bytes) = 0 };
        }
        if !wide_out.is_null() {
            unsafe { *wide_out.add(chars) = 0 };
        }
    }
    match assign {
        true => Step::Assigned,
        false => Step::Skipped,
    }
}

pub unsafe fn scan<I: Input>(input: &mut I, fmt: *const c_char, args: &mut VaList) -> c_int {
    let mut reader = Reader {
        input,
        consumed: 0,
        characters: false,
    };
    unsafe { convert(&mut reader, fmt, args) }
}

pub unsafe fn scan_wide<I: Input>(input: &mut I, fmt: *const c_char, args: &mut VaList) -> c_int {
    let mut reader = Reader {
        input,
        consumed: 0,
        characters: true,
    };
    unsafe { convert(&mut reader, fmt, args) }
}

unsafe fn convert<I: Input>(r: &mut Reader<I>, fmt: *const c_char, args: &mut VaList) -> c_int {
    let fmt = unsafe { core::ffi::CStr::from_ptr(fmt) }.to_bytes();
    let mut assigned: c_int = 0;
    let mut at = 0;
    let highest = if fmt.contains(&b'$') { highest_target(fmt) } else { 0 };
    if highest > MOST_NUMBERED {
        return assigned;
    }
    let numbered = (0..highest)
        .map(|_| unsafe { args.next_arg::<*mut c_void>() })
        .collect();
    let args = &mut Targets {
        args,
        numbered,
        chosen: 0,
    };
    let input_failure = |r: &mut Reader<I>, assigned: c_int| match (r.peek(), assigned) {
        (None, 0) => crate::stdio::EOF,
        _ => assigned,
    };
    while let Some(&f) = fmt.get(at) {
        at += 1;
        if f.is_ascii_whitespace() {
            r.skip_space();
            continue;
        }
        if f != b'%' {
            if r.peek() != Some(f) {
                return input_failure(r, assigned);
            }
            r.take();
            continue;
        }
        let number = target_number(fmt, &mut at);
        let assign = fmt.get(at) != Some(&b'*');
        if !assign {
            at += 1;
        }
        let literal = fmt.get(at) == Some(&b'%');
        if assign && !literal && highest > 0 && number.is_none_or(|n| n == 0) {
            return assigned;
        }
        args.chosen = number.unwrap_or(0);
        let mut width = 0usize;
        while let Some(d) = fmt.get(at).filter(|b| b.is_ascii_digit()) {
            width = width.saturating_mul(10).saturating_add(usize::from(d - b'0'));
            at += 1;
        }
        let size = size_of_modifier(fmt, &mut at);
        let Some(&conversion) = fmt.get(at) else {
            return assigned;
        };
        at += 1;
        let limit = if width == 0 { usize::MAX } else { width };
        let step = match conversion {
            b'%' => {
                r.skip_space();
                if r.peek() != Some(b'%') {
                    return input_failure(r, assigned);
                }
                r.take();
                continue;
            }
            b'n' => {
                if assign {
                    unsafe { store_signed(args, size, r.consumed as i64) };
                }
                continue;
            }
            b'c' | b'C' => {
                let wide = size == Size::Long || conversion == b'C';
                let count = if width == 0 { 1 } else { width };
                unsafe { text_field(r, args, assign, wide, count, |_| true, false) }
            }
            b's' | b'S' => {
                r.skip_space();
                let wide = size == Size::Long || conversion == b'S';
                unsafe { text_field(r, args, assign, wide, limit, |b| !b.is_ascii_whitespace(), true) }
            }
            b'[' => {
                let Some((set, next)) = Set::parse(fmt, at) else {
                    return assigned;
                };
                at = next;
                unsafe { text_field(r, args, assign, size == Size::Long, limit, |b| set.contains(b), true) }
            }
            b'd' | b'i' | b'u' | b'o' | b'x' | b'X' | b'p' => {
                r.skip_space();
                let base = match conversion {
                    b'd' | b'u' => 10,
                    b'i' => 0,
                    b'o' => 8,
                    _ => 16,
                };
                let before = r.consumed;
                let Some((text, base)) = integer_text(r, limit, base) else {
                    return match r.consumed == before {
                        true => input_failure(r, assigned),
                        false => assigned,
                    };
                };
                let base = base as c_int;
                if assign {
                    let p = text.as_ptr().cast();
                    match (conversion, size) {
                        (b'p', _) => unsafe {
                            args.next::<*mut c_void>()
                                .write(strtoull(p, core::ptr::null_mut(), base) as usize as *mut c_void)
                        },
                        (b'd' | b'i', _) => unsafe {
                            store_signed(args, size, strtoll(p, core::ptr::null_mut(), base))
                        },
                        _ => unsafe { store_signed(args, size, strtoull(p, core::ptr::null_mut(), base) as i64) },
                    }
                    Step::Assigned
                } else {
                    Step::Skipped
                }
            }
            b'a' | b'A' | b'e' | b'E' | b'f' | b'F' | b'g' | b'G' => {
                r.skip_space();
                let Some(text) = float_text(r, limit) else {
                    return assigned;
                };
                if !is_number(&text) {
                    return match text.is_empty() {
                        true => input_failure(r, assigned),
                        false => assigned,
                    };
                }
                match assign {
                    true => {
                        unsafe { store_float(args, size, &text) };
                        Step::Assigned
                    }
                    false => Step::Skipped,
                }
            }
            _ => return assigned,
        };
        match step {
            Step::Assigned => assigned += 1,
            Step::Skipped => {}
            Step::Failed => return input_failure(r, assigned),
        }
    }
    assigned
}
