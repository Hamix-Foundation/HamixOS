use core::ffi::{CStr, c_char, c_int};
use core::ptr;

use crate::time::Tm;

const DAYS: [&[u8]; 7] = [
    b"sunday",
    b"monday",
    b"tuesday",
    b"wednesday",
    b"thursday",
    b"friday",
    b"saturday",
];
const MONTHS: [&[u8]; 12] = [
    b"january",
    b"february",
    b"march",
    b"april",
    b"may",
    b"june",
    b"july",
    b"august",
    b"september",
    b"october",
    b"november",
    b"december",
];
const ABBREVIATION: usize = 3;
const TM_YEAR_BASE: c_int = 1900;

struct Scanner<'a> {
    text: &'a [u8],
    at: usize,
}

impl Scanner<'_> {
    fn skip_space(&mut self) {
        while self.text.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
    }

    fn literal(&mut self, b: u8) -> Option<()> {
        (self.text.get(self.at) == Some(&b)).then(|| self.at += 1)
    }

    fn number(&mut self, digits: usize, low: i64, high: i64) -> Option<c_int> {
        self.skip_space();
        let negative = self.text.get(self.at) == Some(&b'-') && low < 0;
        if negative || self.text.get(self.at) == Some(&b'+') {
            self.at += 1;
        }
        let start = self.at;
        let mut value: i64 = 0;
        while self.at - start < digits {
            let Some(d) = self.text.get(self.at).filter(|b| b.is_ascii_digit()) else {
                break;
            };
            value = value * 10 + i64::from(d - b'0');
            self.at += 1;
        }
        if self.at == start {
            return None;
        }
        let value = if negative { -value } else { value };
        (low..=high).contains(&value).then_some(value as c_int)
    }

    fn name(&mut self, names: &[&[u8]]) -> Option<c_int> {
        self.skip_space();
        let rest = &self.text[self.at..];
        let matches = |full: &[u8], len: usize| rest.len() >= len && rest[..len].eq_ignore_ascii_case(&full[..len]);
        names.iter().enumerate().find_map(|(i, full)| {
            let len = match matches(full, full.len()) {
                true => full.len(),
                false if matches(full, ABBREVIATION) => ABBREVIATION,
                false => return None,
            };
            self.at += len;
            Some(i as c_int)
        })
    }

    fn word(&mut self, word: &[u8]) -> bool {
        let rest = &self.text[self.at..];
        let hit = rest.len() >= word.len() && rest[..word.len()].eq_ignore_ascii_case(word);
        if hit {
            self.at += word.len();
        }
        hit
    }
}

struct Fields {
    century: Option<c_int>,
    short_year: Option<c_int>,
    afternoon: Option<bool>,
}

fn parse(s: &mut Scanner, format: &[u8], tm: &mut Tm, fields: &mut Fields) -> Option<()> {
    let mut f = 0;
    while let Some(&c) = format.get(f) {
        f += 1;
        if c.is_ascii_whitespace() {
            s.skip_space();
            continue;
        }
        if c != b'%' {
            s.literal(c)?;
            continue;
        }
        let mut conversion = *format.get(f)?;
        f += 1;
        if matches!(conversion, b'E' | b'O') {
            conversion = *format.get(f)?;
            f += 1;
        }
        match conversion {
            b'%' => s.literal(b'%')?,
            b'a' | b'A' => tm.tm_wday = s.name(&DAYS)?,
            b'b' | b'B' | b'h' => tm.tm_mon = s.name(&MONTHS)?,
            b'c' => parse(s, b"%a %b %e %H:%M:%S %Y", tm, fields)?,
            b'C' => fields.century = Some(s.number(2, 0, 99)?),
            b'd' | b'e' => tm.tm_mday = s.number(2, 1, 31)?,
            b'D' => parse(s, b"%m/%d/%y", tm, fields)?,
            b'F' => parse(s, b"%Y-%m-%d", tm, fields)?,
            b'H' | b'k' => tm.tm_hour = s.number(2, 0, 23)?,
            b'I' | b'l' => tm.tm_hour = s.number(2, 1, 12)? % 12,
            b'j' => tm.tm_yday = s.number(3, 1, 366)? - 1,
            b'm' => tm.tm_mon = s.number(2, 1, 12)? - 1,
            b'M' => tm.tm_min = s.number(2, 0, 59)?,
            b'n' | b't' => s.skip_space(),
            b'p' => {
                s.skip_space();
                fields.afternoon = match () {
                    _ if s.word(b"AM") => Some(false),
                    _ if s.word(b"PM") => Some(true),
                    _ => return None,
                };
            }
            b'r' => parse(s, b"%I:%M:%S %p", tm, fields)?,
            b'R' => parse(s, b"%H:%M", tm, fields)?,
            b'S' => tm.tm_sec = s.number(2, 0, 60)?,
            b'T' => parse(s, b"%H:%M:%S", tm, fields)?,
            b'u' => tm.tm_wday = s.number(1, 1, 7)? % 7,
            b'w' => tm.tm_wday = s.number(1, 0, 6)?,
            b'y' => fields.short_year = Some(s.number(2, 0, 99)?),
            b'Y' => tm.tm_year = s.number(4, 0, 9999)? - TM_YEAR_BASE,
            b'z' => {
                s.skip_space();
                if s.word(b"Z") {
                    tm.tm_gmtoff = 0;
                    continue;
                }
                let sign = match s.text.get(s.at) {
                    Some(b'+') => 1,
                    Some(b'-') => -1,
                    _ => return None,
                };
                s.at += 1;
                let hours = s.number(2, 0, 23)?;
                s.literal(b':');
                let minutes = s.number(2, 0, 59)?;
                tm.tm_gmtoff = sign * (i64::from(hours) * 3600 + i64::from(minutes) * 60);
            }
            b'Z' => {
                s.skip_space();
                while s.text.get(s.at).is_some_and(u8::is_ascii_alphabetic) {
                    s.at += 1;
                }
            }
            _ => return None,
        }
    }
    Some(())
}

fn finish(tm: &mut Tm, fields: &Fields) {
    match (fields.century, fields.short_year) {
        (Some(c), Some(y)) => tm.tm_year = c * 100 + y - TM_YEAR_BASE,
        (Some(c), None) => tm.tm_year = c * 100 - TM_YEAR_BASE,
        (None, Some(y)) if y < 69 => tm.tm_year = y + 100,
        (None, Some(y)) => tm.tm_year = y,
        (None, None) => {}
    }
    if fields.afternoon == Some(true) && tm.tm_hour < 12 {
        tm.tm_hour += 12;
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strptime(text: *const c_char, format: *const c_char, tm: *mut Tm) -> *mut c_char {
    if text.is_null() || format.is_null() || tm.is_null() {
        return ptr::null_mut();
    }
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes();
    let format = unsafe { CStr::from_ptr(format) }.to_bytes();
    let mut scanner = Scanner { text: bytes, at: 0 };
    let mut fields = Fields {
        century: None,
        short_year: None,
        afternoon: None,
    };
    let tm = unsafe { &mut *tm };
    match parse(&mut scanner, format, tm, &mut fields) {
        Some(()) => {
            finish(tm, &fields);
            unsafe { text.add(scanner.at).cast_mut() }
        }
        None => ptr::null_mut(),
    }
}
