use crate::{Result, check, ffi};

pub const UNLIMITED: u64 = i64::MAX as u64;

#[derive(Clone, Copy)]
pub struct Limit {
    pub current: u64,
    pub maximum: u64,
}

pub fn limit(resource: i32) -> Result<Limit> {
    let mut raw = ffi::Rlimit::default();
    check(unsafe { ffi::getrlimit(resource, &mut raw) })?;
    Ok(Limit {
        current: raw.current,
        maximum: raw.maximum,
    })
}

pub fn set_limit(resource: i32, limit: Limit) -> Result<()> {
    let raw = ffi::Rlimit {
        current: limit.current,
        maximum: limit.maximum,
    };
    check(unsafe { ffi::setrlimit(resource, &raw) }).map(drop)
}

pub struct Times {
    pub user: u64,
    pub system: u64,
    pub children_user: u64,
    pub children_system: u64,
    pub ticks_per_second: u64,
}

pub fn times() -> Times {
    let mut raw = ffi::Tms::default();
    unsafe { ffi::times(&mut raw) };
    let ticks = |t: i64| u64::try_from(t).unwrap_or(0);
    Times {
        user: ticks(raw.user),
        system: ticks(raw.system),
        children_user: ticks(raw.children_user),
        children_system: ticks(raw.children_system),
        ticks_per_second: ffi::CLK_TCK,
    }
}
