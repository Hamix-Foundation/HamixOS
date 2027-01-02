use core::ffi::{c_int, c_void};
use core::slice;

use hxproto::setup;
use hxproto::transport::Bulk;
use hxrt::ipc::Endpoint;

use crate::errno::{EBUSY, EFAULT, EINVAL, EIO, ENODEV, EPERM, EROFS, Errno};

const BLOCK: usize = 4096;

#[repr(C)]
pub struct SetupTarget {
    pub blocks: u64,
    pub read_only: c_int,
    pub is_medium: c_int,
}

impl From<setup::Error> for Errno {
    fn from(e: setup::Error) -> Self {
        Self(match e {
            setup::Error::NotFound => ENODEV,
            setup::Error::Busy => EBUSY,
            setup::Error::ReadOnly => EROFS,
            setup::Error::Invalid => EINVAL,
            setup::Error::NotPermitted => EPERM,
            _ => EIO,
        })
    }
}

fn connect() -> Result<setup::Client, Errno> {
    let service = hxrt::lookup(setup::SERVICE).ok_or(Errno(ENODEV))?;
    setup::Client::connect(Endpoint(service)).map_err(|_| Errno(EIO))
}

fn window(client: &setup::Client) -> Result<Bulk, Errno> {
    Bulk::receive_shared(|index| client.window_page(index)).map_err(Errno::from)
}

fn number(disk: c_int) -> Result<u32, Errno> {
    u32::try_from(disk).map_err(|_| Errno(ENODEV))
}

fn answer(result: Result<i64, Errno>) -> i64 {
    result.unwrap_or_else(|e| {
        crate::errno::set(e);
        -1
    })
}

fn blocks(bytes: usize) -> Result<u32, Errno> {
    let count = u32::try_from(bytes / BLOCK).map_err(|_| Errno(EINVAL))?;
    (bytes.is_multiple_of(BLOCK) && count > 0)
        .then_some(count)
        .ok_or(Errno(EINVAL))
}

fn read(disk: c_int, out: &mut [u8], first: u64) -> Result<i64, Errno> {
    let client = connect()?;
    let window = window(&client)?;
    let count = out.len().min(window.bytes().len());
    client.read(number(disk)?, first, blocks(count)?)?;
    out[..count].copy_from_slice(&window.bytes()[..count]);
    Ok(count as i64)
}

fn write(disk: c_int, data: &[u8], first: u64) -> Result<i64, Errno> {
    let client = connect()?;
    let mut window = window(&client)?;
    let count = data.len().min(window.bytes().len());
    window.bytes_mut()[..count].copy_from_slice(&data[..count]);
    client.write(number(disk)?, first, blocks(count)?)?;
    Ok(count as i64)
}

#[unsafe(no_mangle)]
pub extern "C" fn hxsetup_disks() -> c_int {
    answer(connect().and_then(|client| Ok(client.disks()?.into()))) as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxsetup_target(disk: c_int, out: *mut SetupTarget) -> c_int {
    let found = connect().and_then(|client| Ok(client.target(number(disk)?)?));
    let result = found.and_then(|target| {
        let out = unsafe { out.as_mut() }.ok_or(Errno(EFAULT))?;
        *out = SetupTarget {
            blocks: target.blocks,
            read_only: target.read_only.into(),
            is_medium: target.is_medium.into(),
        };
        Ok(0)
    });
    answer(result) as c_int
}

#[unsafe(no_mangle)]
pub extern "C" fn hxsetup_claim(disk: c_int) -> c_int {
    let claimed = connect().and_then(|client| Ok(client.claim(number(disk)?)?));
    answer(claimed.map(|()| 0)) as c_int
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxsetup_read(disk: c_int, out: *mut c_void, size: usize, first: u64) -> isize {
    if out.is_null() {
        return answer(Err(Errno(EFAULT))) as isize;
    }
    let out = unsafe { slice::from_raw_parts_mut(out.cast(), size) };
    answer(read(disk, out, first)) as isize
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxsetup_write(disk: c_int, data: *const c_void, size: usize, first: u64) -> isize {
    if data.is_null() {
        return answer(Err(Errno(EFAULT))) as isize;
    }
    let data = unsafe { slice::from_raw_parts(data.cast(), size) };
    answer(write(disk, data, first)) as isize
}

#[unsafe(no_mangle)]
pub extern "C" fn hxsetup_flush(disk: c_int) -> c_int {
    let flushed = connect().and_then(|client| Ok(client.flush(number(disk)?)?));
    answer(flushed.map(|()| 0)) as c_int
}
