use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char};

use hxrt::time::SECONDS_PER_DAY;
use hxzone::{Local, NAME_BYTES, Rules, Tzif, parse_posix, parse_tzif};

use crate::spin::Spin;

const ZONEINFO: &[u8] = b"/usr/share/zoneinfo/";
const LOCALTIME: &CStr = c"/etc/localtime";
const MAX_TZIF_BYTES: usize = 1 << 20;

pub struct Zone {
    source: Option<Vec<u8>>,
    rules: Rules,
}

fn read_tzif(path: &[u8]) -> Option<Tzif> {
    let mut name = path.to_vec();
    name.push(0);
    let name = CStr::from_bytes_with_nul(&name).ok()?;
    parse_tzif(&crate::accounts::read_regular(name, MAX_TZIF_BYTES)?)
}

fn climbs(path: &[u8]) -> bool {
    path.windows(2).any(|w| w == b"..")
}

fn may_read(path: &[u8]) -> bool {
    crate::cred::issetugid() == 0 || path.starts_with(ZONEINFO) && !climbs(path)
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
        b'/' if !may_read(text) => return load(None),
        b'/' => text.to_vec(),
        _ if climbs(text) => return Rules::Fixed(Local::UTC),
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
