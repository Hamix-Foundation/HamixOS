use core::ffi::{c_char, c_int};

use hxproto::audio::{DEVICE_MIXER, FIRST_STREAM_INODE, MIXER_INODE, device_stat};
use hxproto::vfs::{
    KIND_CHARACTER, KIND_DIRECTORY, KIND_FIFO, KIND_FILE, KIND_SOCKET, KIND_SYMLINK, NANOS_PER_SECOND,
    Status as WireStat, Time,
};

use crate::errno::{self, EINVAL, Errno};
use crate::fcntl::AT_FDCWD;
use crate::path::Place;
use crate::state;
use crate::time::{Timespec, Timeval};

pub const S_IFMT: u16 = 0o170000;
pub const S_IFIFO: u16 = 0o010000;
pub const S_IFCHR: u16 = 0o020000;
pub const S_IFDIR: u16 = 0o040000;
pub const S_IFBLK: u16 = 0o060000;
pub const S_IFREG: u16 = 0o100000;
pub const S_IFLNK: u16 = 0o120000;
pub const S_IFSOCK: u16 = 0o140000;
pub const AT_SYMLINK_NOFOLLOW: c_int = 0x200;
pub const UTIME_NOW: i64 = -1;
pub const UTIME_OMIT: i64 = -2;
const BLOCK_SIZE: i32 = 4096;
const PERMISSIONS: u16 = 0o7777;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Stat {
    pub st_dev: u64,
    pub st_ino: u64,
    pub st_nlink: u64,
    pub st_mode: u16,
    pub st_pad0: u16,
    pub st_uid: u32,
    pub st_gid: u32,
    pub st_pad1: u32,
    pub st_rdev: u64,
    pub st_atim: Timespec,
    pub st_mtim: Timespec,
    pub st_ctim: Timespec,
    pub st_birthtim: Timespec,
    pub st_size: i64,
    pub st_blocks: i64,
    pub st_blksize: i32,
    pub st_flags: u32,
}

pub fn type_bits(kind: u8) -> u16 {
    match kind {
        KIND_FILE => S_IFREG,
        KIND_DIRECTORY => S_IFDIR,
        KIND_CHARACTER => S_IFCHR,
        KIND_FIFO => S_IFIFO,
        KIND_SOCKET => S_IFSOCK,
        KIND_SYMLINK => S_IFLNK,
        _ => 0,
    }
}

fn convert(w: &WireStat) -> Stat {
    Stat {
        st_dev: w.device,
        st_ino: w.inode,
        st_nlink: u64::from(w.links),
        st_mode: type_bits(w.kind) | (w.mode & PERMISSIONS),
        st_uid: w.uid,
        st_gid: w.gid,
        st_size: w.size as i64,
        st_blocks: w.blocks as i64,
        st_blksize: BLOCK_SIZE,
        st_atim: timespec(w.accessed),
        st_mtim: timespec(w.modified),
        st_ctim: timespec(w.changed),
        st_birthtim: timespec(w.changed),
        ..Stat::default()
    }
}

fn timespec(t: Time) -> Timespec {
    Timespec {
        tv_sec: t.seconds,
        tv_nsec: i64::from(t.nanos),
    }
}

fn wire_time(t: &Timespec) -> Result<Time, Errno> {
    match t.tv_nsec {
        UTIME_NOW => Ok(Time::NOW),
        UTIME_OMIT => Ok(Time::OMIT),
        n if (0..i64::from(NANOS_PER_SECOND)).contains(&n) => Ok(Time {
            seconds: t.tv_sec,
            nanos: n as u32,
        }),
        _ => Err(Errno(EINVAL)),
    }
}

fn wire_times(times: *const Timespec) -> Result<(Time, Time), Errno> {
    if times.is_null() {
        return Ok((Time::NOW, Time::NOW));
    }
    let (accessed, modified) = unsafe { (&*times, &*times.add(1)) };
    Ok((wire_time(accessed)?, wire_time(modified)?))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn utimensat(dirfd: c_int, name: *const c_char, times: *const Timespec, flags: c_int) -> c_int {
    if flags & !AT_SYMLINK_NOFOLLOW != 0 {
        return errno::status(Err(Errno(EINVAL)));
    }
    let set = wire_times(times).and_then(|(a, m)| {
        let place = Place::at(dirfd, name)?;
        let (base, path) = (place.directory(), place.path());
        match flags & AT_SYMLINK_NOFOLLOW {
            0 => base.set_times_at(path, a, m),
            _ => base.set_times_link(path, a, m),
        }
        .map_err(Errno::from)
    });
    errno::status(set.map(|()| 0))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn futimens(fd: c_int, times: *const Timespec) -> c_int {
    let set = wire_times(times).and_then(|(a, m)| {
        let file = state::lock()?.fd(fd)?.file;
        state::file(file).set_times(a, m).map_err(Errno::from)
    });
    errno::status(set.map(|()| 0))
}

#[unsafe(no_mangle)]
pub extern "C" fn fsync(fd: c_int) -> c_int {
    crate::pthread::testcancel();
    let synced = state::lock()
        .and_then(|s| s.fd(fd).map(|d| d.file))
        .and_then(|file| state::file(file).sync().map_err(Errno::from));
    errno::status(synced.map(|()| 0))
}

pub(crate) fn sync_everything() -> Result<(), Errno> {
    let root = state::lock()?.files()?.root;
    state::file(root).sync_all().map_err(Errno::from)
}

#[unsafe(no_mangle)]
pub extern "C" fn sync() {
    let _ = sync_everything();
}

#[unsafe(no_mangle)]
pub extern "C" fn fdatasync(fd: c_int) -> c_int {
    fsync(fd)
}

fn from_timevals(times: *const Timeval) -> Result<[Timespec; 2], Errno> {
    if times.is_null() {
        let now = Timespec {
            tv_sec: 0,
            tv_nsec: UTIME_NOW,
        };
        return Ok([now, now]);
    }
    let pair = unsafe { [&*times, &*times.add(1)] };
    let mut out = [Timespec::default(); 2];
    for (o, t) in out.iter_mut().zip(pair) {
        if !(0..1_000_000).contains(&t.tv_usec) {
            return Err(Errno(EINVAL));
        }
        *o = Timespec {
            tv_sec: t.tv_sec,
            tv_nsec: t.tv_usec * 1000,
        };
    }
    Ok(out)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn utimes(name: *const c_char, times: *const Timeval) -> c_int {
    match from_timevals(times) {
        Ok(t) => unsafe { utimensat(AT_FDCWD, name, t.as_ptr(), 0) },
        Err(e) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lutimes(name: *const c_char, times: *const Timeval) -> c_int {
    match from_timevals(times) {
        Ok(t) => unsafe { utimensat(AT_FDCWD, name, t.as_ptr(), AT_SYMLINK_NOFOLLOW) },
        Err(e) => errno::status(Err(e)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn futimes(fd: c_int, times: *const Timeval) -> c_int {
    match from_timevals(times) {
        Ok(t) => unsafe { futimens(fd, t.as_ptr()) },
        Err(e) => errno::status(Err(e)),
    }
}

fn store(out: *mut Stat, got: Result<WireStat, Errno>) -> c_int {
    errno::status(got.map(|w| {
        unsafe { out.write(convert(&w)) };
        0
    }))
}

pub fn of_fd(fd: c_int) -> Result<WireStat, Errno> {
    let file = state::lock()?.fd(fd)?.file;
    state::file(file).status().map_err(Errno::from)
}

fn of_device(kind: u8) -> WireStat {
    let inode = match kind {
        DEVICE_MIXER => MIXER_INODE,
        _ => FIRST_STREAM_INODE,
    };
    WireStat::of_object(device_stat(inode), 0, 0, Time::default())
}

pub fn of_path(dirfd: c_int, name: *const c_char) -> Result<WireStat, Errno> {
    if let Some(alias) = crate::aliases::alias_of(name) {
        return crate::aliases::status(alias);
    }
    if let Some(kind) = crate::audio::device_kind(name) {
        return Ok(of_device(kind));
    }
    let place = Place::at(dirfd, name)?;
    place.directory().status_at(place.path()).map_err(Errno::from)
}

pub fn of_link(dirfd: c_int, name: *const c_char) -> Result<WireStat, Errno> {
    if let Some(alias) = crate::aliases::alias_of(name) {
        return crate::aliases::status(alias);
    }
    if let Some(kind) = crate::audio::device_kind(name) {
        return Ok(of_device(kind));
    }
    let place = Place::at(dirfd, name)?;
    place.directory().status_link(place.path()).map_err(Errno::from)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fstat(fd: c_int, out: *mut Stat) -> c_int {
    store(out, of_fd(fd))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn stat(name: *const c_char, out: *mut Stat) -> c_int {
    store(out, of_path(AT_FDCWD, name))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lstat(name: *const c_char, out: *mut Stat) -> c_int {
    store(out, of_link(AT_FDCWD, name))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fstatat(dirfd: c_int, name: *const c_char, out: *mut Stat, flags: c_int) -> c_int {
    match flags {
        0 => store(out, of_path(dirfd, name)),
        AT_SYMLINK_NOFOLLOW => store(out, of_link(dirfd, name)),
        _ => errno::status(Err(Errno(EINVAL))),
    }
}

#[repr(C)]
pub struct Utimbuf {
    pub actime: i64,
    pub modtime: i64,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn utime(name: *const c_char, times: *const Utimbuf) -> c_int {
    match unsafe { times.as_ref() } {
        None => unsafe { utimes(name, core::ptr::null()) },
        Some(t) => {
            let pair = [
                Timeval {
                    tv_sec: t.actime,
                    tv_usec: 0,
                },
                Timeval {
                    tv_sec: t.modtime,
                    tv_usec: 0,
                },
            ];
            unsafe { utimes(name, pair.as_ptr()) }
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn futimesat(dirfd: c_int, name: *const c_char, times: *const Timeval) -> c_int {
    match from_timevals(times) {
        Ok(t) => unsafe { utimensat(dirfd, name, t.as_ptr(), 0) },
        Err(e) => errno::status(Err(e)),
    }
}
