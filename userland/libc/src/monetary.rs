use alloc::vec::Vec;
use core::ffi::{VaList, c_char, c_int};

use crate::errno::{self, E2BIG, EINVAL, Errno};
use crate::locale::LocaleT;
use crate::stdio::snprintf;

const NUMBER_BYTES: usize = 400;
const MOST_DIGITS: usize = 64;
const DEFAULT_FRACTION: usize = 2;

struct Field {
    fill: u8,
    left: bool,
    parenthesized: bool,
    width: usize,
    whole: Option<usize>,
    fraction: usize,
}

struct Reader<'a> {
    format: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn next(&mut self) -> Option<u8> {
        let b = self.format.get(self.at).copied()?;
        self.at += 1;
        Some(b)
    }

    fn peek(&self) -> Option<u8> {
        self.format.get(self.at).copied()
    }

    fn number(&mut self) -> Result<usize, Errno> {
        let mut value = 0usize;
        while let Some(b) = self.peek().filter(u8::is_ascii_digit) {
            self.at += 1;
            value = value
                .checked_mul(10)
                .and_then(|v| v.checked_add(usize::from(b - b'0')))
                .ok_or(Errno(E2BIG))?;
        }
        Ok(value)
    }

    fn field(&mut self) -> Result<Field, Errno> {
        let mut field = Field {
            fill: b' ',
            left: false,
            parenthesized: false,
            width: 0,
            whole: None,
            fraction: DEFAULT_FRACTION,
        };
        loop {
            match self.peek() {
                Some(b'=') => {
                    self.at += 1;
                    field.fill = self.next().ok_or(Errno(EINVAL))?;
                }
                Some(b'(') => {
                    self.at += 1;
                    field.parenthesized = true;
                }
                Some(b'-') => {
                    self.at += 1;
                    field.left = true;
                }
                Some(b'^' | b'+' | b'!') => self.at += 1,
                _ => break,
            }
        }
        field.width = self.number()?;
        if self.peek() == Some(b'#') {
            field.whole = Some(self.digits()?);
        }
        if self.peek() == Some(b'.') {
            field.fraction = self.digits()?;
        }
        match self.next() {
            Some(b'n' | b'i') => Ok(field),
            _ => Err(Errno(EINVAL)),
        }
    }

    fn digits(&mut self) -> Result<usize, Errno> {
        self.at += 1;
        match self.number()? {
            count if count <= MOST_DIGITS => Ok(count),
            _ => Err(Errno(EINVAL)),
        }
    }
}

fn amount(field: &Field, value: f64) -> Vec<u8> {
    let mut raw = [0 as c_char; NUMBER_BYTES];
    let precision = field.fraction as c_int;
    let length = unsafe { snprintf(raw.as_mut_ptr(), NUMBER_BYTES, c"%.*f".as_ptr(), precision, value.abs()) };
    let length = usize::try_from(length).unwrap_or(0).min(NUMBER_BYTES - 1);
    let digits: Vec<u8> = raw[..length].iter().map(|c| c.to_ne_bytes()[0]).collect();
    let whole = digits.iter().position(|&b| b == b'.').unwrap_or(length);
    let padding = field.whole.map_or(0, |wanted| wanted.saturating_sub(whole));
    let negative = value.is_sign_negative() && !value.is_nan();
    let (before, after): (&[u8], &[u8]) = match (field.parenthesized, negative, field.whole) {
        (true, true, _) => (b"(", b")"),
        (true, false, Some(_)) => (b" ", b" "),
        (false, true, _) => (b"-", b""),
        (false, false, Some(_)) => (b" ", b""),
        _ => (b"", b""),
    };
    let mut text = before.to_vec();
    text.extend(core::iter::repeat_n(field.fill, padding));
    text.extend_from_slice(&digits);
    text.extend_from_slice(after);
    let spaces = core::iter::repeat_n(b' ', field.width.saturating_sub(text.len()));
    match field.left {
        true => text.into_iter().chain(spaces).collect(),
        false => spaces.chain(text).collect(),
    }
}

unsafe fn compose(format: &[u8], limit: usize, args: &mut VaList) -> Result<Vec<u8>, Errno> {
    let mut reader = Reader { format, at: 0 };
    let mut out = Vec::new();
    while let Some(b) = reader.next() {
        match (b, reader.peek()) {
            (b'%', Some(b'%')) => {
                reader.at += 1;
                out.push(b'%');
            }
            (b'%', _) => {
                let field = reader.field()?;
                if field.width >= limit {
                    return Err(Errno(E2BIG));
                }
                out.extend(amount(&field, unsafe { args.next_arg::<f64>() }));
            }
            _ => out.push(b),
        }
        if out.len() >= limit {
            return Err(Errno(E2BIG));
        }
    }
    Ok(out)
}

unsafe fn store(out: *mut c_char, size: usize, format: *const c_char, args: &mut VaList) -> isize {
    let composed = crate::path::c_bytes(format).and_then(|format| unsafe { compose(format, size, args) });
    errno::size(composed.map(|text| {
        unsafe {
            core::ptr::copy_nonoverlapping(text.as_ptr(), out.cast::<u8>(), text.len());
            out.add(text.len()).write(0);
        }
        text.len() as isize
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strfmon(out: *mut c_char, size: usize, format: *const c_char, mut args: ...) -> isize {
    unsafe { store(out, size, format, &mut args) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strfmon_l(
    out: *mut c_char,
    size: usize,
    _locale: LocaleT,
    format: *const c_char,
    mut args: ...
) -> isize {
    unsafe { store(out, size, format, &mut args) }
}
