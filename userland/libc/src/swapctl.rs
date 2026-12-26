use core::ffi::c_int;

use hxproto::swap;
use hxrt::ipc::Endpoint;

use crate::errno::{self, EBUSY, EFAULT, EIO, ENODEV, ENOSPC, EPERM, Errno};

#[repr(C)]
pub struct SwapUsage {
    held: u64,
    memory_used: u64,
    memory_limit: u64,
    disk_used: u64,
    disk_limit: u64,
}

impl From<swap::Error> for Errno {
    fn from(e: swap::Error) -> Self {
        Self(match e {
            swap::Error::Exists => EBUSY,
            swap::Error::NoRoom | swap::Error::Full => ENOSPC,
            swap::Error::NoDisk => ENODEV,
            swap::Error::NotPermitted => EPERM,
            _ => EIO,
        })
    }
}

fn connect() -> Result<swap::Client, Errno> {
    let service = hxrt::lookup(swap::SERVICE).ok_or(Errno(ENODEV))?;
    swap::Client::connect(Endpoint(service)).map_err(|_| Errno(EIO))
}

fn usage() -> Result<SwapUsage, Errno> {
    let usage = connect()?.usage()?;
    Ok(SwapUsage {
        held: usage.held_bytes,
        memory_used: usage.memory_bytes,
        memory_limit: usage.memory_limit,
        disk_used: usage.disk_used,
        disk_limit: usage.disk_limit,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxswap_usage(out: *mut SwapUsage) -> c_int {
    let Some(out) = (unsafe { out.as_mut() }) else {
        return errno::status(Err(Errno(EFAULT)));
    };
    errno::status(usage().map(|usage| {
        *out = usage;
        0
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn hxswap_create(mebibytes: u64) -> c_int {
    let created = connect().and_then(|client| client.create(mebibytes).map_err(Errno::from));
    errno::status(created.map(|()| 0))
}

#[unsafe(no_mangle)]
pub extern "C" fn hxswap_room() -> i64 {
    let room = connect().and_then(|client| client.room().map_err(Errno::from));
    room.map_or_else(
        |e| {
            errno::set(e);
            -1
        },
        |mebibytes| i64::try_from(mebibytes).unwrap_or(i64::MAX),
    )
}
