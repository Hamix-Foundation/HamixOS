use std::ffi::c_int;

use crate::{EIO, Errno, Result, check, ffi};

pub const BLOCK: usize = 4096;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Target {
    pub blocks: u64,
    pub read_only: c_int,
    pub is_medium: c_int,
}

fn counted(answer: isize) -> Result<usize> {
    match usize::try_from(answer) {
        Ok(0) => Err(EIO),
        Ok(count) => Ok(count),
        Err(_) => Err(Errno::last()),
    }
}

pub fn disks() -> Result<c_int> {
    check(unsafe { ffi::hxsetup_disks() })
}

pub fn target(disk: c_int) -> Result<Target> {
    let mut target = Target::default();
    check(unsafe { ffi::hxsetup_target(disk, &raw mut target) }).map(|_| target)
}

pub fn claim(disk: c_int) -> Result<()> {
    check(unsafe { ffi::hxsetup_claim(disk) }).map(drop)
}

pub fn read(disk: c_int, mut first: u64, mut out: &mut [u8]) -> Result<()> {
    while !out.is_empty() {
        let count = counted(unsafe { ffi::hxsetup_read(disk, out.as_mut_ptr().cast(), out.len(), first) })?;
        first += (count / BLOCK) as u64;
        out = &mut out[count..];
    }
    Ok(())
}

pub fn write(disk: c_int, mut first: u64, mut data: &[u8]) -> Result<()> {
    while !data.is_empty() {
        let count = counted(unsafe { ffi::hxsetup_write(disk, data.as_ptr().cast(), data.len(), first) })?;
        first += (count / BLOCK) as u64;
        data = &data[count..];
    }
    Ok(())
}

pub fn flush(disk: c_int) -> Result<()> {
    check(unsafe { ffi::hxsetup_flush(disk) }).map(drop)
}
