use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr::null;

use crate::{EINVAL, ENOENT};

const DIRECTORY: &str = "lib/firmware/";

#[repr(C)]
pub struct Firmware {
    size: usize,
    data: *const u8,
    capacity: usize,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn request_firmware(out: *mut *const Firmware, name: *const c_char, _: *mut c_void) -> c_int {
    unsafe { out.write(null()) };
    let Ok(name) = unsafe { CStr::from_ptr(name) }.to_str() else {
        return -EINVAL;
    };
    let path = String::from(DIRECTORY) + name;
    let Some(bytes) = hxdriver::firmware::stored(&path) else {
        hxrt::println!("hxlkpi: /{path} is not in this image");
        return -ENOENT;
    };
    let mut bytes = core::mem::ManuallyDrop::new(bytes);
    let firmware = Box::new(Firmware {
        size: bytes.len(),
        data: bytes.as_mut_ptr(),
        capacity: bytes.capacity(),
    });
    unsafe { out.write(Box::into_raw(firmware)) };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn release_firmware(firmware: *const Firmware) {
    if firmware.is_null() {
        return;
    }
    let firmware = unsafe { Box::from_raw(firmware.cast_mut()) };
    drop(unsafe { Vec::from_raw_parts(firmware.data.cast_mut(), firmware.size, firmware.capacity) });
}
