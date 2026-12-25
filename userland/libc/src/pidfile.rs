use core::ffi::{c_char, c_int};
use core::ptr;

use alloc::boxed::Box;
use alloc::ffi::CString;
use alloc::format;
use alloc::vec::Vec;

use crate::accounts::read_file;
use crate::errno::{self, EAGAIN, EDOOFUS, EEXIST, EINVAL, EWOULDBLOCK, Errno};
use crate::fcntl::{AT_FDCWD, O_CLOEXEC, O_CREAT, O_NONBLOCK, O_TRUNC, O_WRONLY, open_at};
use crate::filelock::{LOCK_EX, LOCK_NB, flock};
use crate::path::c_bytes;
use crate::unistd::{close, ftruncate, getpid, pwrite, unlink};

const RUN_DIRECTORY: &str = "/var/run/";

fn open_locked(dirfd: c_int, path: *const c_char, flags: c_int, mode: u32) -> Result<c_int, Errno> {
    let operation = match flags & O_NONBLOCK {
        0 => LOCK_EX,
        _ => LOCK_EX | LOCK_NB,
    };
    loop {
        let fd = open_at(dirfd, path, flags & !O_TRUNC, mode)?;
        if flock(fd, operation) != 0 {
            let failure = Errno(errno::get());
            close(fd);
            return Err(failure);
        }
        let held = crate::stat::of_fd(fd)?;
        match crate::stat::of_path(dirfd, path) {
            Ok(named) if (named.device, named.inode) == (held.device, held.inode) => {
                if flags & O_TRUNC != 0 {
                    ftruncate(fd, 0);
                }
                return Ok(fd);
            }
            _ => {
                close(fd);
            }
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn flopen(path: *const c_char, flags: c_int, mut args: ...) -> c_int {
    let mode = if flags & O_CREAT != 0 {
        unsafe { args.next_arg::<u32>() }
    } else {
        0
    };
    errno::status(open_locked(AT_FDCWD, path, flags, mode))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn flopenat(dirfd: c_int, path: *const c_char, flags: c_int, mut args: ...) -> c_int {
    let mode = if flags & O_CREAT != 0 {
        unsafe { args.next_arg::<u32>() }
    } else {
        0
    };
    errno::status(open_locked(dirfd, path, flags, mode))
}

pub struct PidFile {
    fd: c_int,
    path: CString,
}

fn default_path() -> Vec<u8> {
    let name = unsafe { core::ffi::CStr::from_ptr(crate::program::getprogname()) };
    [RUN_DIRECTORY.as_bytes(), name.to_bytes(), b".pid"].concat()
}

fn recorded_pid(path: &CString) -> Option<c_int> {
    let text = read_file(path).ok()?;
    core::str::from_utf8(&text).ok()?.trim_ascii().parse().ok()
}

fn open(path: *const c_char, mode: u32, other: *mut c_int) -> Result<*mut PidFile, Errno> {
    let path = match path.is_null() {
        true => default_path(),
        false => c_bytes(path)?.to_vec(),
    };
    let path = CString::new(path).map_err(|_| Errno(EINVAL))?;
    let flags = O_WRONLY | O_CREAT | O_TRUNC | O_NONBLOCK | O_CLOEXEC;
    match open_locked(AT_FDCWD, path.as_ptr(), flags, mode) {
        Ok(fd) => Ok(Box::into_raw(Box::new(PidFile { fd, path }))),
        Err(Errno(EWOULDBLOCK)) if !other.is_null() => {
            let pid = recorded_pid(&path).ok_or(Errno(EAGAIN))?;
            unsafe { other.write(pid) };
            Err(Errno(EEXIST))
        }
        Err(Errno(EWOULDBLOCK)) => Err(Errno(EEXIST)),
        Err(e) => Err(e),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pidfile_open(path: *const c_char, mode: u16, other: *mut c_int) -> *mut PidFile {
    open(path, mode.into(), other).unwrap_or_else(|e| {
        errno::set(e);
        ptr::null_mut()
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pidfile_write(file: *mut PidFile) -> c_int {
    let Some(file) = (unsafe { file.as_ref() }) else {
        return errno::status(Err(Errno(EDOOFUS)));
    };
    let text = format!("{}", getpid());
    if ftruncate(file.fd, 0) != 0 {
        return -1;
    }
    match unsafe { pwrite(file.fd, text.as_ptr().cast(), text.len(), 0) } {
        n if n == text.len() as isize => 0,
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pidfile_fileno(file: *const PidFile) -> c_int {
    errno::status(unsafe { file.as_ref() }.map(|f| f.fd).ok_or(Errno(EDOOFUS)))
}

unsafe fn finish(file: *mut PidFile, remove: bool) -> c_int {
    if file.is_null() {
        return errno::status(Err(Errno(EDOOFUS)));
    }
    let file = unsafe { Box::from_raw(file) };
    let removed = if remove {
        unsafe { unlink(file.path.as_ptr()) }
    } else {
        0
    };
    match close(file.fd) {
        0 => removed,
        failed => failed,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pidfile_close(file: *mut PidFile) -> c_int {
    unsafe { finish(file, false) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pidfile_remove(file: *mut PidFile) -> c_int {
    unsafe { finish(file, true) }
}
