use core::ffi::{VaList, c_char, c_int, c_uint};

use hxproto::Bytes;
use hxproto::vfs::{
    APPEND, CREATE, Client, DIRECTORY, EARLY, EXCLUSIVE, EXECUTE, NOFOLLOW, PATH_BYTES, READ, SEARCH, TRUNCATE, WRITE,
};
use hxrt::sys::abi::CPtr;

use crate::errno::{self, EBADF, EINVAL, ENODEV, ENXIO, EPERM, Errno};
use crate::filelock::{self, F_GETLK, F_SETLK, F_SETLKW};
use crate::path::Place;
use crate::state::{self, Fd};

pub const O_RDONLY: c_int = 0;
pub const O_WRONLY: c_int = 1;
pub const O_RDWR: c_int = 2;
pub const O_ACCMODE: c_int = 3;
pub const O_NONBLOCK: c_int = 0x4;
pub const O_APPEND: c_int = 0x8;
pub const O_SYNC: c_int = 0x80;
pub const O_TTY_INIT: c_int = 0x80000;
pub const O_DSYNC: c_int = 0x0100_0000;
pub const O_DURABLE: c_int = O_SYNC | O_DSYNC;
pub const O_NOFOLLOW: c_int = 0x100;
pub const O_CREAT: c_int = 0x200;
pub const O_TRUNC: c_int = 0x400;
pub const O_EXCL: c_int = 0x800;
pub const O_NOCTTY: c_int = 0x8000;
pub const O_DIRECTORY: c_int = 0x20000;
pub const O_CLOEXEC: c_int = 0x100000;
pub const O_EXEC: c_int = 0x40000;
const O_KNOWN: c_int = O_TTY_INIT
    | O_EXEC
    | O_DURABLE
    | O_ACCMODE
    | O_NONBLOCK
    | O_APPEND
    | O_NOFOLLOW
    | O_CREAT
    | O_TRUNC
    | O_EXCL
    | O_NOCTTY
    | O_DIRECTORY
    | O_CLOEXEC;

pub const AT_FDCWD: c_int = -100;

pub const MESSAGES: c_int = 0x4000_0000;

pub const F_DUPFD: c_int = 0;
pub const F_GETFD: c_int = 1;
pub const F_SETFD: c_int = 2;
pub const F_GETFL: c_int = 3;
pub const F_SETFL: c_int = 4;
pub const F_DUPFD_CLOEXEC: c_int = 17;
pub const FD_CLOEXEC: c_int = 1;
pub const F_ADD_SEALS: c_int = 19;
pub const F_GET_SEALS: c_int = 20;

fn wire_flags(flags: c_int) -> Result<u32, Errno> {
    if flags & !O_KNOWN != 0 {
        return Err(Errno(EINVAL));
    }
    let access = match flags & (O_ACCMODE | O_EXEC) {
        O_EXEC if flags & O_DIRECTORY != 0 => SEARCH,
        O_EXEC => EXECUTE,
        O_RDONLY => READ,
        O_WRONLY => WRITE,
        O_RDWR => READ | WRITE,
        _ => return Err(Errno(EINVAL)),
    };
    let optional = [
        (O_CREAT, CREATE),
        (O_EXCL, EXCLUSIVE),
        (O_TRUNC, TRUNCATE),
        (O_APPEND, APPEND),
        (O_DIRECTORY, DIRECTORY),
        (O_NOFOLLOW, NOFOLLOW),
    ];
    Ok(optional
        .iter()
        .filter(|(c, _)| flags & c != 0)
        .fold(access, |acc, (_, w)| acc | w))
}

pub fn directory_of(dirfd: c_int) -> Result<CPtr, Errno> {
    let mut state = state::lock()?;
    match dirfd {
        AT_FDCWD => state.files().map(|f| f.cwd),
        fd => state.fd(fd).map(|f| f.file),
    }
}

pub fn open_at(dirfd: c_int, name: *const c_char, flags: c_int, mode: c_uint) -> Result<c_int, Errno> {
    open_in(directory_of(dirfd)?, name, flags, mode)
}

fn open_device(kind: u8, flags: c_int) -> Result<CPtr, Errno> {
    match (kind, flags & O_ACCMODE) {
        (hxproto::audio::DEVICE_PLAYBACK, O_RDONLY) => Err(Errno(ENODEV)),
        _ => crate::audio::open(kind),
    }
}

fn opened_file(opened: hxproto::Cap) -> Result<CPtr, Errno> {
    Ok(hxproto::vfs::handle(opened).map_err(Errno::from)?.endpoint().0)
}

fn open_fifo(directory: &Client, path: Bytes<PATH_BYTES>, wire: u32, flags: c_int) -> Result<CPtr, Errno> {
    let waits = flags & O_NONBLOCK == 0;
    if !waits && flags & O_ACCMODE == O_WRONLY {
        return Err(Errno(ENXIO));
    }
    let existing = wire & !(CREATE | EXCLUSIVE | TRUNCATE);
    let file = opened_file(directory.open(path, existing | EARLY, 0)?)?;
    if waits && let Err(e) = crate::poll::wait_for_peer(file) {
        state::release(file);
        return Err(e);
    }
    Ok(file)
}

pub fn open_in(base: CPtr, name: *const c_char, flags: c_int, mode: c_uint) -> Result<c_int, Errno> {
    let wire = wire_flags(flags)?;
    if let Some(alias) = crate::aliases::alias_of(name) {
        return crate::aliases::open(alias, flags);
    }
    let cap = match crate::audio::device_kind(name) {
        Some(kind) => open_device(kind, flags)?,
        None => {
            let place = Place::named(base, name)?;
            let (directory, path) = (place.directory(), place.path());
            let mode = crate::perm::masked(mode as u16);
            match directory.open(path, wire, mode) {
                Err(hxproto::vfs::Error::WouldBlock) => open_fifo(&directory, path, wire, flags)?,
                Err(denied @ hxproto::vfs::Error::PermissionDenied) if wire & EXECUTE != 0 => {
                    let searched = directory.open(path, wire & !EXECUTE | SEARCH | DIRECTORY, mode);
                    opened_file(searched.map_err(|_| denied)?)?
                }
                opened => opened_file(opened?)?,
            }
        }
    };
    let status = flags & (O_ACCMODE | O_EXEC | O_APPEND | O_NONBLOCK | O_DURABLE);
    let fd = Fd::new(cap, status, flags & O_CLOEXEC != 0);
    let inserted = state::lock().and_then(|mut s| s.insert(0, fd));
    if inserted.is_err() {
        state::release(cap);
    }
    inserted
}

unsafe fn mode_arg(flags: c_int, args: &mut VaList) -> c_uint {
    match flags & O_CREAT {
        0 => 0,
        _ => unsafe { args.next_arg::<c_uint>() },
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn open(name: *const c_char, flags: c_int, mut args: ...) -> c_int {
    crate::pthread::testcancel();
    let mode = unsafe { mode_arg(flags, &mut args) };
    errno::status(open_at(AT_FDCWD, name, flags, mode))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openat(dirfd: c_int, name: *const c_char, flags: c_int, mut args: ...) -> c_int {
    crate::pthread::testcancel();
    let mode = unsafe { mode_arg(flags, &mut args) };
    errno::status(open_at(dirfd, name, flags, mode))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn creat(name: *const c_char, mode: u16) -> c_int {
    errno::status(open_at(
        AT_FDCWD,
        name,
        O_WRONLY | O_CREAT | O_TRUNC,
        c_uint::from(mode),
    ))
}

pub fn duplicate_from(fd: c_int, lowest: c_int, cloexec: bool) -> Result<c_int, Errno> {
    if !(0..crate::state::OPEN_MAX as c_int).contains(&lowest) {
        return Err(Errno(EINVAL));
    }
    let source = state::lock()?.fd(fd)?;
    let copy = hxproto::vfs::handle(state::file(source.file).duplicate()?)
        .map_err(Errno::from)?
        .endpoint()
        .0;
    let fd = source.duplicate(copy, cloexec);
    let inserted = state::lock().and_then(|mut s| s.insert(lowest, fd));
    if inserted.is_err() {
        state::release(copy);
    }
    inserted
}

fn set_status(fd: c_int, flags: c_int) -> Result<(), Errno> {
    const CHANGEABLE: c_int = O_NONBLOCK | O_APPEND;
    let entry = state::lock()?.fd(fd)?;
    if (entry.status ^ flags) & O_APPEND != 0 {
        state::file(entry.file).set_append(flags & O_APPEND != 0)?;
    }
    state::lock()?.change_description(fd, |entry| {
        entry.status = (entry.status & !CHANGEABLE) | (flags & CHANGEABLE);
    })
}

pub fn set_nonblocking(fd: c_int, enabled: bool) -> Result<(), Errno> {
    let status = state::lock()?.fd(fd)?.status & !O_NONBLOCK;
    set_status(fd, if enabled { status | O_NONBLOCK } else { status })
}

pub fn set_cloexec(fd: c_int, enabled: bool) -> Result<(), Errno> {
    state::lock()?.fd_mut(fd)?.cloexec = enabled;
    Ok(())
}

fn control(fd: c_int, cmd: c_int, arg: c_int) -> Result<c_int, Errno> {
    match cmd {
        F_DUPFD => duplicate_from(fd, arg, false),
        F_DUPFD_CLOEXEC => duplicate_from(fd, arg, true),
        F_GETFD => state::lock()?.fd(fd).map(|f| if f.cloexec { FD_CLOEXEC } else { 0 }),
        F_SETFD => set_cloexec(fd, arg & FD_CLOEXEC != 0).map(|()| 0),
        F_GETFL => state::lock()?.fd(fd).map(|f| f.status & !MESSAGES),
        F_SETFL => set_status(fd, arg).map(|()| 0),
        _ if fd < 0 => Err(Errno(EBADF)),
        F_GET_SEALS => {
            let file = state::lock()?.fd(fd)?.file;
            Ok(state::file(file).seals()?.into())
        }
        F_ADD_SEALS => {
            let file = state::lock()?.fd(fd)?.file;
            let seals = u8::try_from(arg).map_err(|_| Errno(EINVAL))?;
            state::file(file).add_seals(seals).map(|()| 0).map_err(|e| match e {
                hxproto::vfs::Error::NoAccess => Errno(EPERM),
                e => e.into(),
            })
        }
        _ => Err(Errno(EINVAL)),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fcntl(fd: c_int, cmd: c_int, mut args: ...) -> c_int {
    if matches!(cmd, F_GETLK | F_SETLK | F_SETLKW) {
        let lock = unsafe { args.next_arg::<*mut filelock::Flock>() };
        return errno::status(filelock::record_lock(fd, cmd, lock));
    }
    let arg = match cmd {
        F_DUPFD | F_DUPFD_CLOEXEC | F_SETFD | F_SETFL | F_ADD_SEALS => unsafe { args.next_arg::<c_int>() },
        _ => 0,
    };
    errno::status(control(fd, cmd, arg))
}
