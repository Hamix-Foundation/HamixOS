use alloc::vec::Vec;
use core::ffi::{c_int, c_uint, c_ushort, c_void};
use core::ptr;

use hxproto::vfs::{KIND_DIRECTORY, KIND_FILE, READY_ERROR, READY_HANGUP, READY_READ, READY_WRITE};

use crate::errno::{self, EFAULT, EINVAL, EPERM, Errno};
use crate::event::{self, EV_CLEAR, EV_DISPATCH, Interest, Kevent};
use crate::fcntl::O_CLOEXEC;
use crate::signal::SigSet;
use crate::time::Timespec;

const EPOLLIN: u32 = 0x001;
const EPOLLOUT: u32 = 0x004;
const EPOLLERR: u32 = 0x008;
const EPOLLHUP: u32 = 0x010;
const EPOLLRDNORM: u32 = 0x040;
const EPOLLWRNORM: u32 = 0x100;
const EPOLLONESHOT: u32 = 1 << 30;
const EPOLLET: u32 = 1 << 31;
const READABLE: u32 = EPOLLIN | EPOLLRDNORM;
const WRITABLE: u32 = EPOLLOUT | EPOLLWRNORM;

const EPOLL_CTL_ADD: c_int = 1;
const EPOLL_CTL_DEL: c_int = 2;
const EPOLL_CTL_MOD: c_int = 3;

const EVENTS_PER_WAIT: usize = 256;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EpollEvent {
    pub events: u32,
    pub data: u64,
}

fn create(flags: c_int) -> Result<c_int, Errno> {
    match flags & !O_CLOEXEC {
        0 => event::create(flags),
        _ => Err(Errno(EINVAL)),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn epoll_create1(flags: c_int) -> c_int {
    errno::status(create(flags))
}

#[unsafe(no_mangle)]
pub extern "C" fn epoll_create(size: c_int) -> c_int {
    errno::status(if size > 0 { create(0) } else { Err(Errno(EINVAL)) })
}

fn interest(event: EpollEvent) -> Interest {
    let read = if event.events & READABLE != 0 { READY_READ } else { 0 };
    let write = if event.events & WRITABLE != 0 { READY_WRITE } else { 0 };
    let edge = if event.events & EPOLLET != 0 { EV_CLEAR } else { 0 };
    let once = if event.events & EPOLLONESHOT != 0 {
        EV_DISPATCH
    } else {
        0
    };
    Interest {
        wanted: read | write,
        flags: edge | once as c_ushort,
        requested: event.events,
        data: event.data as usize,
    }
}

fn reported(event: &Kevent) -> EpollEvent {
    let (ready, requested) = (event.data as u16, event.fflags);
    let read = if ready & READY_READ != 0 {
        requested & READABLE
    } else {
        0
    };
    let write = if ready & READY_WRITE != 0 {
        requested & WRITABLE
    } else {
        0
    };
    let error = if ready & READY_ERROR != 0 { EPOLLERR } else { 0 };
    let hangup = if ready & READY_HANGUP != 0 { EPOLLHUP } else { 0 };
    EpollEvent {
        events: read | write | error | hangup,
        data: event.udata as u64,
    }
}

fn is_always_ready(fd: c_int) -> Result<bool, Errno> {
    Ok(matches!(crate::stat::of_fd(fd)?.kind, KIND_FILE | KIND_DIRECTORY))
}

fn control(epoll: c_int, operation: c_int, fd: c_int, event: Option<EpollEvent>) -> Result<c_int, Errno> {
    let queue = event::queue_of(epoll).map_err(|e| match crate::state::lock().is_ok_and(|s| s.fd(epoll).is_ok()) {
        true => Errno(EINVAL),
        false => e,
    })?;
    if epoll == fd {
        return Err(Errno(EINVAL));
    }
    match (operation, event) {
        (EPOLL_CTL_DEL, _) => event::lose_interest(queue, fd),
        (EPOLL_CTL_ADD | EPOLL_CTL_MOD, None) => Err(Errno(EFAULT)),
        (EPOLL_CTL_ADD, Some(_)) if is_always_ready(fd)? => Err(Errno(EPERM)),
        (EPOLL_CTL_ADD, Some(event)) => event::take_interest(queue, fd, interest(event), true),
        (EPOLL_CTL_MOD, Some(event)) => event::take_interest(queue, fd, interest(event), false),
        _ => Err(Errno(EINVAL)),
    }
    .map(|()| 0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn epoll_ctl(epoll: c_int, operation: c_int, fd: c_int, event: *const EpollEvent) -> c_int {
    errno::status(control(epoll, operation, fd, unsafe { event.as_ref() }.copied()))
}

const NO_EVENT: Kevent = Kevent {
    ident: 0,
    filter: 0,
    flags: 0,
    fflags: 0,
    data: 0,
    udata: ptr::null_mut::<c_void>(),
    ext: [0; 4],
};

unsafe fn wait(
    epoll: c_int,
    events: *mut EpollEvent,
    room: c_int,
    timeout: Option<&Timespec>,
    mask: *const SigSet,
) -> Result<c_int, Errno> {
    let queue = event::queue_of(epoll)?;
    let room = usize::try_from(room).ok().filter(|&n| n != 0).ok_or(Errno(EINVAL))?;
    if events.is_null() {
        return Err(Errno(EFAULT));
    }
    let deadline = event::deadline_of(timeout)?;
    let mut found: Vec<Kevent> = alloc::vec![NO_EVENT; room.min(EVENTS_PER_WAIT)];
    let filled = crate::signal::with_mask(unsafe { mask.as_ref() }, |since| {
        event::wait(queue, &mut found, deadline, since)
    })?;
    for (at, event) in found[..filled].iter().enumerate() {
        unsafe { events.add(at).write(reported(event)) };
    }
    Ok(filled as c_int)
}

fn milliseconds(timeout: c_int) -> Option<Timespec> {
    let timeout = c_uint::try_from(timeout).ok()?;
    Some(Timespec::from_ns(i64::from(timeout) * 1_000_000))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn epoll_pwait2(
    epoll: c_int,
    events: *mut EpollEvent,
    room: c_int,
    timeout: *const Timespec,
    mask: *const SigSet,
) -> c_int {
    crate::pthread::testcancel();
    errno::status(unsafe { wait(epoll, events, room, timeout.as_ref(), mask) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn epoll_pwait(
    epoll: c_int,
    events: *mut EpollEvent,
    room: c_int,
    timeout: c_int,
    mask: *const SigSet,
) -> c_int {
    crate::pthread::testcancel();
    errno::status(unsafe { wait(epoll, events, room, milliseconds(timeout).as_ref(), mask) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn epoll_wait(epoll: c_int, events: *mut EpollEvent, room: c_int, timeout: c_int) -> c_int {
    unsafe { epoll_pwait(epoll, events, room, timeout, ptr::null()) }
}
