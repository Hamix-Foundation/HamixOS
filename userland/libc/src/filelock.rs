use core::ffi::{c_int, c_short};
use core::sync::atomic::{AtomicBool, Ordering};

use hxproto::vfs::{Client, FileLock};

use crate::errno::{self, EACCES, EBADF, EINVAL, EOPNOTSUPP, EOVERFLOW, Errno};
use crate::interrupt;
use crate::state;
use crate::unistd::getpid;

pub const LOCK_SH: c_int = 1;
pub const LOCK_EX: c_int = 2;
pub const LOCK_NB: c_int = 4;
pub const LOCK_UN: c_int = 8;
pub const F_GETLK: c_int = 11;
pub const F_SETLK: c_int = 12;
pub const F_SETLKW: c_int = 13;
pub const F_RDLCK: c_short = 1;
pub const F_UNLCK: c_short = 2;
pub const F_WRLCK: c_short = 3;
pub const F_ULOCK: c_int = 0;
pub const F_LOCK: c_int = 1;
pub const F_TLOCK: c_int = 2;
pub const F_TEST: c_int = 3;
const SEEK_SET: c_short = 0;
const SEEK_CUR: c_short = 1;
const SEEK_END: c_short = 2;

static RECORD_LOCKS_USED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Flock {
    l_start: i64,
    l_len: i64,
    l_pid: c_int,
    l_type: c_short,
    l_whence: c_short,
    l_sysid: c_int,
}

fn client(fd: c_int) -> Result<Client, Errno> {
    let file = state::lock()?.fd(fd)?.file;
    Ok(state::file(file))
}

fn absolute(fd: c_int, lock: &Flock) -> Result<(u64, u64), Errno> {
    let base = match lock.l_whence {
        SEEK_SET => 0,
        SEEK_CUR => match crate::unistd::lseek(fd, 0, c_int::from(SEEK_CUR)) {
            at if at < 0 => return Err(Errno(errno::get())),
            at => at,
        },
        SEEK_END => crate::stat::of_fd(fd)?.size as i64,
        _ => return Err(Errno(EINVAL)),
    };
    let start = base.checked_add(lock.l_start).ok_or(Errno(EOVERFLOW))?;
    let (first, length) = match lock.l_len {
        n if n < 0 => (start.checked_add(n).ok_or(Errno(EINVAL))?, n.unsigned_abs()),
        n => (start, n as u64),
    };
    match u64::try_from(first) {
        Ok(first) => Ok((first, length)),
        Err(_) => Err(Errno(EINVAL)),
    }
}

fn wire(kind: c_short, (start, length): (u64, u64)) -> FileLock {
    FileLock {
        exclusive: kind == F_WRLCK,
        start,
        length,
        process: getpid() as u32,
    }
}

fn find_obstacle(fd: c_int, lock: &mut Flock) -> Result<(), Errno> {
    if !matches!(lock.l_type, F_RDLCK | F_WRLCK) {
        return Err(Errno(EINVAL));
    }
    let wanted = wire(lock.l_type, absolute(fd, lock)?);
    match client(fd)?.lock_obstacle(wanted)? {
        None => lock.l_type = F_UNLCK,
        Some(held) => {
            *lock = Flock {
                l_start: held.start as i64,
                l_len: held.length as i64,
                l_pid: held.process as c_int,
                l_type: if held.exclusive { F_WRLCK } else { F_RDLCK },
                l_whence: SEEK_SET,
                l_sysid: 0,
            }
        }
    }
    Ok(())
}

fn change(fd: c_int, lock: &Flock, wait: bool) -> Result<(), Errno> {
    let range = absolute(fd, lock)?;
    match lock.l_type {
        F_UNLCK => client(fd)?.unlock(range.0, range.1, false)?,
        F_RDLCK | F_WRLCK => {
            RECORD_LOCKS_USED.store(true, Ordering::Release);
            let file = client(fd)?;
            let wanted = wire(lock.l_type, range);
            match wait {
                true => interrupt::until_locked(&file, wanted, false)?,
                false => file.lock(wanted, false, false)?,
            }
        }
        _ => return Err(Errno(EINVAL)),
    }
    Ok(())
}

pub fn record_lock(fd: c_int, command: c_int, lock: *mut Flock) -> Result<c_int, Errno> {
    let lock = unsafe { lock.as_mut() }.ok_or(Errno(EINVAL))?;
    match command {
        F_GETLK => find_obstacle(fd, lock),
        F_SETLK => change(fd, lock, false),
        _ => change(fd, lock, true),
    }
    .map(|()| 0)
}

pub fn forget_record_locks(fd: c_int) {
    if RECORD_LOCKS_USED.load(Ordering::Acquire)
        && let Ok(file) = client(fd)
    {
        let _ = file.unlock(0, 0, false);
    }
}

fn lock_whole(fd: c_int, operation: c_int) -> Result<c_int, Errno> {
    let exclusive = match operation & !LOCK_NB {
        LOCK_UN => {
            client(fd)?.unlock(0, 0, true)?;
            return Ok(0);
        }
        LOCK_SH => F_RDLCK,
        LOCK_EX => F_WRLCK,
        _ => return Err(Errno(EINVAL)),
    };
    let file = client(fd)?;
    let wanted = wire(exclusive, (0, 0));
    let locked = match operation & LOCK_NB {
        0 => interrupt::until_locked(&file, wanted, true),
        _ => file.lock(wanted, true, false).map_err(Errno::from),
    };
    locked.map(|()| 0).map_err(|e| match e {
        Errno(EINVAL) => Errno(EOPNOTSUPP),
        other => other,
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn flock(fd: c_int, operation: c_int) -> c_int {
    errno::status(lock_whole(fd, operation))
}

fn section(fd: c_int, function: c_int, size: i64) -> Result<c_int, Errno> {
    let mut lock = Flock {
        l_start: 0,
        l_len: size,
        l_pid: 0,
        l_type: if function == F_ULOCK { F_UNLCK } else { F_WRLCK },
        l_whence: SEEK_CUR,
        l_sysid: 0,
    };
    match function {
        F_ULOCK | F_TLOCK => record_lock(fd, F_SETLK, &mut lock),
        F_LOCK => record_lock(fd, F_SETLKW, &mut lock),
        F_TEST => {
            record_lock(fd, F_GETLK, &mut lock)?;
            match lock.l_type {
                F_UNLCK => Ok(0),
                _ => Err(Errno(EACCES)),
            }
        }
        _ => Err(Errno(EINVAL)),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn lockf(fd: c_int, function: c_int, size: i64) -> c_int {
    errno::status(match fd {
        ..0 => Err(Errno(EBADF)),
        _ => section(fd, function, size),
    })
}

pub(crate) fn inherit_no_record_locks() {
    RECORD_LOCKS_USED.store(false, Ordering::Release);
}
