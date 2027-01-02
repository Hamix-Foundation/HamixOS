use core::ffi::{c_char, c_int};
use core::ptr;

use crate::time::{EMPTY_TM, Tm, localtime_r, mktime, time};

const NO_TEMPLATE_NAME: c_int = 1;
const UNREADABLE: c_int = 2;
const NO_MATCH: c_int = 7;
const IMPOSSIBLE_TIME: c_int = 8;
const UNSET: c_int = c_int::MIN;
const DAYS_IN_WEEK: c_int = 7;
const MONTHS: c_int = 12;

#[unsafe(no_mangle)]
pub static mut getdate_err: c_int = 0;

fn unset() -> Tm {
    Tm {
        tm_sec: UNSET,
        tm_min: UNSET,
        tm_hour: UNSET,
        tm_mday: UNSET,
        tm_mon: UNSET,
        tm_year: UNSET,
        tm_wday: UNSET,
        tm_yday: UNSET,
        ..EMPTY_TM
    }
}

fn matching(text: *const c_char) -> Result<Tm, c_int> {
    let name = unsafe { crate::env::secure_getenv(c"DATEMSK".as_ptr()) };
    if name.is_null() || unsafe { *name } == 0 {
        return Err(NO_TEMPLATE_NAME);
    }
    let templates = unsafe { crate::stdio::fopen(name, c"re".as_ptr()) };
    if templates.is_null() {
        return Err(UNREADABLE);
    }
    let mut line: *mut c_char = ptr::null_mut();
    let mut room = 0;
    let mut found = Err(NO_MATCH);
    while found.is_err() {
        let length = unsafe { crate::stdio::getline(&mut line, &mut room, templates) };
        let Ok(length @ 1..) = usize::try_from(length) else {
            break;
        };
        unsafe {
            let last = line.add(length - 1);
            if last.read() == b'\n' as c_char {
                last.write(0);
            }
        }
        let mut read = unset();
        let end = unsafe { crate::strptime::strptime(text, line, &mut read) };
        if !end.is_null() && unsafe { rest_is_blank(end) } {
            found = Ok(read);
        }
    }
    unsafe {
        crate::malloc::free(line.cast());
        crate::stdio::fclose(templates);
    }
    found
}

unsafe fn rest_is_blank(rest: *const c_char) -> bool {
    let rest = unsafe { core::ffi::CStr::from_ptr(rest) }.to_bytes();
    rest.iter().all(u8::is_ascii_whitespace)
}

fn earlier(read: &Tm, now: &Tm) -> bool {
    (read.tm_hour, read.tm_min, read.tm_sec) < (now.tm_hour, now.tm_min, now.tm_sec)
}

fn complete(mut read: Tm, now: &Tm) -> Option<Tm> {
    let or = |value: c_int, otherwise: c_int| if value == UNSET { otherwise } else { value };
    let dated = read.tm_mday != UNSET || read.tm_mon != UNSET || read.tm_year != UNSET;
    let timed = read.tm_hour != UNSET || read.tm_min != UNSET || read.tm_sec != UNSET;
    let weekday = read.tm_wday;
    if timed {
        read.tm_hour = or(read.tm_hour, 0);
        read.tm_min = or(read.tm_min, 0);
        read.tm_sec = or(read.tm_sec, 0);
    } else {
        (read.tm_hour, read.tm_min, read.tm_sec) = (now.tm_hour, now.tm_min, now.tm_sec);
    }
    match dated {
        true => {
            let month_given = read.tm_mon != UNSET;
            let year_given = read.tm_year != UNSET;
            read.tm_mon = or(read.tm_mon, if year_given { 0 } else { now.tm_mon });
            let whole_month = month_given || year_given;
            let same_month = read.tm_mon == now.tm_mon && !year_given;
            read.tm_mday = or(read.tm_mday, if whole_month && !same_month { 1 } else { now.tm_mday });
            let passed = month_given && (read.tm_mon, read.tm_mday) < (now.tm_mon, now.tm_mday);
            let next_year = !year_given && passed && read.tm_mon < now.tm_mon;
            read.tm_year = or(read.tm_year, now.tm_year + c_int::from(next_year));
        }
        false => {
            (read.tm_year, read.tm_mon, read.tm_mday) = (now.tm_year, now.tm_mon, now.tm_mday);
            if weekday != UNSET {
                read.tm_mday += (weekday - now.tm_wday).rem_euclid(DAYS_IN_WEEK);
            } else if timed && earlier(&read, now) {
                read.tm_mday += 1;
            }
        }
    }
    read.tm_isdst = -1;
    let (month, day) = (read.tm_mon, read.tm_mday);
    let settled = unsafe { mktime(&mut read) } != -1 && (0..MONTHS).contains(&month);
    let impossible = dated && read.tm_mday != day;
    (settled && !impossible).then_some(read)
}

fn parse(text: *const c_char, out: &mut Tm) -> c_int {
    let read = match matching(text) {
        Ok(read) => read,
        Err(e) => return e,
    };
    let seconds = unsafe { time(ptr::null_mut()) };
    let mut now = EMPTY_TM;
    unsafe { localtime_r(&seconds, &mut now) };
    match complete(read, &now) {
        Some(tm) => {
            *out = tm;
            0
        }
        None => IMPOSSIBLE_TIME,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getdate_r(text: *const c_char, out: *mut Tm) -> c_int {
    parse(text, unsafe { &mut *out })
}

static mut DATE: core::mem::MaybeUninit<Tm> = core::mem::MaybeUninit::uninit();

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getdate(text: *const c_char) -> *mut Tm {
    let mut date = EMPTY_TM;
    let result = parse(text, &mut date);
    unsafe {
        getdate_err = result;
        if result != 0 {
            return ptr::null_mut();
        }
        let kept = (&raw mut DATE).cast::<Tm>();
        kept.write(date);
        kept
    }
}
