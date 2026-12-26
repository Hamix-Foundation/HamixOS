use crate::{Errno, Result, check, ffi};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Usage {
    pub held: u64,
    pub memory_used: u64,
    pub memory_limit: u64,
    pub disk_used: u64,
    pub disk_limit: u64,
}

pub fn usage() -> Result<Usage> {
    let mut usage = Usage::default();
    check(unsafe { ffi::hxswap_usage(&raw mut usage) }).map(|_| usage)
}

pub fn create(mebibytes: u64) -> Result<()> {
    check(unsafe { ffi::hxswap_create(mebibytes) }).map(drop)
}

pub fn room() -> Result<u64> {
    u64::try_from(unsafe { ffi::hxswap_room() }).map_err(|_| Errno::last())
}
