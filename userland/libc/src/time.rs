use core::ffi::{c_char, c_int, c_uint, c_void};
use core::ptr;

use hxrt::time::{self as clock, Date, NANOS_PER_SECOND, SECONDS_PER_DAY};

use crate::errno::{self, EFAULT, EINTR, EINVAL, ENOSYS, EOVERFLOW, EPERM, Errno};

pub type TimeT = i64;
pub type ClockId = c_int;

pub const CLOCK_REALTIME: ClockId = 0;
pub const CLOCK_MONOTONIC: ClockId = 4;
pub const CLOCK_UPTIME: ClockId = 5;
pub const CLOCK_UPTIME_PRECISE: ClockId = 7;
pub const CLOCK_UPTIME_FAST: ClockId = 8;
pub const CLOCK_REALTIME_PRECISE: ClockId = 9;
pub const CLOCK_REALTIME_FAST: ClockId = 10;
pub const CLOCK_MONOTONIC_PRECISE: ClockId = 11;
pub const CLOCK_MONOTONIC_FAST: ClockId = 12;
pub const CLOCK_SECOND: ClockId = 13;
pub const CLOCK_THREAD_CPUTIME_ID: ClockId = 14;
pub const CLOCK_PROCESS_CPUTIME_ID: ClockId = 15;
const CPU_RESOLUTION_NS: i64 = 1000;
pub const TIMER_ABSTIME: c_int = 1;
pub const TIME_UTC: c_int = 1;

const NANOS: i64 = NANOS_PER_SECOND as i64;
const NANOS_PER_MICRO: i64 = 1_000;
const MICROS_PER_SECOND: u64 = 1_000_000;
const TM_YEAR_BASE: i64 = 1900;
const EPOCH_WEEKDAY: i64 = 4;
const ASCTIME_BYTES: usize = 26;
const UTC: &[u8; 4] = b"UTC\0";
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timespec {
    pub tv_sec: TimeT,
    pub tv_nsec: i64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Timeval {
    pub tv_sec: TimeT,
    pub tv_usec: i64,
}

#[repr(C)]
pub struct Timezone {
    pub tz_minuteswest: c_int,
    pub tz_dsttime: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Tm {
    pub tm_sec: c_int,
    pub tm_min: c_int,
    pub tm_hour: c_int,
    pub tm_mday: c_int,
    pub tm_mon: c_int,
    pub tm_year: c_int,
    pub tm_wday: c_int,
    pub tm_yday: c_int,
    pub tm_isdst: c_int,
    pub tm_gmtoff: i64,
    pub tm_zone: *const c_char,
}

pub(crate) const EMPTY_TM: Tm = Tm {
    tm_sec: 0,
    tm_min: 0,
    tm_hour: 0,
    tm_mday: 0,
    tm_mon: 0,
    tm_year: 0,
    tm_wday: 0,
    tm_yday: 0,
    tm_isdst: 0,
    tm_gmtoff: 0,
    tm_zone: ptr::null(),
};

#[thread_local]
static mut STATIC_TM: Tm = EMPTY_TM;
#[thread_local]
static mut STATIC_ASCTIME: [c_char; ASCTIME_BYTES] = [0; ASCTIME_BYTES];

impl Timespec {
    pub(crate) fn from_ns(ns: i64) -> Self {
        Self {
            tv_sec: ns.div_euclid(NANOS),
            tv_nsec: ns.rem_euclid(NANOS),
        }
    }

    pub(crate) fn to_ns(self) -> Result<i64, Errno> {
        if !(0..NANOS).contains(&self.tv_nsec) {
            return Err(Errno(EINVAL));
        }
        Ok(self.tv_sec.saturating_mul(NANOS).saturating_add(self.tv_nsec))
    }
}

pub(crate) fn realtime_at_zero() -> Result<i64, Errno> {
    hxproto::time::realtime_at_zero().ok_or(Errno(ENOSYS))
}

fn monotonic_ns() -> i64 {
    i64::try_from(clock::monotonic_ns()).unwrap_or(i64::MAX)
}

pub(crate) fn is_realtime(id: ClockId) -> bool {
    matches!(
        id,
        CLOCK_REALTIME | CLOCK_REALTIME_PRECISE | CLOCK_REALTIME_FAST | CLOCK_SECOND
    )
}

pub(crate) fn is_monotonic(id: ClockId) -> bool {
    matches!(
        id,
        CLOCK_MONOTONIC
            | CLOCK_MONOTONIC_PRECISE
            | CLOCK_MONOTONIC_FAST
            | CLOCK_UPTIME
            | CLOCK_UPTIME_PRECISE
            | CLOCK_UPTIME_FAST
    )
}

fn cpu_ns(id: ClockId) -> Option<Result<i64, Errno>> {
    let us = match id {
        CLOCK_PROCESS_CPUTIME_ID => Some(hxrt::cputime::process_us()),
        CLOCK_THREAD_CPUTIME_ID => hxrt::cputime::thread_us(),
        _ => return None,
    };
    Some(
        us.map(|us| i64::try_from(us.saturating_mul(1000)).unwrap_or(i64::MAX))
            .ok_or(Errno(EINVAL)),
    )
}

pub(crate) fn now_ns(id: ClockId) -> Result<i64, Errno> {
    if let Some(used) = cpu_ns(id) {
        return used;
    }
    let ns = if is_monotonic(id) {
        monotonic_ns()
    } else if is_realtime(id) {
        realtime_at_zero()?.saturating_add(monotonic_ns())
    } else {
        return Err(Errno(EINVAL));
    };
    Ok(if id == CLOCK_SECOND {
        ns - ns.rem_euclid(NANOS)
    } else {
        ns
    })
}

fn store<T>(out: *mut T, value: T) {
    if !out.is_null() {
        unsafe { out.write(value) }
    }
}

fn status(r: Result<(), Errno>) -> c_int {
    errno::status(r.map(|()| 0))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clock_gettime(id: ClockId, out: *mut Timespec) -> c_int {
    status(now_ns(id).map(|ns| store(out, Timespec::from_ns(ns))))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clock_getres(id: ClockId, out: *mut Timespec) -> c_int {
    let resolution = match id {
        CLOCK_SECOND => Ok(NANOS),
        CLOCK_PROCESS_CPUTIME_ID | CLOCK_THREAD_CPUTIME_ID => Ok(CPU_RESOLUTION_NS),
        _ if is_realtime(id) || is_monotonic(id) => Ok(clock::resolution_ns() as i64),
        _ => Err(Errno(EINVAL)),
    };
    status(resolution.map(|ns| store(out, Timespec::from_ns(ns))))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clock_settime(id: ClockId, wanted: *const Timespec) -> c_int {
    let wanted = match unsafe { wanted.as_ref() } {
        _ if !is_realtime(id) => Err(Errno(EINVAL)),
        None => Err(Errno(EFAULT)),
        Some(wanted) => wanted.to_ns(),
    };
    status(wanted.and_then(set_realtime))
}

fn set_realtime(ns: i64) -> Result<(), Errno> {
    if ns < 0 {
        return Err(Errno(EINVAL));
    }
    crate::job::processes()?
        .set_clock(ns.saturating_sub(monotonic_ns()))
        .map_err(Errno::from)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn settimeofday(wanted: *const Timeval, _: *const c_void) -> c_int {
    let wanted = match unsafe { wanted.as_ref() } {
        None => return 0,
        Some(t) if (0..MICROS_PER_SECOND as i64).contains(&t.tv_usec) => t
            .tv_sec
            .checked_mul(NANOS)
            .and_then(|ns| ns.checked_add(t.tv_usec * NANOS_PER_MICRO))
            .ok_or(Errno(EINVAL)),
        Some(_) => Err(Errno(EINVAL)),
    };
    status(wanted.and_then(set_realtime))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timespec_get(out: *mut Timespec, base: c_int) -> c_int {
    if base != TIME_UTC {
        return 0;
    }
    match now_ns(CLOCK_REALTIME) {
        Ok(ns) => {
            store(out, Timespec::from_ns(ns));
            base
        }
        Err(_) => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn time(out: *mut TimeT) -> TimeT {
    match now_ns(CLOCK_REALTIME) {
        Ok(ns) => {
            let seconds = ns.div_euclid(NANOS);
            store(out, seconds);
            seconds
        }
        Err(e) => {
            errno::set(e);
            -1
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gettimeofday(out: *mut Timeval, zone: *mut c_void) -> c_int {
    store(
        zone.cast::<Timezone>(),
        Timezone {
            tz_minuteswest: 0,
            tz_dsttime: 0,
        },
    );
    status(now_ns(CLOCK_REALTIME).map(|ns| {
        store(
            out,
            Timeval {
                tv_sec: ns.div_euclid(NANOS),
                tv_usec: ns.rem_euclid(NANOS) / NANOS_PER_MICRO,
            },
        )
    }))
}

fn sleep_until_monotonic(deadline_ns: i64) -> Result<(), Errno> {
    let deadline = clock::ns_to_ticks(u64::try_from(deadline_ns).unwrap_or(0));
    crate::pthread::prepare_cancellable_wait();
    crate::pthread::testcancel();
    let parker = crate::park::current()?;
    let before = crate::interrupt::caught();
    let _attention = crate::interrupt::Attention::on(parker.signal);
    loop {
        match parker.sleep(Some(deadline))? {
            crate::park::Wake::Expired => return Ok(()),
            _ if crate::interrupt::since(before) => return Err(Errno(EINTR)),
            _ => {}
        }
    }
}

fn sleep_for(ns: i64) -> Result<(), i64> {
    let deadline = monotonic_ns().saturating_add(ns);
    sleep_until_monotonic(deadline).map_err(|_| deadline.saturating_sub(monotonic_ns()).max(0))
}

pub(crate) fn pause(ns: i64) -> Result<(), Errno> {
    sleep_for(ns).map_err(|_| Errno(EINTR))
}

fn clock_sleep(id: ClockId, flags: c_int, request: *const Timespec, remain: *mut Timespec) -> Result<(), Errno> {
    if request.is_null() || !(is_realtime(id) || is_monotonic(id)) || id == CLOCK_SECOND {
        return Err(Errno(EINVAL));
    }
    let ns = unsafe { request.read() }.to_ns()?;
    if flags & TIMER_ABSTIME != 0 {
        let offset = if is_realtime(id) { realtime_at_zero()? } else { 0 };
        return sleep_until_monotonic(ns.saturating_sub(offset));
    }
    if ns < 0 {
        return Err(Errno(EINVAL));
    }
    let slept = sleep_for(ns);
    store(remain, Timespec::from_ns(slept.err().unwrap_or(0)));
    slept.map_err(|_| Errno(EINTR))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clock_nanosleep(
    id: ClockId,
    flags: c_int,
    request: *const Timespec,
    remain: *mut Timespec,
) -> c_int {
    match clock_sleep(id, flags, request, remain) {
        Ok(()) => 0,
        Err(Errno(e)) => e,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nanosleep(request: *const Timespec, remain: *mut Timespec) -> c_int {
    status(clock_sleep(CLOCK_MONOTONIC, 0, request, remain))
}

#[unsafe(no_mangle)]
pub extern "C" fn sleep(seconds: c_uint) -> c_uint {
    match sleep_for(i64::from(seconds) * NANOS) {
        Ok(()) => 0,
        Err(left) => c_uint::try_from((left as u64).div_ceil(NANOS_PER_SECOND)).unwrap_or(seconds),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn usleep(micros: c_uint) -> c_int {
    status(sleep_for(i64::from(micros) * NANOS_PER_MICRO).map_err(|_| Errno(EINTR)))
}

fn days_before_year(year: i64) -> i64 {
    clock::days_from_civil(Date { year, month: 1, day: 1 })
}

fn broken_down(seconds: TimeT) -> Result<Tm, Errno> {
    let days = seconds.div_euclid(SECONDS_PER_DAY);
    let in_day = seconds.rem_euclid(SECONDS_PER_DAY) as c_int;
    let date = clock::civil_from_days(days);
    let year = c_int::try_from(date.year - TM_YEAR_BASE).map_err(|_| Errno(EOVERFLOW))?;
    Ok(Tm {
        tm_sec: in_day % 60,
        tm_min: in_day / 60 % 60,
        tm_hour: in_day / 3600,
        tm_mday: date.day as c_int,
        tm_mon: date.month as c_int - 1,
        tm_year: year,
        tm_wday: (days + EPOCH_WEEKDAY).rem_euclid(7) as c_int,
        tm_yday: (days - days_before_year(date.year)) as c_int,
        tm_isdst: 0,
        tm_gmtoff: 0,
        tm_zone: UTC.as_ptr().cast(),
    })
}

fn seconds_of(tm: &Tm) -> Result<TimeT, Errno> {
    let months = i64::from(tm.tm_year) * 12 + i64::from(tm.tm_mon);
    let year = TM_YEAR_BASE + months.div_euclid(12);
    let month = months.rem_euclid(12) as u32 + 1;
    let days = clock::days_from_civil(Date { year, month, day: 1 }) + i64::from(tm.tm_mday) - 1;
    let within = i64::from(tm.tm_hour) * 3600 + i64::from(tm.tm_min) * 60 + i64::from(tm.tm_sec);
    days.checked_mul(SECONDS_PER_DAY)
        .and_then(|s| s.checked_add(within))
        .ok_or(Errno(EOVERFLOW))
}

fn local_time(seconds: TimeT) -> Result<Tm, Errno> {
    let (local, name) = crate::zone::current().at(seconds);
    let shifted = seconds.checked_add(local.offset).ok_or(Errno(EOVERFLOW))?;
    Ok(Tm {
        tm_gmtoff: local.offset,
        tm_isdst: c_int::from(local.dst),
        tm_zone: name,
        ..broken_down(shifted)?
    })
}

fn fill(time: *const TimeT, out: *mut Tm) -> *mut Tm {
    fill_with(time, out, broken_down)
}

fn fill_local(time: *const TimeT, out: *mut Tm) -> *mut Tm {
    fill_with(time, out, local_time)
}

fn fill_with(time: *const TimeT, out: *mut Tm, convert: fn(TimeT) -> Result<Tm, Errno>) -> *mut Tm {
    if time.is_null() || out.is_null() {
        errno::set(Errno(EINVAL));
        return ptr::null_mut();
    }
    match convert(unsafe { time.read() }) {
        Ok(tm) => {
            unsafe { out.write(tm) };
            out
        }
        Err(e) => {
            errno::set(e);
            ptr::null_mut()
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gmtime_r(time: *const TimeT, out: *mut Tm) -> *mut Tm {
    fill(time, out)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn localtime_r(time: *const TimeT, out: *mut Tm) -> *mut Tm {
    fill_local(time, out)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn gmtime(time: *const TimeT) -> *mut Tm {
    fill(time, &raw mut STATIC_TM)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn localtime(time: *const TimeT) -> *mut Tm {
    fill_local(time, &raw mut STATIC_TM)
}

fn normalize(tm: *mut Tm, local: bool) -> TimeT {
    if tm.is_null() {
        errno::set(Errno(EINVAL));
        return -1;
    }
    let hint = unsafe { (*tm).tm_isdst };
    let normalized = seconds_of(unsafe { &*tm }).and_then(|wall| match local {
        true => {
            let utc = crate::zone::current().resolve(wall, hint);
            local_time(utc).map(|b| (utc, b))
        }
        false => broken_down(wall).map(|b| (wall, b)),
    });
    match normalized {
        Ok((seconds, fields)) => {
            unsafe { tm.write(fields) };
            seconds
        }
        Err(e) => {
            errno::set(e);
            -1
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timegm(tm: *mut Tm) -> TimeT {
    normalize(tm, false)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mktime(tm: *mut Tm) -> TimeT {
    normalize(tm, true)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timelocal(tm: *mut Tm) -> TimeT {
    unsafe { mktime(tm) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn timespec_getres(out: *mut Timespec, base: c_int) -> c_int {
    match base {
        TIME_UTC if unsafe { clock_getres(CLOCK_REALTIME, out) } == 0 => base,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn difftime(end: TimeT, start: TimeT) -> f64 {
    end as f64 - start as f64
}

fn name(table: &'static [&'static str], index: c_int) -> &'static str {
    usize::try_from(index)
        .ok()
        .and_then(|i| table.get(i))
        .copied()
        .unwrap_or("?")
}

fn abbreviated(table: &'static [&'static str], index: c_int) -> &'static str {
    let full = name(table, index);
    &full[..full.len().min(3)]
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn asctime_r(tm: *const Tm, out: *mut c_char) -> *mut c_char {
    if tm.is_null() || out.is_null() {
        errno::set(Errno(EINVAL));
        return ptr::null_mut();
    }
    let tm = unsafe { &*tm };
    let buffer = unsafe { core::slice::from_raw_parts_mut(out.cast::<u8>(), ASCTIME_BYTES) };
    let mut writer = Output::new(buffer);
    let year = i64::from(tm.tm_year) + TM_YEAR_BASE;
    let written = core::fmt::write(
        &mut writer,
        format_args!(
            "{} {}{:3} {:02}:{:02}:{:02} {}\n",
            abbreviated(&WEEKDAYS, tm.tm_wday),
            abbreviated(&MONTHS, tm.tm_mon),
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec,
            year
        ),
    );
    if written.is_err() || writer.terminate().is_none() {
        errno::set(Errno(EOVERFLOW));
        return ptr::null_mut();
    }
    out
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn asctime(tm: *const Tm) -> *mut c_char {
    unsafe { asctime_r(tm, (&raw mut STATIC_ASCTIME).cast()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ctime_r(time: *const TimeT, out: *mut c_char) -> *mut c_char {
    let mut tm = EMPTY_TM;
    if fill(time, &mut tm).is_null() {
        return ptr::null_mut();
    }
    unsafe { asctime_r(&tm, out) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ctime(time: *const TimeT) -> *mut c_char {
    unsafe { ctime_r(time, (&raw mut STATIC_ASCTIME).cast()) }
}

struct Output<'a> {
    buffer: &'a mut [u8],
    len: usize,
}

impl<'a> Output<'a> {
    fn new(buffer: &'a mut [u8]) -> Self {
        Self { buffer, len: 0 }
    }

    fn put(&mut self, bytes: &[u8]) -> core::fmt::Result {
        let end = self.len.checked_add(bytes.len()).ok_or(core::fmt::Error)?;
        let room = self.buffer.get_mut(self.len..end).ok_or(core::fmt::Error)?;
        room.copy_from_slice(bytes);
        self.len = end;
        Ok(())
    }

    fn terminate(&mut self) -> Option<usize> {
        *self.buffer.get_mut(self.len)? = 0;
        Some(self.len)
    }
}

impl core::fmt::Write for Output<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.put(s.as_bytes())
    }
}

fn weeks_in_iso_year(year: i64) -> i64 {
    let starts_on = |y: i64| (y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400)).rem_euclid(7);
    if starts_on(year) == 4 || starts_on(year - 1) == 3 {
        53
    } else {
        52
    }
}

fn iso_week(tm: &Tm) -> (i64, i64) {
    let year = i64::from(tm.tm_year) + TM_YEAR_BASE;
    let monday_based = (i64::from(tm.tm_wday) + 6).rem_euclid(7);
    let week = (i64::from(tm.tm_yday) - monday_based + 10).div_euclid(7);
    if week < 1 {
        (year - 1, weeks_in_iso_year(year - 1))
    } else if week > weeks_in_iso_year(year) {
        (year + 1, 1)
    } else {
        (year, week)
    }
}

#[derive(Clone, Copy)]
struct Padding {
    plus: bool,
    width: Option<usize>,
}

const CENTURY: usize = 2;
const WHOLE_YEAR: usize = 4;
const MONTH_AND_DAY: usize = 6;

fn put_year(out: &mut Output, value: i64, usual: usize, asked: Padding) -> core::fmt::Result {
    use core::fmt::Write;
    let magnitude = value.unsigned_abs();
    let digits = magnitude.checked_ilog10().map_or(1, |log| log as usize + 1);
    let needs_plus = match asked.width {
        Some(width) => asked.plus && digits.max(width) > usual,
        None => usual == WHOLE_YEAR && digits > usual,
    };
    let sign = match (value < 0, needs_plus) {
        (true, _) => "-",
        (false, true) => "+",
        (false, false) => "",
    };
    let filled = match asked.width {
        Some(width) => width.saturating_sub(sign.len()),
        None => usual.saturating_sub(sign.len()),
    };
    write!(out, "{sign}{magnitude:0filled$}")
}

fn format_tm(out: &mut Output, format: &[u8], tm: &Tm) -> core::fmt::Result {
    use core::fmt::Write;
    let year = i64::from(tm.tm_year) + TM_YEAR_BASE;
    let hour12 = match tm.tm_hour % 12 {
        0 => 12,
        h => h,
    };
    let mut bytes = format.iter().copied();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.put(&[b])?;
            continue;
        }
        let mut conversion = bytes.next().unwrap_or(b'%');
        let mut plus = false;
        let mut width = None;
        while matches!(conversion, b'0' | b'+') && width.is_none() {
            plus = conversion == b'+';
            conversion = bytes.next().unwrap_or(b'%');
        }
        while conversion.is_ascii_digit() {
            let digit = usize::from(conversion - b'0');
            width = Some(width.unwrap_or(0_usize).saturating_mul(10).saturating_add(digit));
            conversion = bytes.next().unwrap_or(b'%');
        }
        let asked = Padding { plus, width };
        if matches!(conversion, b'E' | b'O') {
            conversion = bytes.next().unwrap_or(b'%');
        }
        match conversion {
            b'a' => out.write_str(abbreviated(&WEEKDAYS, tm.tm_wday))?,
            b'A' => out.write_str(name(&WEEKDAYS, tm.tm_wday))?,
            b'b' | b'h' => out.write_str(abbreviated(&MONTHS, tm.tm_mon))?,
            b'B' => out.write_str(name(&MONTHS, tm.tm_mon))?,
            b'c' => format_tm(out, b"%a %b %e %H:%M:%S %Y", tm)?,
            b'C' => put_year(out, year / 100, CENTURY, asked)?,
            b'd' => write!(out, "{:02}", tm.tm_mday)?,
            b'D' | b'x' => format_tm(out, b"%m/%d/%y", tm)?,
            b'e' => write!(out, "{:2}", tm.tm_mday)?,
            b'F' => {
                let width = asked.width.map(|w| w.saturating_sub(MONTH_AND_DAY));
                put_year(out, year, WHOLE_YEAR, Padding { width, ..asked })?;
                format_tm(out, b"-%m-%d", tm)?
            }
            b'g' => write!(out, "{:02}", iso_week(tm).0.rem_euclid(100))?,
            b'G' => put_year(out, iso_week(tm).0, WHOLE_YEAR, asked)?,
            b'H' => write!(out, "{:02}", tm.tm_hour)?,
            b'I' => write!(out, "{hour12:02}")?,
            b'k' => write!(out, "{:2}", tm.tm_hour)?,
            b'l' => write!(out, "{hour12:2}")?,
            b'P' => out.write_str(if tm.tm_hour < 12 { "am" } else { "pm" })?,
            b'j' => write!(out, "{:03}", tm.tm_yday + 1)?,
            b'm' => write!(out, "{:02}", tm.tm_mon + 1)?,
            b'M' => write!(out, "{:02}", tm.tm_min)?,
            b'%' => out.put(b"%")?,
            b'n' => out.put(b"\n")?,
            b'p' => out.write_str(if tm.tm_hour < 12 { "AM" } else { "PM" })?,
            b'r' => format_tm(out, b"%I:%M:%S %p", tm)?,
            b'R' => format_tm(out, b"%H:%M", tm)?,
            b's' => write!(out, "{}", seconds_of(tm).map_err(|_| core::fmt::Error)? - tm.tm_gmtoff)?,
            b'S' => write!(out, "{:02}", tm.tm_sec)?,
            b't' => out.put(b"\t")?,
            b'T' | b'X' => format_tm(out, b"%H:%M:%S", tm)?,
            b'u' => write!(out, "{}", if tm.tm_wday == 0 { 7 } else { tm.tm_wday })?,
            b'U' => write!(out, "{:02}", (tm.tm_yday + 7 - tm.tm_wday) / 7)?,
            b'V' => write!(out, "{:02}", iso_week(tm).1)?,
            b'w' => write!(out, "{}", tm.tm_wday)?,
            b'W' => write!(out, "{:02}", (tm.tm_yday + 7 - (tm.tm_wday + 6) % 7) / 7)?,
            b'y' => write!(out, "{:02}", year.rem_euclid(100))?,
            b'Y' => put_year(out, year, WHOLE_YEAR, asked)?,
            b'z' => {
                let offset = tm.tm_gmtoff;
                let minutes = offset.abs() / 60;
                let sign = if offset < 0 { '-' } else { '+' };
                write!(out, "{sign}{:02}{:02}", minutes / 60, minutes % 60)?
            }
            b'Z' if !tm.tm_zone.is_null() => {
                let zone = unsafe { core::ffi::CStr::from_ptr(tm.tm_zone) };
                out.put(zone.to_bytes())?
            }
            b'Z' => {}
            other => out.put(&[b'%', other])?,
        }
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn strftime(out: *mut c_char, size: usize, format: *const c_char, tm: *const Tm) -> usize {
    if out.is_null() || format.is_null() || tm.is_null() || size == 0 {
        return 0;
    }
    let buffer = unsafe { core::slice::from_raw_parts_mut(out.cast::<u8>(), size) };
    let format = unsafe { core::ffi::CStr::from_ptr(format) }.to_bytes();
    let mut writer = Output::new(buffer);
    let formatted = format_tm(&mut writer, format, unsafe { &*tm });
    match formatted.ok().and_then(|()| writer.terminate()) {
        Some(len) => len,
        None => {
            buffer[0] = 0;
            0
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn clock_getcpuclockid(pid: c_int, out: *mut ClockId) -> c_int {
    if pid != 0 && pid != crate::unistd::getpid() {
        return EPERM;
    }
    store(out, CLOCK_PROCESS_CPUTIME_ID);
    0
}

#[unsafe(no_mangle)]
pub static mut tzname: [*const c_char; 2] = [c"UTC".as_ptr(), c"UTC".as_ptr()];
#[unsafe(no_mangle)]
pub static mut timezone: core::ffi::c_long = 0;
#[unsafe(no_mangle)]
pub static mut daylight: c_int = 0;

#[unsafe(no_mangle)]
pub extern "C" fn tzset() {
    crate::zone::reset();
}
