use core::ptr::{null, null_mut};

use crate::efi::*;
use crate::fs::{Volume, wide_path};
use crate::uefi::{self, Error};

const NODE_END: u8 = 0x7f;
const NODE_END_ENTIRE: u8 = 0xff;
const NODE_MEDIA: u8 = 0x04;
const NODE_FILE_PATH: u8 = 0x04;
const PATH_BYTES: usize = 4096;
const OPTIONS_MAX: usize = 1024;

fn prefix_len(path: *const u8) -> Result<usize, Error> {
    let mut off = 0;
    loop {
        if off + 4 > PATH_BYTES {
            return Err(Error::Kernel("device path of the boot volume is too long"));
        }
        let node = unsafe { core::slice::from_raw_parts(path.add(off), 4) };
        if node[0] == NODE_END {
            return Ok(off);
        }
        let len = u16::from_le_bytes([node[2], node[3]]) as usize;
        if len < 4 {
            return Err(Error::Kernel("malformed device path of the boot volume"));
        }
        off += len;
    }
}

fn file_device_path(volume: &Volume, path: &str, buf: &mut [u8; PATH_BYTES]) -> Result<(), Error> {
    let device: *const u8 = uefi::protocol::<u8>(volume.device(), &DEVICE_PATH)?;
    let prefix = prefix_len(device)?;
    let (wide, n) = wide_path(path)?;
    let node_len = 4 + 2 * (n + 1);
    if prefix + node_len + 4 > PATH_BYTES || node_len > u16::MAX as usize {
        return Err(Error::Kernel("device path too long"));
    }
    buf[..prefix].copy_from_slice(unsafe { core::slice::from_raw_parts(device, prefix) });
    let mut off = prefix;
    buf[off..off + 4].copy_from_slice(&[NODE_MEDIA, NODE_FILE_PATH, node_len as u8, (node_len >> 8) as u8]);
    off += 4;
    for &u in wide[..=n].iter() {
        buf[off..off + 2].copy_from_slice(&u.to_le_bytes());
        off += 2;
    }
    buf[off..off + 4].copy_from_slice(&[NODE_END, NODE_END_ENTIRE, 4, 0]);
    Ok(())
}

pub fn start(volume: &Volume, path: &str, args: &str) -> Result<Status, Error> {
    let mut device_path = [0u8; PATH_BYTES];
    file_device_path(volume, path, &mut device_path)?;
    let mut image: Handle = null_mut();
    let status =
        unsafe { (uefi::boot().load_image)(false, uefi::image(), device_path.as_ptr(), null(), 0, &mut image) };
    if status != SUCCESS {
        if !image.is_null() {
            unsafe { (uefi::boot().unload_image)(image) };
        }
        crate::println!("hxboot: cannot load {path}");
        return Err(Error::Firmware("LoadImage", status));
    }
    let mut options = [0u16; OPTIONS_MAX];
    let mut n = 0;
    for u in args.encode_utf16() {
        if n + 1 >= OPTIONS_MAX {
            unsafe { (uefi::boot().unload_image)(image) };
            return Err(Error::Kernel("command line too long"));
        }
        options[n] = u;
        n += 1;
    }
    match uefi::protocol::<LoadedImage>(image, &LOADED_IMAGE) {
        Ok(loaded) => unsafe {
            (*loaded).load_options = options.as_mut_ptr().cast();
            (*loaded).load_options_size = ((n + 1) * 2) as u32;
        },
        Err(e) => {
            unsafe { (uefi::boot().unload_image)(image) };
            return Err(e);
        }
    }
    crate::println!("hxboot: starting {path}");
    let status = unsafe { (uefi::boot().start_image)(image, null_mut(), null_mut()) };
    Ok(status)
}
