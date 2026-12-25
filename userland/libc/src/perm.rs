use core::ffi::{c_char, c_int};
use core::sync::atomic::{AtomicU16, Ordering};

use hxproto::Bytes;
use hxproto::vfs::{Client, Error as VfsError, KIND_SYMLINK, MAY_EXECUTE, MAY_READ, MAY_WRITE, PATH_BYTES};

use crate::cred::{Gid, Uid};
use crate::errno::{self, EINVAL, EOPNOTSUPP, Errno};
use crate::fcntl::AT_FDCWD;
use crate::path::Place;
use crate::stat::AT_SYMLINK_NOFOLLOW;
use crate::state;

pub type Mode = u16;

const DEFAULT_UMASK: Mode = 0o022;
const PERMISSIONS: Mode = 0o7777;
const ACCESS_BITS: c_int = (MAY_READ | MAY_WRITE | MAY_EXECUTE) as c_int;
const AT_EACCESS: c_int = 0x100;

static UMASK: AtomicU16 = AtomicU16::new(DEFAULT_UMASK);

pub fn masked(mode: Mode) -> Mode {
    mode & PERMISSIONS & !UMASK.load(Ordering::Relaxed)
}

pub fn inherit() {
    if let Some(start) = hxrt::start_info() {
        let inherited = start.inheritance().umask & u64::from(PERMISSIONS & 0o777);
        UMASK.store(inherited as Mode, Ordering::Relaxed);
    }
}

pub fn current() -> Mode {
    UMASK.load(Ordering::Relaxed)
}

#[unsafe(no_mangle)]
pub extern "C" fn umask(mask: Mode) -> Mode {
    UMASK.swap(mask & 0o777, Ordering::Relaxed)
}

fn self_path() -> Bytes<PATH_BYTES> {
    Bytes::default()
}

fn at_path(
    dirfd: c_int,
    name: *const c_char,
    op: impl FnOnce(Client, Bytes<PATH_BYTES>) -> Result<(), VfsError>,
) -> c_int {
    let done = Place::at(dirfd, name).and_then(|place| op(place.directory(), place.path()).map_err(Errno::from));
    errno::status(done.map(|()| 0))
}

fn on_fd(fd: c_int, op: impl FnOnce(Client, Bytes<PATH_BYTES>) -> Result<(), VfsError>) -> c_int {
    let done = state::lock()
        .and_then(|s| s.fd(fd))
        .and_then(|f| op(state::file(f.file), self_path()).map_err(Errno::from));
    errno::status(done.map(|()| 0))
}

fn no_flags_but(flags: c_int, allowed: c_int) -> Result<(), Errno> {
    match flags & !allowed {
        0 => Ok(()),
        _ => Err(Errno(EINVAL)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn chmod(name: *const c_char, mode: Mode) -> c_int {
    at_path(AT_FDCWD, name, |d, p| d.change_mode(p, mode & PERMISSIONS))
}

#[unsafe(no_mangle)]
pub extern "C" fn fchmod(fd: c_int, mode: Mode) -> c_int {
    on_fd(fd, |f, p| f.change_mode(p, mode & PERMISSIONS))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fchmodat(dirfd: c_int, name: *const c_char, mode: Mode, flags: c_int) -> c_int {
    if let Err(e) = no_flags_but(flags, AT_SYMLINK_NOFOLLOW) {
        return errno::status(Err(e));
    }
    if flags & AT_SYMLINK_NOFOLLOW != 0 {
        match crate::stat::of_link(dirfd, name) {
            Ok(s) if s.kind == KIND_SYMLINK => return errno::status(Err(Errno(EOPNOTSUPP))),
            Ok(_) => {}
            Err(e) => return errno::status(Err(e)),
        }
    }
    at_path(dirfd, name, |d, p| d.change_mode(p, mode & PERMISSIONS))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn chown(name: *const c_char, uid: Uid, gid: Gid) -> c_int {
    at_path(AT_FDCWD, name, |d, p| d.change_owner(p, uid, gid))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lchown(name: *const c_char, uid: Uid, gid: Gid) -> c_int {
    at_path(AT_FDCWD, name, |d, p| d.change_owner_link(p, uid, gid))
}

#[unsafe(no_mangle)]
pub extern "C" fn fchown(fd: c_int, uid: Uid, gid: Gid) -> c_int {
    on_fd(fd, |f, p| f.change_owner(p, uid, gid))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fchownat(dirfd: c_int, name: *const c_char, uid: Uid, gid: Gid, flags: c_int) -> c_int {
    if let Err(e) = no_flags_but(flags, AT_SYMLINK_NOFOLLOW) {
        return errno::status(Err(e));
    }
    match flags {
        0 => at_path(dirfd, name, |d, p| d.change_owner(p, uid, gid)),
        _ => at_path(dirfd, name, |d, p| d.change_owner_link(p, uid, gid)),
    }
}

fn check_access(dirfd: c_int, name: *const c_char, wanted: c_int, flags: c_int) -> c_int {
    if wanted & !ACCESS_BITS != 0 {
        return errno::status(Err(Errno(EINVAL)));
    }
    if let Some(alias) = crate::aliases::alias_of(name) {
        return errno::status(crate::aliases::status(alias).map(|_| 0));
    }
    let real = flags & AT_EACCESS == 0;
    at_path(dirfd, name, |d, p| match flags & AT_SYMLINK_NOFOLLOW {
        0 => d.access(p, wanted as u8, real),
        _ => d.access_link(p, wanted as u8, real),
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn access(name: *const c_char, wanted: c_int) -> c_int {
    check_access(AT_FDCWD, name, wanted, 0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn eaccess(name: *const c_char, wanted: c_int) -> c_int {
    check_access(AT_FDCWD, name, wanted, AT_EACCESS)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn faccessat(dirfd: c_int, name: *const c_char, wanted: c_int, flags: c_int) -> c_int {
    match no_flags_but(flags, AT_EACCESS | AT_SYMLINK_NOFOLLOW) {
        Ok(()) => check_access(dirfd, name, wanted, flags),
        Err(e) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lchmod(name: *const c_char, mode: Mode) -> c_int {
    unsafe { fchmodat(AT_FDCWD, name, mode, AT_SYMLINK_NOFOLLOW) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn euidaccess(name: *const c_char, wanted: c_int) -> c_int {
    unsafe { eaccess(name, wanted) }
}
