use std::ffi::c_int;

use crate::{EINTR, Errno, Result, c_string, check, check_size, ffi, retrying};

pub type Fd = c_int;

pub const STDIN: Fd = 0;
pub const STDOUT: Fd = 1;
pub const STDERR: Fd = 2;

pub const O_RDONLY: c_int = 0x0;
pub const O_WRONLY: c_int = 0x1;
pub const O_RDWR: c_int = 0x2;
pub const O_APPEND: c_int = 0x8;
pub const O_CREAT: c_int = 0x200;
pub const O_TRUNC: c_int = 0x400;
pub const O_EXCL: c_int = 0x800;
pub const O_CLOEXEC: c_int = 0x100000;

const F_GETFD: c_int = 1;
const F_SETFD: c_int = 2;
const F_DUPFD_CLOEXEC: c_int = 17;
const FD_CLOEXEC: c_int = 1;
const SEEK_SET: c_int = 0;
const SEEK_CUR: c_int = 1;

pub const R_OK: c_int = 4;
pub const W_OK: c_int = 2;
pub const X_OK: c_int = 1;
pub const F_OK: c_int = 0;

pub fn read(fd: Fd, buf: &mut [u8]) -> Result<usize> {
    loop {
        match check_size(unsafe { ffi::read(fd, buf.as_mut_ptr().cast(), buf.len()) }) {
            Err(EINTR) => continue,
            other => return other,
        }
    }
}

pub fn write_all(fd: Fd, mut data: &[u8]) -> Result<()> {
    while !data.is_empty() {
        match check_size(unsafe { ffi::write(fd, data.as_ptr().cast(), data.len()) }) {
            Ok(n) => data = &data[n..],
            Err(EINTR) => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub fn close(fd: Fd) {
    unsafe { ffi::close(fd) };
}

pub fn duplicate(fd: Fd, lowest: Fd) -> Result<Fd> {
    check(unsafe { ffi::fcntl(fd, F_DUPFD_CLOEXEC, lowest) })
}

pub fn duplicate_onto(from: Fd, to: Fd) -> Result<()> {
    retrying(|| unsafe { ffi::dup2(from, to) }).map(drop)
}

pub fn is_open(fd: Fd) -> bool {
    unsafe { ffi::fcntl(fd, F_GETFD) != -1 }
}

pub fn set_close_on_exec(fd: Fd, on: bool) -> Result<()> {
    let flags = check(unsafe { ffi::fcntl(fd, F_GETFD) })?;
    let wanted = if on { flags | FD_CLOEXEC } else { flags & !FD_CLOEXEC };
    check(unsafe { ffi::fcntl(fd, F_SETFD, wanted) }).map(drop)
}

const LOCK_EX: c_int = 2;
const LOCK_NB: c_int = 4;

pub fn try_lock_exclusive(fd: Fd) -> Result<()> {
    check(unsafe { ffi::flock(fd, LOCK_EX | LOCK_NB) }).map(drop)
}

pub fn pipe() -> Result<(Fd, Fd)> {
    let mut fds = [0; 2];
    check(unsafe { ffi::pipe2(fds.as_mut_ptr(), O_CLOEXEC) })?;
    Ok((fds[0], fds[1]))
}

pub fn open(path: &str, flags: c_int, mode: u16) -> Result<Fd> {
    let path = c_string(path)?;
    retrying(|| unsafe { ffi::open(path.as_ptr(), flags | O_CLOEXEC, c_int::from(mode)) })
}

pub fn rewind_by(fd: Fd, count: usize) -> Result<()> {
    let back = i64::try_from(count).map_err(|_| crate::EINVAL)?;
    match unsafe { ffi::lseek(fd, -back, SEEK_CUR) } {
        -1 => Err(Errno::last()),
        _ => Ok(()),
    }
}

pub fn seek_start(fd: Fd) -> Result<()> {
    match unsafe { ffi::lseek(fd, 0, SEEK_SET) } {
        -1 => Err(Errno::last()),
        _ => Ok(()),
    }
}

pub fn access(path: &str, mode: c_int) -> Result<()> {
    let path = c_string(path)?;
    check(unsafe { ffi::access(path.as_ptr(), mode) }).map(drop)
}

pub fn make_fifo(path: &str, mode: u16) -> Result<()> {
    let path = c_string(path)?;
    check(unsafe { ffi::mkfifo(path.as_ptr(), mode) }).map(drop)
}

pub fn change_dir(path: &str) -> Result<()> {
    let path = c_string(path)?;
    check(unsafe { ffi::chdir(path.as_ptr()) }).map(drop)
}

pub fn set_umask(mask: u16) -> u16 {
    unsafe { ffi::umask(mask) }
}

pub fn umask() -> u16 {
    let old = set_umask(0o022);
    set_umask(old);
    old
}

pub fn read_line(fd: Fd) -> Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    let mut byte = [0u8];
    loop {
        match read(fd, &mut byte)? {
            0 if line.is_empty() => return Ok(None),
            0 => return Ok(Some(line)),
            _ if byte[0] == b'\n' => return Ok(Some(line)),
            _ => line.push(byte[0]),
        }
    }
}

const POLLIN: i16 = 0x1;

pub fn readable_within(fd: Fd, timeout_ms: i32) -> Result<bool> {
    let mut entry = ffi::PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    };
    let ready = check(unsafe { ffi::poll(&mut entry, 1, timeout_ms) })?;
    Ok(ready > 0 && entry.revents != 0)
}
