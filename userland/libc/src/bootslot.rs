use core::ffi::{c_int, c_void};
use core::slice;

use hxproto::transport::Bulk;
use hxproto::{Bytes, slot};
use hxrt::ipc::Endpoint;

use crate::errno::{EFAULT, EFBIG, EINVAL, EIO, ENODEV, EPERM, Errno};

impl From<slot::Error> for Errno {
    fn from(e: slot::Error) -> Self {
        Self(match e {
            slot::Error::Absent => ENODEV,
            slot::Error::TooLarge => EFBIG,
            slot::Error::NotWritten | slot::Error::Invalid => EINVAL,
            slot::Error::NotPermitted => EPERM,
            _ => EIO,
        })
    }
}

fn connect() -> Result<slot::Client, Errno> {
    let service = hxrt::lookup(slot::SERVICE).ok_or(Errno(ENODEV))?;
    slot::Client::connect(Endpoint(service)).map_err(|_| Errno(EIO))
}

fn window(client: &slot::Client) -> Result<Bulk, Errno> {
    Bulk::receive_shared(|index| client.window_page(index)).map_err(Errno::from)
}

fn part(number: c_int) -> Result<u8, Errno> {
    u8::try_from(number).map_err(|_| Errno(EINVAL))
}

fn position(offset: i64) -> Result<u64, Errno> {
    u64::try_from(offset).map_err(|_| Errno(EINVAL))
}

fn answer<T: TryFrom<i64>>(result: Result<i64, Errno>, failed: T) -> T {
    let value = result.and_then(|value| T::try_from(value).map_err(|_| Errno(EINVAL)));
    value.unwrap_or_else(|e| {
        crate::errno::set(e);
        failed
    })
}

fn letter(bytes: &[u8]) -> Result<i64, Errno> {
    bytes.first().map(|&letter| letter.into()).ok_or(Errno(EIO))
}

fn active() -> Result<i64, Errno> {
    letter(connect()?.active()?.as_slice())
}

fn switch() -> Result<i64, Errno> {
    letter(connect()?.switch()?.as_slice())
}

fn capacity(number: c_int) -> Result<i64, Errno> {
    let bytes = connect()?.capacity(part(number)?)?;
    i64::try_from(bytes).map_err(|_| Errno(EFBIG))
}

fn read(number: c_int, out: &mut [u8], offset: i64) -> Result<i64, Errno> {
    let client = connect()?;
    let mut window = window(&client)?;
    let count = out.len().min(window.bytes_mut().len());
    client.read_active(part(number)?, position(offset)?, count as u32)?;
    out[..count].copy_from_slice(&window.bytes()[..count]);
    Ok(count as i64)
}

fn write(number: c_int, data: &[u8], offset: i64) -> Result<i64, Errno> {
    let client = connect()?;
    let mut window = window(&client)?;
    let count = data.len().min(window.bytes_mut().len());
    window.bytes_mut()[..count].copy_from_slice(&data[..count]);
    client.write_spare(part(number)?, position(offset)?, count as u32)?;
    Ok(count as i64)
}

fn finish(number: c_int, length: i64) -> Result<i64, Errno> {
    connect()?.finish_spare(part(number)?, position(length)?)?;
    Ok(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn hxslot_active() -> c_int {
    answer(active(), -1)
}

#[unsafe(no_mangle)]
pub extern "C" fn hxslot_switch() -> c_int {
    answer(switch(), -1)
}

#[unsafe(no_mangle)]
pub extern "C" fn hxslot_capacity(number: c_int) -> i64 {
    answer(capacity(number), -1)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxslot_read(number: c_int, out: *mut c_void, size: usize, offset: i64) -> isize {
    if out.is_null() {
        return answer(Err(Errno(EFAULT)), -1);
    }
    let out = unsafe { slice::from_raw_parts_mut(out.cast(), size) };
    answer(read(number, out, offset), -1)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxslot_write(number: c_int, data: *const c_void, size: usize, offset: i64) -> isize {
    if data.is_null() {
        return answer(Err(Errno(EFAULT)), -1);
    }
    let data = unsafe { slice::from_raw_parts(data.cast(), size) };
    answer(write(number, data, offset), -1)
}

#[unsafe(no_mangle)]
pub extern "C" fn hxslot_finish(number: c_int, length: i64) -> c_int {
    answer(finish(number, length), -1)
}

fn read_lock(keyhole: c_int, out: &mut [u8]) -> Result<i64, Errno> {
    let Some(lock) = connect()?.disk_lock(part(keyhole)?)? else {
        return Ok(0);
    };
    let lock = lock.as_slice();
    out.get_mut(..lock.len()).ok_or(Errno(EFBIG))?.copy_from_slice(lock);
    Ok(lock.len() as i64)
}

fn write_lock(keyhole: c_int, lock: &[u8]) -> Result<i64, Errno> {
    let lock = Bytes::from_slice(lock).ok_or(Errno(EFBIG))?;
    connect()?.set_disk_lock(part(keyhole)?, lock)?;
    Ok(0)
}

fn forget_lock() -> Result<i64, Errno> {
    connect()?.forget_recovery_lock()?;
    Ok(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxslot_lock_read(keyhole: c_int, out: *mut c_void, size: usize) -> isize {
    if out.is_null() {
        return answer(Err(Errno(EFAULT)), -1);
    }
    let out = unsafe { slice::from_raw_parts_mut(out.cast(), size) };
    answer(read_lock(keyhole, out), -1)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn hxslot_lock_write(keyhole: c_int, lock: *const c_void, size: usize) -> c_int {
    if lock.is_null() {
        return answer(Err(Errno(EFAULT)), -1);
    }
    let lock = unsafe { slice::from_raw_parts(lock.cast(), size) };
    answer(write_lock(keyhole, lock), -1)
}

#[unsafe(no_mangle)]
pub extern "C" fn hxslot_lock_forget() -> c_int {
    answer(forget_lock(), -1)
}
