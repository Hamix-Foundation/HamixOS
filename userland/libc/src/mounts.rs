use core::ffi::{c_char, c_int, c_long};
use core::ptr::null_mut;

use alloc::vec::Vec;

use hxproto::vfs::{Client, MountOptions, Mounted, NAME_BYTES};

use crate::errno::{self, EFAULT, EINVAL, Errno};
use crate::fcntl::{AT_FDCWD, O_CLOEXEC, O_RDONLY, open_at};
use crate::spin::Spin;
use crate::state;

const MNT_RDONLY: u64 = 0x1;
const MNT_NOEXEC: u64 = 0x4;
const MNT_NOSUID: u64 = 0x8;
const MNT_LOCAL: u64 = 0x1000;
const MNT_ROOTFS: u64 = 0x4000;
const STATFS_VERSION: u32 = 0x2014_0518;
const KIND_LENGTH: usize = 16;
const NAME_LENGTH: usize = 1024;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Statfs {
    f_version: u32,
    f_type: u32,
    f_flags: u64,
    f_bsize: u64,
    f_iosize: u64,
    f_blocks: u64,
    f_bfree: u64,
    f_bavail: i64,
    f_files: u64,
    f_ffree: i64,
    f_namemax: u32,
    f_owner: u32,
    f_fsid: [c_int; 2],
    f_fstypename: [c_char; KIND_LENGTH],
    f_mntfromname: [c_char; NAME_LENGTH],
    f_mntonname: [c_char; NAME_LENGTH],
}

fn text<const SIZE: usize>(from: &[u8]) -> [c_char; SIZE] {
    let mut out = [0; SIZE];
    for (slot, &b) in out.iter_mut().zip(from.iter().take(SIZE - 1)) {
        *slot = b as c_char;
    }
    out
}

fn flags_of(options: MountOptions, read_only: bool, index: u32) -> u64 {
    [
        (read_only, MNT_RDONLY),
        (options.no_execute, MNT_NOEXEC),
        (options.no_set_id, MNT_NOSUID),
        (index == 0, MNT_ROOTFS),
    ]
    .into_iter()
    .filter(|(set, _)| *set)
    .fold(MNT_LOCAL, |flags, (_, flag)| flags | flag)
}

fn described(mounted: &Mounted, index: u32) -> Statfs {
    let usage = mounted.usage;
    let kind = mounted.kind.as_slice();
    Statfs {
        f_version: STATFS_VERSION,
        f_type: index,
        f_flags: flags_of(mounted.options, usage.read_only, index),
        f_bsize: usage.block_size.into(),
        f_iosize: usage.block_size.into(),
        f_blocks: usage.blocks,
        f_bfree: usage.free,
        f_bavail: usage.free as i64,
        f_files: usage.files,
        f_ffree: usage.free_files as i64,
        f_namemax: NAME_BYTES as u32,
        f_owner: 0,
        f_fsid: [index as c_int + 1, 0],
        f_fstypename: text(kind),
        f_mntfromname: text(kind),
        f_mntonname: text(mounted.point.as_slice()),
    }
}

fn root() -> Result<Client, Errno> {
    Ok(state::file(state::lock()?.files()?.root))
}

fn all() -> Result<Vec<Statfs>, Errno> {
    let root = root()?;
    let mut found = Vec::new();
    for index in 0.. {
        match root.mounted(index)? {
            Some(mounted) => found.push(described(&mounted, index)),
            None => break,
        }
    }
    Ok(found)
}

fn of_fd(fd: c_int) -> Result<Statfs, Errno> {
    let device = crate::stat::of_fd(fd)?.device;
    let index = device
        .checked_sub(1)
        .and_then(|index| u32::try_from(index).ok())
        .ok_or(Errno(EINVAL))?;
    let mounted = root()?.mounted(index)?.ok_or(Errno(EINVAL))?;
    Ok(described(&mounted, index))
}

fn of_path(path: *const c_char) -> Result<Statfs, Errno> {
    let fd = open_at(AT_FDCWD, path, O_RDONLY | O_CLOEXEC, 0)?;
    let found = of_fd(fd);
    crate::unistd::close(fd);
    found
}

fn store(out: *mut Statfs, found: Result<Statfs, Errno>) -> c_int {
    errno::status(found.and_then(|found| {
        let out = unsafe { out.as_mut() }.ok_or(Errno(EFAULT))?;
        *out = found;
        Ok(0)
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn statfs(path: *const c_char, out: *mut Statfs) -> c_int {
    store(out, of_path(path))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fstatfs(fd: c_int, out: *mut Statfs) -> c_int {
    store(out, of_fd(fd))
}

fn copy_all(out: *mut Statfs, bytes: c_long) -> Result<c_int, Errno> {
    let found = all()?;
    if out.is_null() {
        return Ok(found.len() as c_int);
    }
    let room = usize::try_from(bytes).map_err(|_| Errno(EINVAL))? / size_of::<Statfs>();
    let count = found.len().min(room);
    unsafe { core::ptr::copy_nonoverlapping(found.as_ptr(), out, count) };
    Ok(count as c_int)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getfsstat(out: *mut Statfs, bytes: c_long, _mode: c_int) -> c_int {
    errno::status(copy_all(out, bytes))
}

static LISTED: Spin<Vec<Statfs>> = Spin::new(Vec::new());

fn list(out: *mut *mut Statfs) -> Result<c_int, Errno> {
    let out = unsafe { out.as_mut() }.ok_or(Errno(EFAULT))?;
    *out = null_mut();
    let found = all()?;
    let count = found.len();
    LISTED.with(|listed| {
        *listed = found;
        *out = listed.as_mut_ptr();
    });
    Ok(count as c_int)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getmntinfo(out: *mut *mut Statfs, _mode: c_int) -> c_int {
    list(out).unwrap_or_else(|e| {
        errno::set(e);
        0
    })
}
