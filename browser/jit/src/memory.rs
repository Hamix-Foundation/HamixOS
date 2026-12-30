use std::ffi::{c_char, c_int, c_long, c_uint, c_void};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};

use hxweb_js::Value;

pub const SIZE: usize = 8 << 20;
const ALIGNMENT: usize = 64;
const ALLOW_SEALING: c_uint = 2;
const READ: c_int = 1;
const WRITE: c_int = 2;
const EXECUTE: c_int = 4;
const SHARED: c_int = 1;
const ADD_SEALS: c_int = 1033;
const SEAL_SEALS: c_int = 1;
const SEAL_SHRINK: c_int = 2;
const SEAL_GROW: c_int = 4;
const SEAL_FUTURE_WRITE: c_int = 16;
const FAILED: *mut c_void = !0 as *mut c_void;

unsafe extern "C" {
    fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
    fn mmap(
        at: *mut c_void,
        length: usize,
        protection: c_int,
        flags: c_int,
        file: c_int,
        offset: c_long,
    ) -> *mut c_void;
    fn fcntl(file: c_int, command: c_int, ...) -> c_int;
}

pub fn shared_file() -> io::Result<File> {
    let file = unsafe { memfd_create(c"hxweb-jit".as_ptr(), ALLOW_SEALING) };
    if file < 0 {
        return Err(io::Error::last_os_error());
    }
    let file = unsafe { File::from_raw_fd(file) };
    file.set_len(SIZE as u64)?;
    Ok(file)
}

pub fn inherited(file: RawFd) -> File {
    unsafe { File::from_raw_fd(file) }
}

fn map(file: &File, protection: c_int) -> io::Result<*mut u8> {
    let at = unsafe { mmap(std::ptr::null_mut(), SIZE, protection, SHARED, file.as_raw_fd(), 0) };
    match at == FAILED {
        true => Err(io::Error::last_os_error()),
        false => Ok(at.cast()),
    }
}

pub struct Writer {
    base: *mut u8,
    used: usize,
}

unsafe impl Send for Writer {}

impl Writer {
    pub fn sealing(file: &File) -> io::Result<Self> {
        let base = map(file, READ | WRITE)?;
        let seals = SEAL_SEALS | SEAL_SHRINK | SEAL_GROW | SEAL_FUTURE_WRITE;
        if unsafe { fcntl(file.as_raw_fd(), ADD_SEALS, seals) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { base, used: 0 })
    }

    pub fn append(&mut self, code: &[u8]) -> Option<usize> {
        let at = self.used;
        let end = at.checked_add(code.len()).filter(|&end| end <= SIZE)?;
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), self.base.add(at), code.len()) };
        self.used = end.next_multiple_of(ALIGNMENT);
        Some(at)
    }
}

#[derive(Clone, Copy)]
pub struct Runnable {
    base: *const u8,
}

unsafe impl Send for Runnable {}
unsafe impl Sync for Runnable {}

type Entry = unsafe extern "sysv64" fn(*mut Value, *mut Value, *mut u32, *const f64) -> u64;

pub struct Extent {
    pub offset: usize,
    pub locals: usize,
    pub depth: usize,
}

impl Runnable {
    pub fn new(file: &File) -> io::Result<Self> {
        Ok(Self {
            base: map(file, READ | EXECUTE)?,
        })
    }

    pub fn call(
        &self,
        extent: &Extent,
        constants: &[f64],
        frame: &mut [Value],
        operands: usize,
        budget: &mut u32,
    ) -> u64 {
        assert!(extent.offset < SIZE);
        assert!(extent.locals <= frame.len());
        assert!(operands.checked_add(extent.depth).is_some_and(|end| end <= frame.len()));
        let frame = frame.as_mut_ptr();
        unsafe {
            let entry = std::mem::transmute::<*const u8, Entry>(self.base.add(extent.offset));
            entry(frame, frame.add(operands), budget, constants.as_ptr())
        }
    }
}
