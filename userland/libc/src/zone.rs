use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};

use hxrt::time::{self as clock, Date, SECONDS_PER_DAY};

use crate::spin::Spin;

const ZONEINFO: &[u8] = b"/usr/share/zoneinfo/";
const LOCALTIME: &CStr = c"/etc/localtime";
const DEFAULT_RULES: &[u8] = b"M3.2.0,M11.1.0";
const DEFAULT_TIME: i64 = 2 * 3600;
const NAME_BYTES: usize = 16;
const MAX_TZIF_BYTES: usize = 1 << 20;
const DAYS_IN_MONTH: [i64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local {
    pub offset: i64,
    pub dst: bool,
    name: [u8; NAME_BYTES],
}

impl Local {
    const UTC: Self = Self::named(0, false, b"UTC");

    const fn named(offset: i64, dst: bool, text: &[u8]) -> Self {
        let mut name = [0u8; NAME_BYTES];
        let mut i = 0;
        while i < text.len() && i < NAME_BYTES - 1 {
            name[i] = text[i];
            i += 1;
        }
        Self { offset, dst, name }
    }
}

#[derive(Clone, Copy, Debug)]
enum Day {
    Julian(i64),
    Zero(i64),
    Month { month: i64, week: i64, weekday: i64 },
}

#[derive(Clone, Copy, Debug)]
struct Rule {
    day: Day,
    time: i64,
}

#[derive(Clone, Debug)]
struct Posix {
    standard: Local,
    summer: Option<(Local, Rule, Rule)>,
}

#[derive(Clone, Debug)]
struct Tzif {
    transitions: Vec<i64>,
    indices: Vec<u8>,
    types: Vec<Local>,
    footer: Option<Posix>,
}

#[derive(Clone, Debug)]
enum Rules {
    Fixed(Local),
    Posix(Posix),
    Tzif(Tzif),
}

pub struct Zone {
    source: Option<Vec<u8>>,
    rules: Rules,
}

struct Cursor<'a> {
    text: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn eat(&mut self, b: u8) -> bool {
        let hit = self.peek() == Some(b);
        self.at += usize::from(hit);
        hit
    }

    fn number(&mut self) -> Option<i64> {
        let start = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) && self.at - start < 4 {
            self.at += 1;
        }
        let digits = &self.text[start..self.at];
        (!digits.is_empty()).then(|| digits.iter().fold(0, |v, &d| v * 10 + i64::from(d - b'0')))
    }

    fn name(&mut self) -> Option<&'a [u8]> {
        if self.eat(b'<') {
            let start = self.at;
            while self.peek().is_some_and(|b| b != b'>') {
                self.at += 1;
            }
            let name = &self.text[start..self.at];
            return (self.eat(b'>') && name.len() >= 3).then_some(name);
        }
        let start = self.at;
        while self.peek().is_some_and(|b| b.is_ascii_alphabetic()) {
            self.at += 1;
        }
        let name = &self.text[start..self.at];
        (name.len() >= 3).then_some(name)
    }

    fn time(&mut self) -> Option<i64> {
        let sign = match self.peek() {
            Some(b'-') => {
                self.at += 1;
                -1
            }
            Some(b'+') => {
                self.at += 1;
                1
            }
            _ => 1,
        };
        let hours = self.number()?;
        let minutes = if self.eat(b':') { self.number()? } else { 0 };
        let seconds = if self.eat(b':') { self.number()? } else { 0 };
        (hours <= 167 && minutes < 60 && seconds < 60).then_some(sign * (hours * 3600 + minutes * 60 + seconds))
    }

    fn rule(&mut self) -> Option<Rule> {
        let day = match self.peek()? {
            b'J' => {
                self.at += 1;
                Day::Julian(self.number().filter(|d| (1..=365).contains(d))?)
            }
            b'M' => {
                self.at += 1;
                let month = self.number().filter(|m| (1..=12).contains(m))?;
                let week = self.eat(b'.').then(|| self.number())?.filter(|w| (1..=5).contains(w))?;
                let weekday = self.eat(b'.').then(|| self.number())?.filter(|d| (0..=6).contains(d))?;
                Day::Month { month, week, weekday }
            }
            _ => Day::Zero(self.number().filter(|d| (0..=365).contains(d))?),
        };
        let time = match self.eat(b'/') {
            true => self.time()?,
            false => DEFAULT_TIME,
        };
        Some(Rule { day, time })
    }
}

fn parse_posix(text: &[u8]) -> Option<Posix> {
    let mut c = Cursor { text, at: 0 };
    let standard_name = c.name()?;
    let standard_offset = -c.time()?;
    let standard = Local::named(standard_offset, false, standard_name);
    if c.peek().is_none() {
        return Some(Posix { standard, summer: None });
    }
    let summer_name = c.name()?;
    let summer_offset = match c.peek() {
        Some(b',') | None => standard_offset + 3600,
        _ => -c.time()?,
    };
    let summer = Local::named(summer_offset, true, summer_name);
    let rules_text = match c.eat(b',') {
        true => &text[c.at..],
        false if c.peek().is_none() => DEFAULT_RULES,
        false => return None,
    };
    let mut r = Cursor {
        text: rules_text,
        at: 0,
    };
    let start = r.rule()?;
    let end = r.eat(b',').then(|| r.rule())??;
    (r.peek().is_none()).then_some(Posix {
        standard,
        summer: Some((summer, start, end)),
    })
}

fn leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn year_start(year: i64) -> i64 {
    clock::days_from_civil(Date { year, month: 1, day: 1 })
}

fn day_of_year(day: Day, year: i64) -> i64 {
    match day {
        Day::Julian(n) => n - 1 + i64::from(leap(year) && n > 59),
        Day::Zero(n) => n,
        Day::Month { month, week, weekday } => {
            let first = clock::days_from_civil(Date {
                year,
                month: month as u32,
                day: 1,
            });
            let first_weekday = (first + 4).rem_euclid(7);
            let mut day = (weekday - first_weekday).rem_euclid(7) + (week - 1) * 7;
            let length = DAYS_IN_MONTH[month as usize - 1] + i64::from(month == 2 && leap(year));
            while day >= length {
                day -= 7;
            }
            first - year_start(year) + day
        }
    }
}

fn year_of(seconds: i64) -> i64 {
    clock::civil_from_days(seconds.div_euclid(SECONDS_PER_DAY)).year
}

impl Posix {
    fn local(&self, utc: i64) -> Local {
        let Some((summer, start, end)) = &self.summer else {
            return self.standard;
        };
        let year = year_of(utc + self.standard.offset);
        let at = |rule: &Rule, offset: i64| {
            (year_start(year) + day_of_year(rule.day, year)) * SECONDS_PER_DAY + rule.time - offset
        };
        let begins = at(start, self.standard.offset);
        let ends = at(end, summer.offset);
        let in_summer = match begins < ends {
            true => utc >= begins && utc < ends,
            false => !(utc >= ends && utc < begins),
        };
        if in_summer { *summer } else { self.standard }
    }

    fn names(&self) -> (Local, Option<Local>) {
        (self.standard, self.summer.as_ref().map(|s| s.0))
    }
}

fn be32(data: &[u8], at: usize) -> Option<i64> {
    data.get(at..at + 4)
        .map(|b| i64::from(i32::from_be_bytes([b[0], b[1], b[2], b[3]])))
}

fn be64(data: &[u8], at: usize) -> Option<i64> {
    let b = data.get(at..at + 8)?;
    Some(i64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
}

fn parse_tzif(data: &[u8]) -> Option<Tzif> {
    let header = |at: usize| -> Option<(u8, [usize; 6])> {
        if data.get(at..at + 4)? != b"TZif" {
            return None;
        }
        let version = *data.get(at + 4)?;
        let mut counts = [0usize; 6];
        for (i, c) in counts.iter_mut().enumerate() {
            *c = usize::try_from(be32(data, at + 20 + 4 * i)?).ok()?;
        }
        Some((version, counts))
    };
    let block_len = |c: [usize; 6], time_bytes: usize| {
        let [isut, isstd, leaps, times, types, chars] = c;
        times * time_bytes + times + types * 6 + chars + leaps * (time_bytes + 4) + isstd + isut
    };
    let (version, v1) = header(0)?;
    let (start, counts, time_bytes) = match version {
        0 => (44, v1, 4),
        _ => {
            let second = 44 + block_len(v1, 4);
            (second + 44, header(second)?.1, 8)
        }
    };
    let [_, _, _, times, types, chars] = counts;
    if types == 0 || types > 256 || chars == 0 {
        return None;
    }
    let mut at = start;
    let mut transitions = Vec::with_capacity(times);
    for i in 0..times {
        transitions.push(match time_bytes {
            4 => be32(data, at + 4 * i)?,
            _ => be64(data, at + 8 * i)?,
        });
    }
    at += times * time_bytes;
    let indices = data.get(at..at + times)?.to_vec();
    if indices.iter().any(|&i| usize::from(i) >= types) {
        return None;
    }
    at += times;
    let designations = data.get(at + types * 6..at + types * 6 + chars)?;
    let mut kinds = Vec::with_capacity(types);
    for i in 0..types {
        let base = at + 6 * i;
        let offset = be32(data, base)?;
        let dst = *data.get(base + 4)? != 0;
        let index = usize::from(*data.get(base + 5)?);
        let name = designations.get(index..)?;
        let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())];
        kinds.push(Local::named(offset, dst, name));
    }
    let footer = match version {
        0 => None,
        _ => {
            let end = start + block_len(counts, 8);
            let rest = data.get(end..)?;
            let text = rest.strip_prefix(b"\n")?;
            let line = &text[..text.iter().position(|&b| b == b'\n')?];
            match line.is_empty() {
                true => None,
                false => parse_posix(line),
            }
        }
    };
    Some(Tzif {
        transitions,
        indices,
        types: kinds,
        footer,
    })
}

impl Tzif {
    fn first_standard(&self) -> Local {
        self.types.iter().copied().find(|t| !t.dst).unwrap_or(self.types[0])
    }

    fn local(&self, utc: i64) -> Local {
        let count = self.transitions.partition_point(|&t| t <= utc);
        match (count, &self.footer) {
            (0, _) => self.first_standard(),
            (n, Some(footer)) if n == self.transitions.len() => footer.local(utc),
            (n, _) => self.types[usize::from(self.indices[n - 1])],
        }
    }

    fn names(&self) -> (Local, Option<Local>) {
        if let Some(footer) = &self.footer {
            return footer.names();
        }
        let last = |dst: bool| {
            self.indices
                .iter()
                .rev()
                .map(|&i| self.types[usize::from(i)])
                .find(|t| t.dst == dst)
        };
        (last(false).unwrap_or_else(|| self.first_standard()), last(true))
    }
}

impl Rules {
    fn local(&self, utc: i64) -> Local {
        match self {
            Self::Fixed(l) => *l,
            Self::Posix(p) => p.local(utc),
            Self::Tzif(t) => t.local(utc),
        }
    }

    fn names(&self) -> (Local, Option<Local>) {
        match self {
            Self::Fixed(l) => (*l, None),
            Self::Posix(p) => p.names(),
            Self::Tzif(t) => t.names(),
        }
    }
}

fn read_tzif(path: &[u8]) -> Option<Tzif> {
    let mut name = path.to_vec();
    name.push(0);
    let name = CStr::from_bytes_with_nul(&name).ok()?;
    let data = crate::accounts::read_file(name).ok()?;
    (data.len() <= MAX_TZIF_BYTES).then(|| parse_tzif(&data))?
}

fn load(source: Option<&[u8]>) -> Rules {
    let Some(text) = source else {
        return read_tzif(LOCALTIME.to_bytes()).map_or(Rules::Fixed(Local::UTC), Rules::Tzif);
    };
    let text = text.strip_prefix(b":").unwrap_or(text);
    if text.is_empty() {
        return Rules::Fixed(Local::UTC);
    }
    if text[0] != b'/'
        && let Some(posix) = parse_posix(text)
    {
        return Rules::Posix(posix);
    }
    let path = match text[0] {
        b'/' => text.to_vec(),
        _ if text.windows(2).any(|w| w == b"..") => return Rules::Fixed(Local::UTC),
        _ => [ZONEINFO, text].concat(),
    };
    read_tzif(&path).map_or(Rules::Fixed(Local::UTC), Rules::Tzif)
}

static CURRENT: Spin<Option<&'static Zone>> = Spin::new(None);

fn source() -> Option<Vec<u8>> {
    crate::env::lookup(b"TZ").map(|p| unsafe { CStr::from_ptr(p) }.to_bytes().to_vec())
}

pub fn current() -> &'static Zone {
    let wanted = source();
    if let Some(zone) = CURRENT.with(|c| *c).filter(|z| z.source == wanted) {
        return zone;
    }
    let rules = load(wanted.as_deref());
    let zone: &'static Zone = Box::leak(Box::new(Zone { source: wanted, rules }));
    publish(zone);
    CURRENT.with(|c| *c = Some(zone));
    zone
}

static NAMES: Spin<Vec<&'static [u8; NAME_BYTES]>> = Spin::new(Vec::new());

fn interned(local: Local) -> *const c_char {
    let found = NAMES.with(|names| names.iter().copied().find(|n| **n == local.name));
    let name = found.unwrap_or_else(|| {
        let leaked: &'static [u8; NAME_BYTES] = Box::leak(Box::new(local.name));
        NAMES.with(|names| names.push(leaked));
        leaked
    });
    name.as_ptr().cast()
}

fn publish(zone: &Zone) {
    let (standard, summer) = zone.rules.names();
    unsafe {
        crate::time::tzname = [interned(standard), interned(summer.unwrap_or(standard))];
        crate::time::timezone = -standard.offset as core::ffi::c_long;
        crate::time::daylight = core::ffi::c_int::from(summer.is_some());
    }
}

impl Zone {
    pub fn at(&self, utc: i64) -> (Local, *const c_char) {
        let local = self.rules.local(utc);
        (local, interned(local))
    }

    pub fn resolve(&self, wall: i64, dst_hint: core::ffi::c_int) -> i64 {
        let mut offsets: Vec<i64> = [-2, -1, 0, 1, 2]
            .iter()
            .map(|d| self.rules.local(wall + d * SECONDS_PER_DAY).offset)
            .collect();
        offsets.dedup();
        let candidates: Vec<(i64, Local)> = offsets
            .iter()
            .map(|&o| (wall - o, self.rules.local(wall - o)))
            .filter(|(t, l)| t + l.offset == wall)
            .collect();
        let preferred = candidates
            .iter()
            .find(|(_, l)| dst_hint < 0 || l.dst == (dst_hint > 0))
            .or(candidates.first());
        let (standard, summer) = self.rules.names();
        let hinted = match dst_hint {
            h if h > 0 => summer,
            0 => Some(standard),
            _ => None,
        };
        match (preferred, hinted) {
            (Some((t, l)), Some(h)) if dst_hint >= 0 && l.dst != h.dst => *t + l.offset - h.offset,
            (Some((t, _)), _) => *t,
            (None, _) => wall - self.rules.local(wall - SECONDS_PER_DAY).offset,
        }
    }
}

pub fn reset() {
    let _ = current();
}

pub(crate) fn is_quiet() -> bool {
    CURRENT.is_free() && NAMES.is_free()
}
