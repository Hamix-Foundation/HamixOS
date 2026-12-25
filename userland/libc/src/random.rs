use core::ffi::{c_int, c_uint, c_void};

use crate::errno::{self, EFAULT, EINVAL, Errno};

pub const GETENTROPY_MAX: usize = 256;
pub const GRND_NONBLOCK: c_uint = 0x1;
pub const GRND_RANDOM: c_uint = 0x2;
pub const GRND_INSECURE: c_uint = 0x4;
const GRND_FLAGS: c_uint = GRND_NONBLOCK | GRND_RANDOM | GRND_INSECURE;

fn bytes<'a>(buf: *mut c_void, len: usize) -> &'a mut [u8] {
    match len {
        0 => &mut [],
        _ => unsafe { core::slice::from_raw_parts_mut(buf.cast::<u8>(), len) },
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn arc4random() -> u32 {
    hxrt::random::u64() as u32
}

#[unsafe(no_mangle)]
pub extern "C" fn arc4random_uniform(bound: u32) -> u32 {
    match bound {
        0 => 0,
        b => hxrt::random::below(u64::from(b)) as u32,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn arc4random_buf(buf: *mut c_void, len: usize) {
    if !buf.is_null() {
        hxrt::random::fill(bytes(buf, len));
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getentropy(buf: *mut c_void, len: usize) -> c_int {
    let checked = match (buf.is_null() && len != 0, len > GETENTROPY_MAX) {
        (true, _) => Err(Errno(EFAULT)),
        (_, true) => Err(Errno(EINVAL)),
        _ => {
            hxrt::random::fill(bytes(buf, len));
            Ok(0)
        }
    };
    errno::status(checked)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getrandom(buf: *mut c_void, len: usize, flags: c_uint) -> isize {
    let filled = match (buf.is_null() && len != 0, flags & !GRND_FLAGS != 0) {
        (true, _) => Err(Errno(EFAULT)),
        (_, true) => Err(Errno(EINVAL)),
        _ => {
            let len = len.min(isize::MAX as usize);
            hxrt::random::fill(bytes(buf, len));
            Ok(len as isize)
        }
    };
    errno::size(filled)
}
