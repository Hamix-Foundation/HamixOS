use std::ffi::c_int;

use crate::{EIO, Errno, Result, check, ffi};

#[derive(Clone, Copy)]
pub enum Part {
    Menu = 0,
    Kernel = 1,
    Initrd = 2,
}

fn letter(answer: c_int) -> Result<char> {
    let value = check(answer)?;
    u8::try_from(value).map(char::from).map_err(|_| EIO)
}

fn counted(answer: isize) -> Result<usize> {
    usize::try_from(answer).map_err(|_| Errno::last())
}

pub fn active() -> Result<char> {
    letter(unsafe { ffi::hxslot_active() })
}

pub fn switch() -> Result<char> {
    letter(unsafe { ffi::hxslot_switch() })
}

pub fn capacity(part: Part) -> Result<u64> {
    u64::try_from(unsafe { ffi::hxslot_capacity(part as c_int) }).map_err(|_| Errno::last())
}

pub fn read_active(part: Part, out: &mut [u8]) -> Result<()> {
    let mut done = 0;
    while done < out.len() {
        let rest = &mut out[done..];
        match counted(unsafe { ffi::hxslot_read(part as c_int, rest.as_mut_ptr().cast(), rest.len(), done as i64) })? {
            0 => return Err(EIO),
            count => done += count,
        }
    }
    Ok(())
}

pub fn write_spare(part: Part, data: &[u8]) -> Result<()> {
    let mut done = 0;
    while done < data.len() {
        let rest = &data[done..];
        match counted(unsafe { ffi::hxslot_write(part as c_int, rest.as_ptr().cast(), rest.len(), done as i64) })? {
            0 => return Err(EIO),
            count => done += count,
        }
    }
    check(unsafe { ffi::hxslot_finish(part as c_int, data.len() as i64) }).map(drop)
}
