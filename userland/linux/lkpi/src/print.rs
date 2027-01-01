use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{CStr, VaList, c_char, c_int, c_long, c_longlong, c_uint, c_void};

use hxrt::println;

const LEVEL_MARK: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Width {
    Byte,
    Short,
    Plain,
    Long,
}

struct Field {
    is_left: bool,
    is_zeroed: bool,
    is_marked: bool,
    has_plus: bool,
    has_space: bool,
    room: usize,
    most: Option<usize>,
    width: Width,
}

fn number(value: u64, base: u64, is_upper: bool) -> Vec<u8> {
    let digits = if is_upper {
        b"0123456789ABCDEF"
    } else {
        b"0123456789abcdef"
    };
    let mut text = Vec::new();
    let mut left = value;
    loop {
        text.push(digits[(left % base) as usize]);
        left /= base;
        if left == 0 {
            break;
        }
    }
    text.reverse();
    text
}

impl Field {
    fn put(&self, out: &mut Vec<u8>, sign: &[u8], text: &[u8], is_number: bool) {
        let zeros = self
            .most
            .filter(|_| is_number)
            .map_or(0, |most| most.saturating_sub(text.len()));
        let taken = sign.len() + zeros + text.len();
        let blank = self.room.saturating_sub(taken);
        let fills_zeros = self.is_zeroed && is_number && !self.is_left && self.most.is_none();
        let (before, inside, after) = match (self.is_left, fills_zeros) {
            (true, _) => (0, 0, blank),
            (false, true) => (0, blank, 0),
            (false, false) => (blank, 0, 0),
        };
        out.extend(core::iter::repeat_n(b' ', before));
        out.extend_from_slice(sign);
        out.extend(core::iter::repeat_n(b'0', inside + zeros));
        out.extend_from_slice(text);
        out.extend(core::iter::repeat_n(b' ', after));
    }

    unsafe fn signed(&self, args: &mut VaList) -> i64 {
        unsafe {
            match self.width {
                Width::Byte => i64::from(args.next_arg::<c_int>() as i8),
                Width::Short => i64::from(args.next_arg::<c_int>() as i16),
                Width::Plain => i64::from(args.next_arg::<c_int>()),
                Width::Long => args.next_arg::<c_long>(),
            }
        }
    }

    unsafe fn unsigned(&self, args: &mut VaList) -> u64 {
        unsafe {
            match self.width {
                Width::Byte => u64::from(args.next_arg::<c_uint>() as u8),
                Width::Short => u64::from(args.next_arg::<c_uint>() as u16),
                Width::Plain => u64::from(args.next_arg::<c_uint>()),
                Width::Long => args.next_arg::<c_longlong>().cast_unsigned(),
            }
        }
    }
}

fn digits(format: &mut &[u8]) -> Option<usize> {
    let count = format.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let (text, rest) = format.split_at(count);
    *format = rest;
    let value = text.iter().fold(0usize, |value, digit| {
        value.saturating_mul(10).saturating_add(usize::from(digit - b'0'))
    });
    (count > 0).then_some(value)
}

fn taken(format: &mut &[u8], byte: u8) -> bool {
    let is_there = format.first() == Some(&byte);
    if is_there {
        *format = &format[1..];
    }
    is_there
}

unsafe fn field(format: &mut &[u8], args: &mut VaList) -> Field {
    let mut field = Field {
        is_left: false,
        is_zeroed: false,
        is_marked: false,
        has_plus: false,
        has_space: false,
        room: 0,
        most: None,
        width: Width::Plain,
    };
    while let Some(&flag) = format.first() {
        match flag {
            b'-' => field.is_left = true,
            b'0' => field.is_zeroed = true,
            b'#' => field.is_marked = true,
            b'+' => field.has_plus = true,
            b' ' => field.has_space = true,
            _ => break,
        }
        *format = &format[1..];
    }
    if taken(format, b'*') {
        let room = unsafe { args.next_arg::<c_int>() };
        field.is_left |= room < 0;
        field.room = room.unsigned_abs() as usize;
    } else {
        field.room = digits(format).unwrap_or(0);
    }
    if taken(format, b'.') {
        field.most = match taken(format, b'*') {
            true => usize::try_from(unsafe { args.next_arg::<c_int>() }).ok(),
            false => Some(digits(format).unwrap_or(0)),
        };
    }
    while let Some(&length) = format.first() {
        field.width = match (length, field.width) {
            (b'h', Width::Short) => Width::Byte,
            (b'h', _) => Width::Short,
            (b'l' | b'z' | b't' | b'j' | b'L', _) => Width::Long,
            _ => break,
        };
        *format = &format[1..];
    }
    field
}

unsafe fn text<'a>(pointer: *const c_char, most: Option<usize>) -> &'a [u8] {
    if pointer.is_null() {
        return b"(null)";
    }
    let bytes = pointer.cast::<u8>();
    let length = match most {
        Some(most) => (0..most).position(|at| unsafe { *bytes.add(at) } == 0).unwrap_or(most),
        None => unsafe { CStr::from_ptr(pointer) }.count_bytes(),
    };
    unsafe { core::slice::from_raw_parts(bytes, length) }
}

unsafe fn convert(kind: u8, field: &Field, args: &mut VaList, out: &mut Vec<u8>) {
    match kind {
        b'd' | b'i' => {
            let value = unsafe { field.signed(args) };
            let sign: &[u8] = match value {
                ..0 => b"-",
                _ if field.has_plus => b"+",
                _ if field.has_space => b" ",
                _ => b"",
            };
            field.put(out, sign, &number(value.unsigned_abs(), 10, false), true);
        }
        b'u' => field.put(out, b"", &number(unsafe { field.unsigned(args) }, 10, false), true),
        b'o' => field.put(out, b"", &number(unsafe { field.unsigned(args) }, 8, false), true),
        b'x' | b'X' => {
            let value = unsafe { field.unsigned(args) };
            let mark: &[u8] = match (field.is_marked && value != 0, kind) {
                (true, b'x') => b"0x",
                (true, _) => b"0X",
                (false, _) => b"",
            };
            field.put(out, mark, &number(value, 16, kind == b'X'), true);
        }
        b'c' => field.put(out, b"", &[unsafe { args.next_arg::<c_int>() } as u8], false),
        b's' => {
            let pointer = unsafe { args.next_arg::<*const c_char>() };
            field.put(out, b"", unsafe { text(pointer, field.most) }, false);
        }
        b'p' => {
            let address = unsafe { args.next_arg::<*const c_void>() } as u64;
            field.put(out, b"0x", &number(address, 16, false), true);
        }
        b'%' => out.push(b'%'),
        other => out.extend([b'%', other]),
    }
}

pub unsafe fn formatted(format: *const c_char, args: &mut VaList) -> Vec<u8> {
    let mut out = Vec::new();
    let mut format = unsafe { text(format, None) };
    while let Some((&byte, rest)) = format.split_first() {
        format = rest;
        if byte != b'%' {
            out.push(byte);
            continue;
        }
        let field = unsafe { field(&mut format, args) };
        let Some((&kind, rest)) = format.split_first() else {
            break;
        };
        format = rest;
        unsafe { convert(kind, &field, args, &mut out) };
    }
    out
}

fn without_level(line: &[u8]) -> &[u8] {
    match line {
        [LEVEL_MARK, _, rest @ ..] => rest,
        line => line,
    }
}

fn say(prefix: &str, line: &[u8]) {
    let line = String::from_utf8_lossy(without_level(line));
    println!("{prefix}{}", line.trim_end_matches('\n'));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn _printk(format: *const c_char, mut args: ...) -> c_int {
    let line = unsafe { formatted(format, &mut args) };
    say("", &line);
    line.len() as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lkpi_device_print(name: *const c_char, format: *const c_char, mut args: ...) {
    let line = unsafe { formatted(format, &mut args) };
    let name = String::from_utf8_lossy(unsafe { text(name, None) });
    say(&alloc::format!("{name}: "), &line);
}

unsafe fn store(out: *mut c_char, room: usize, text: &[u8]) -> usize {
    let Some(most) = room.checked_sub(1) else {
        return 0;
    };
    let kept = text.len().min(most);
    unsafe {
        core::ptr::copy_nonoverlapping(text.as_ptr(), out.cast(), kept);
        out.add(kept).write(0);
    }
    kept
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vsnprintf(out: *mut c_char, room: usize, format: *const c_char, mut args: VaList) -> c_int {
    let text = unsafe { formatted(format, &mut args) };
    unsafe { store(out, room, &text) };
    text.len() as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn snprintf(out: *mut c_char, room: usize, format: *const c_char, mut args: ...) -> c_int {
    let text = unsafe { formatted(format, &mut args) };
    unsafe { store(out, room, &text) };
    text.len() as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn scnprintf(out: *mut c_char, room: usize, format: *const c_char, mut args: ...) -> c_int {
    let text = unsafe { formatted(format, &mut args) };
    unsafe { store(out, room, &text) as c_int }
}
