mod messages;
mod segment;
mod semaphores;
mod shared;

use core::ffi::{c_int, c_long};

use crate::errno::{EINVAL, Errno};

pub(crate) use semaphores::{forget_owed, settle_own};
pub(crate) use shared::{follow_into_child, leave_all, rejoin_all};

const IPC_CREAT: c_int = 0o1000;
const IPC_EXCL: c_int = 0o2000;
const IPC_NOWAIT: c_int = 0o4000;
const IPC_PRIVATE: KeyT = 0;
const IPC_RMID: c_int = 0;
const IPC_SET: c_int = 1;
const IPC_STAT: c_int = 2;

type KeyT = i64;

#[repr(C)]
#[derive(Clone, Copy)]
struct IpcPerm {
    cuid: u32,
    cgid: u32,
    uid: u32,
    gid: u32,
    mode: u16,
    seq: u16,
    key: KeyT,
}

fn seconds() -> i64 {
    crate::time::now_ns(crate::time::CLOCK_REALTIME).unwrap_or(0) / 1_000_000_000
}

fn own_pid() -> u32 {
    crate::unistd::getpid() as u32
}

fn is_alive(pid: u32) -> bool {
    pid == own_pid() || {
        let saved = crate::errno::get();
        let gone = crate::signal::kill(pid as c_int, 0) != 0 && crate::errno::get() == crate::errno::ESRCH;
        crate::errno::set(Errno(saved));
        !gone
    }
}

fn reference<'a, T>(at: *const T) -> Result<&'a T, Errno> {
    unsafe { at.as_ref() }.ok_or(Errno(crate::errno::EFAULT))
}

fn exclusive<'a, T>(at: *mut T) -> Result<&'a mut T, Errno> {
    unsafe { at.as_mut() }.ok_or(Errno(crate::errno::EFAULT))
}

fn size_of_message(size: c_long) -> Result<usize, Errno> {
    usize::try_from(size).map_err(|_| Errno(EINVAL))
}

pub(crate) fn is_quiet() -> bool {
    segment::is_quiet() && shared::is_quiet() && semaphores::is_quiet()
}
