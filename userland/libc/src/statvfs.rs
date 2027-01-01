use core::ffi::{c_char, c_int, c_long, c_ulong};

use hxproto::vfs::{FsStat, LONGEST_PATH, NAME_BYTES};

use crate::errno::{self, EINVAL, Errno};
use crate::fcntl::{AT_FDCWD, O_CLOEXEC, O_RDONLY, open_at};
use crate::state;
use crate::unistd::close;

pub const ST_RDONLY: c_ulong = 0x1;
pub const ST_NOSUID: c_ulong = 0x2;

pub const _PC_LINK_MAX: c_int = 1;
pub const _PC_MAX_CANON: c_int = 2;
pub const _PC_MAX_INPUT: c_int = 3;
pub const _PC_NAME_MAX: c_int = 4;
pub const _PC_PATH_MAX: c_int = 5;
pub const _PC_PIPE_BUF: c_int = 6;
pub const _PC_CHOWN_RESTRICTED: c_int = 7;
pub const _PC_NO_TRUNC: c_int = 8;
pub const _PC_VDISABLE: c_int = 9;
pub const _PC_FILESIZEBITS: c_int = 12;
const _PC_ALLOC_SIZE_MIN: c_int = 10;
const _PC_REC_INCR_XFER_SIZE: c_int = 14;
const _PC_REC_MAX_XFER_SIZE: c_int = 15;
const _PC_REC_MIN_XFER_SIZE: c_int = 16;
const _PC_REC_XFER_ALIGN: c_int = 17;
const _PC_SYMLINK_MAX: c_int = 18;
const _PC_2_SYMLINKS: c_int = 19;
const _PC_ASYNC_IO: c_int = 53;
const _PC_PRIO_IO: c_int = 54;
const _PC_SYNC_IO: c_int = 55;
const _PC_TIMESTAMP_RESOLUTION: c_int = 64;
const PAGE_BYTES: c_long = 4096;
const LARGEST_TRANSFER: c_long = 65536;

const LINK_MAX: c_long = 32767;
const MAX_CANON: c_long = 255;
const PIPE_BUF: c_long = 512;
const FILE_SIZE_BITS: c_long = 64;
const DISABLED_CHARACTER: c_long = 0xff;
const NO_LIMIT: c_long = -1;

#[repr(C)]
pub struct Statvfs {
    pub f_bavail: u64,
    pub f_bfree: u64,
    pub f_blocks: u64,
    pub f_favail: u64,
    pub f_ffree: u64,
    pub f_files: u64,
    pub f_bsize: c_ulong,
    pub f_flag: c_ulong,
    pub f_frsize: c_ulong,
    pub f_fsid: c_ulong,
    pub f_namemax: c_ulong,
}

fn convert(fs: FsStat) -> Statvfs {
    Statvfs {
        f_bavail: fs.free,
        f_bfree: fs.free,
        f_blocks: fs.blocks,
        f_favail: fs.free_files,
        f_ffree: fs.free_files,
        f_files: fs.files,
        f_bsize: c_ulong::from(fs.block_size),
        f_flag: if fs.read_only { ST_RDONLY } else { 0 },
        f_frsize: c_ulong::from(fs.block_size),
        f_fsid: 0,
        f_namemax: NAME_BYTES as c_ulong,
    }
}

fn of_fd(fd: c_int) -> Result<FsStat, Errno> {
    let file = state::lock()?.fd(fd)?.file;
    state::file(file).fs_stat().map_err(Errno::from)
}

fn with_path<T>(name: *const c_char, f: impl FnOnce(c_int) -> Result<T, Errno>) -> Result<T, Errno> {
    let fd = open_at(AT_FDCWD, name, O_RDONLY | O_CLOEXEC, 0)?;
    let result = f(fd);
    close(fd);
    result
}

fn store(out: *mut Statvfs, found: Result<FsStat, Errno>) -> c_int {
    errno::status(found.and_then(|fs| match out.is_null() {
        true => Err(Errno(EINVAL)),
        false => {
            unsafe { out.write(convert(fs)) };
            Ok(0)
        }
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fstatvfs(fd: c_int, out: *mut Statvfs) -> c_int {
    store(out, of_fd(fd))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn statvfs(name: *const c_char, out: *mut Statvfs) -> c_int {
    store(out, with_path(name, of_fd))
}

fn limit(name: c_int) -> Result<c_long, Errno> {
    Ok(match name {
        _PC_LINK_MAX => LINK_MAX,
        _PC_MAX_CANON | _PC_MAX_INPUT => MAX_CANON,
        _PC_NAME_MAX => NAME_BYTES as c_long,
        _PC_PATH_MAX => LONGEST_PATH as c_long,
        _PC_PIPE_BUF => PIPE_BUF,
        _PC_CHOWN_RESTRICTED | _PC_NO_TRUNC => 1,
        _PC_VDISABLE => DISABLED_CHARACTER,
        _PC_FILESIZEBITS => FILE_SIZE_BITS,
        _PC_ALLOC_SIZE_MIN | _PC_REC_MIN_XFER_SIZE | _PC_REC_XFER_ALIGN | _PC_REC_INCR_XFER_SIZE => PAGE_BYTES,
        _PC_REC_MAX_XFER_SIZE => LARGEST_TRANSFER,
        _PC_SYMLINK_MAX => LONGEST_PATH as c_long,
        _PC_2_SYMLINKS => 1,
        _PC_ASYNC_IO | _PC_PRIO_IO | _PC_SYNC_IO | _PC_TIMESTAMP_RESOLUTION => NO_LIMIT,
        _ => return Err(Errno(EINVAL)),
    })
}

fn report(found: Result<c_long, Errno>) -> c_long {
    found.unwrap_or_else(|e| {
        errno::set(e);
        NO_LIMIT
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn fpathconf(fd: c_int, name: c_int) -> c_long {
    report(state::lock().and_then(|s| s.fd(fd)).and_then(|_| limit(name)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pathconf(path: *const c_char, name: c_int) -> c_long {
    report(with_path(path, |_| limit(name)))
}
