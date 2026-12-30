use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::ptr::NonNull;

const PROT_READ: c_int = 1;
const PROT_WRITE: c_int = 2;
const MAP_SHARED: c_int = 1;
const CLOSE_ON_EXEC: c_uint = 1;
const FILE_NAME: &CStr = c"nook-browser";
const PIXEL: usize = size_of::<u32>();

unsafe extern "C" {
    fn mmap(at: *mut c_void, length: usize, access: c_int, flags: c_int, file: c_int, offset: i64) -> *mut c_void;
    fn munmap(at: *mut c_void, length: usize) -> c_int;
    fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
}

pub fn shared_file(length: usize) -> io::Result<File> {
    let raw = unsafe { memfd_create(FILE_NAME.as_ptr(), CLOSE_ON_EXEC) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    let file = unsafe { File::from_raw_fd(raw) };
    file.set_len(length as u64)?;
    Ok(file)
}

pub struct Mapping {
    start: NonNull<u32>,
    pixels: usize,
}

impl Mapping {
    pub fn new(file: &File, pixels: usize) -> io::Result<Self> {
        let length = pixels * PIXEL;
        if length == 0 || file.metadata()?.len() < length as u64 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let access = PROT_READ | PROT_WRITE;
        let start = unsafe { mmap(std::ptr::null_mut(), length, access, MAP_SHARED, file.as_raw_fd(), 0) };
        match NonNull::new(start.cast()).filter(|_| start.addr() != usize::MAX) {
            Some(start) => Ok(Self { start, pixels }),
            None => Err(io::Error::last_os_error()),
        }
    }

    pub const fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.start.as_ptr(), self.pixels) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe { munmap(self.start.as_ptr().cast(), self.pixels * PIXEL) };
    }
}
