use alloc::vec::Vec;
use core::ffi::{c_int, c_uint, c_void};
use core::mem::size_of;
use core::ptr;

use hxproto::net::OPTION_LINGER;
use hxproto::vfs::{
    self, IO_BYTES, KIND_SOCKET, LocalName, PATH_BYTES, PIPE_BYTES, READY_READ, READY_WRITE, SHUT_READ, SHUT_WRITE,
    SOCKET_DATAGRAM, SOCKET_PACKET, SOCKET_STREAM,
};
use hxproto::{Bytes, Cap};
use hxrt::sys::abi::CPtr;

use crate::errno::{
    self, EAFNOSUPPORT, EAGAIN, EBADF, EDOM, EFAULT, EINVAL, EMSGSIZE, ENAMETOOLONG, ENOENT, ENOPROTOOPT, ENOTSOCK,
    EOPNOTSUPP, EPIPE, EPROTONOSUPPORT, Errno,
};
use crate::event::{self, Direction};
use crate::fcntl::{AT_FDCWD, MESSAGES, O_NONBLOCK, O_RDWR, directory_of};
use crate::interrupt;
use crate::park;
use crate::poll::{self, POLLIN, POLLOUT, PollFd};
use crate::state::{self, Fd};
use crate::time::{Timespec, Timeval};
use crate::uio::Iovec;

use super::AF_UNIX;
use super::message::{self, Arrival, Origin, Target};

use super::inet::{self, SOCK_DGRAM, SOCK_STREAM};

const SOCK_SEQPACKET: c_int = 5;
const NANOS_PER_MICRO: u64 = 1000;
const MICROS_PER_SECOND: u64 = 1_000_000;
const CROWDED_PAUSE_NS: i64 = 1_000_000;
const SOCK_TYPE_MASK: c_int = 0xf;
const SOCK_CLOEXEC: c_int = 0x1000_0000;
const SOCK_NONBLOCK: c_int = 0x2000_0000;
const SOCK_FLAGS: c_int = SOCK_CLOEXEC | SOCK_NONBLOCK;

pub const SOL_SOCKET: c_int = 0xffff;
pub const SO_ACCEPTCONN: c_int = 0x0002;
pub const SO_REUSEADDR: c_int = 0x0004;
pub const SO_KEEPALIVE: c_int = 0x0008;
pub const SO_SNDBUF: c_int = 0x1001;
pub const SO_RCVBUF: c_int = 0x1002;
pub const SO_BROADCAST: c_int = 0x0020;
const SO_LINGER: c_int = 0x0080;
const SO_SNDTIMEO: c_int = 0x1005;
const SO_RCVTIMEO: c_int = 0x1006;
const SO_DOMAIN: c_int = 0x1019;
const SO_ERROR: c_int = 0x1007;
const SO_TYPE: c_int = 0x1008;
const SCM_RIGHTS: c_int = 0x01;

const MSG_PEEK: c_int = 0x2;
const MSG_TRUNC: c_int = 0x10;
const MSG_WAITALL: c_int = 0x40;
const MSG_DONTWAIT: c_int = 0x80;
const MSG_WAITFORONE: c_int = 0x8_0000;
const MSG_NOSIGNAL: c_int = 0x2_0000;
const MSG_CMSG_CLOEXEC: c_int = 0x4_0000;
const SEND_FLAGS: c_int = MSG_DONTWAIT | MSG_NOSIGNAL;
const RECEIVE_FLAGS: c_int = MSG_PEEK | MSG_DONTWAIT | MSG_WAITALL | MSG_CMSG_CLOEXEC;

const SHUT_RD: c_int = 0;
const SHUT_WR: c_int = 1;
const SHUT_RDWR: c_int = 2;

const PATH_OFFSET: usize = 2;
const SUN_PATH: usize = 104;
const MAX_RIGHTS: usize = 253;

#[repr(C)]
struct MessageHeader {
    name: *mut c_void,
    name_length: u32,
    vectors: *mut Iovec,
    vector_count: c_int,
    control: *mut c_void,
    control_length: u32,
    flags: c_int,
}

#[repr(C)]
struct ControlHeader {
    length: u32,
    level: c_int,
    kind: c_int,
}

const fn control_align(n: usize) -> usize {
    (n + size_of::<usize>() - 1) & !(size_of::<usize>() - 1)
}

const CONTROL_DATA: usize = control_align(size_of::<ControlHeader>());

const fn control_length(data: usize) -> usize {
    CONTROL_DATA + data
}

const fn control_space(data: usize) -> usize {
    CONTROL_DATA + control_align(data)
}

fn handle_of(fd: c_int) -> Result<Fd, Errno> {
    state::lock()?.fd(fd)
}

pub(crate) struct Socket {
    fd: c_int,
    pub entry: Fd,
    pub inet: bool,
}

impl Socket {
    fn waits(&self, flags: c_int) -> bool {
        flags & MSG_DONTWAIT == 0 && self.entry.status & O_NONBLOCK == 0
    }

    const fn has_messages(&self) -> bool {
        self.entry.status & MESSAGES != 0
    }

    const fn patience(&self, direction: Direction) -> u64 {
        match direction {
            Direction::Read => self.entry.patience.receive_us,
            Direction::Write => self.entry.patience.send_us,
        }
    }

    fn wait_ready(&self, direction: Direction, deadline: Option<u64>) -> Result<(), Errno> {
        let mut entries = [PollFd {
            fd: self.fd,
            events: match direction {
                Direction::Read => POLLIN,
                Direction::Write => POLLOUT,
            },
            revents: 0,
        }];
        match poll::wait_until(&mut entries, deadline, false, None)? {
            0 => Err(Errno(EAGAIN)),
            _ => Ok(()),
        }
    }

    pub(crate) fn repeatedly<T>(
        &self,
        direction: Direction,
        flags: c_int,
        mut attempt: impl FnMut() -> Result<T, Errno>,
    ) -> Result<T, Errno> {
        let deadline = match self.patience(direction) {
            0 => None,
            us => Some(park::deadline_after_ns(us.saturating_mul(NANOS_PER_MICRO))),
        };
        loop {
            match attempt() {
                Err(Errno(EAGAIN)) if self.waits(flags) => {}
                outcome => return outcome,
            }
            self.wait_ready(direction, deadline)?;
            if direction == Direction::Write && self.has_messages() {
                crate::time::pause(CROWDED_PAUSE_NS)?;
                if deadline.is_some_and(|d| hxrt::time::ticks() >= d) {
                    return Err(Errno(EAGAIN));
                }
            }
        }
    }

    pub(crate) fn patiently<T>(
        &self,
        direction: Direction,
        flags: c_int,
        mut attempt: impl FnMut(bool) -> Result<T, Errno>,
    ) -> Result<T, Errno> {
        match (self.waits(flags), self.patience(direction)) {
            (false, _) => attempt(false),
            (true, 0) => interrupt::until_done(self.entry.file, ready_event(direction), attempt),
            (true, _) => self.repeatedly(direction, flags, || attempt(false)),
        }
    }
}

const fn ready_event(direction: Direction) -> u16 {
    match direction {
        Direction::Read => READY_READ,
        Direction::Write => READY_WRITE,
    }
}

fn socket_of(fd: c_int) -> Result<Socket, Errno> {
    let entry = handle_of(fd)?;
    let stat = state::file(entry.file).stat()?;
    match stat.kind {
        KIND_SOCKET => Ok(Socket {
            fd,
            inet: inet::is_inet(&stat),
            entry,
        }),
        _ => Err(Errno(ENOTSOCK)),
    }
}

fn carries_messages(cap: CPtr) -> Result<bool, Errno> {
    let stat = state::file(cap).stat()?;
    match (stat.kind, inet::is_inet(&stat)) {
        (KIND_SOCKET, true) => inet::is_datagram(cap),
        (KIND_SOCKET, false) => Ok(state::file(cap).socket_kind()?.0 != SOCKET_STREAM),
        _ => Ok(false),
    }
}

fn install(cap: CPtr, cloexec: bool, nonblocking: bool) -> Result<c_int, Errno> {
    let messages = match carries_messages(cap) {
        Ok(true) => MESSAGES,
        Ok(false) => 0,
        Err(e) => {
            state::release(cap);
            return Err(e);
        }
    };
    let fd = Fd::new(
        cap,
        O_RDWR | messages | if nonblocking { O_NONBLOCK } else { 0 },
        cloexec,
    );
    let inserted = state::lock().and_then(|mut s| s.insert(0, fd));
    if inserted.is_err() {
        state::release(cap);
    }
    inserted
}

fn creation_flags(kind: c_int) -> Result<(bool, bool), Errno> {
    if kind & !(SOCK_TYPE_MASK | SOCK_FLAGS) != 0 {
        return Err(Errno(EINVAL));
    }
    Ok((kind & SOCK_CLOEXEC != 0, kind & SOCK_NONBLOCK != 0))
}

fn local_kind(family: c_int, kind: c_int, protocol: c_int) -> Result<u8, Errno> {
    if family != AF_UNIX {
        return Err(Errno(EAFNOSUPPORT));
    }
    match (kind & SOCK_TYPE_MASK, protocol) {
        (SOCK_STREAM, 0) => Ok(SOCKET_STREAM),
        (SOCK_DGRAM, 0) => Ok(SOCKET_DATAGRAM),
        (SOCK_SEQPACKET, 0) => Ok(SOCKET_PACKET),
        _ => Err(Errno(EPROTONOSUPPORT)),
    }
}

fn root() -> Result<vfs::Client, Errno> {
    Ok(state::file(state::lock()?.files()?.root))
}

fn adopt(cap: Cap) -> Result<CPtr, Errno> {
    Ok(vfs::handle(cap).map_err(Errno::from)?.endpoint().0)
}

fn make_socket(family: c_int, kind: c_int, protocol: c_int) -> Result<c_int, Errno> {
    if family == AF_UNIX {
        let wire = local_kind(family, kind, protocol)?;
        let (cloexec, nonblocking) = creation_flags(kind)?;
        let cap = adopt(root()?.socket_of_kind(wire)?)?;
        return install(cap, cloexec, nonblocking);
    }
    let (cloexec, nonblocking) = creation_flags(kind)?;
    let cap = inet::open(family, kind & SOCK_TYPE_MASK, protocol)?;
    install(cap, cloexec, nonblocking)
}

#[unsafe(no_mangle)]
pub extern "C" fn socket(family: c_int, kind: c_int, protocol: c_int) -> c_int {
    errno::status(make_socket(family, kind, protocol))
}

fn make_pair(family: c_int, kind: c_int, protocol: c_int, out: *mut c_int) -> Result<c_int, Errno> {
    if out.is_null() {
        return Err(Errno(EFAULT));
    }
    let wire = local_kind(family, kind, protocol)?;
    let (cloexec, nonblocking) = creation_flags(kind)?;
    let (a, b) = root()?.socket_pair_of_kind(wire)?;
    let (a, b) = (adopt(a)?, adopt(b)?);
    let first = match install(a, cloexec, nonblocking) {
        Ok(fd) => fd,
        Err(e) => {
            state::release(b);
            return Err(e);
        }
    };
    let second = match install(b, cloexec, nonblocking) {
        Ok(fd) => fd,
        Err(e) => {
            let _ = crate::unistd::close(first);
            return Err(e);
        }
    };
    unsafe {
        out.write(first);
        out.add(1).write(second);
    }
    Ok(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn socketpair(family: c_int, kind: c_int, protocol: c_int, out: *mut c_int) -> c_int {
    errno::status(make_pair(family, kind, protocol, out))
}

fn address_path(address: *const c_void, length: u32) -> Result<Bytes<PATH_BYTES>, Errno> {
    let length = length as usize;
    if address.is_null() {
        return Err(Errno(EFAULT));
    }
    if length <= PATH_OFFSET || length > PATH_OFFSET + SUN_PATH {
        return Err(Errno(EINVAL));
    }
    let raw = unsafe { core::slice::from_raw_parts(address.cast::<u8>(), length) };
    if c_int::from(raw[1]) != AF_UNIX {
        return Err(Errno(EAFNOSUPPORT));
    }
    let path = &raw[PATH_OFFSET..];
    let path = &path[..path.iter().position(|&b| b == 0).unwrap_or(path.len())];
    if path.is_empty() {
        return Err(Errno(ENOENT));
    }
    Bytes::from_slice(path).ok_or(Errno(ENAMETOOLONG))
}

fn bind_to(fd: c_int, address: *const c_void, length: u32) -> Result<c_int, Errno> {
    let Socket { entry, inet, .. } = socket_of(fd)?;
    if inet {
        inet::bind(entry.file, inet::read_address(address, length)?)?;
        return Ok(0);
    }
    let path = address_path(address, length)?;
    let base = state::file(directory_of(AT_FDCWD)?);
    base.bind_socket(Cap::Slot(entry.file), path, crate::perm::masked(0o777))?;
    Ok(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn bind(fd: c_int, address: *const c_void, length: u32) -> c_int {
    errno::status(bind_to(fd, address, length))
}

fn connect_to(fd: c_int, address: *const c_void, length: u32) -> Result<c_int, Errno> {
    let socket = socket_of(fd)?;
    if socket.inet {
        let address = inet::read_address(address, length)?;
        let file = socket.entry.file;
        if !socket.waits(0) || !interrupt::may_happen() {
            inet::connect(file, address, socket.waits(0))?;
            return Ok(0);
        }
        return match inet::connect(file, address, false) {
            Err(Errno(errno::EINPROGRESS)) => {
                socket.wait_ready(Direction::Write, None)?;
                match inet_option_value(file, SO_ERROR)? {
                    0 => Ok(0),
                    error => Err(Errno(error)),
                }
            }
            connected => connected.map(|()| 0),
        };
    }
    let entry = socket.entry;
    let path = address_path(address, length)?;
    let base = state::file(directory_of(AT_FDCWD)?);
    base.connect_socket(Cap::Slot(entry.file), path)?;
    Ok(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn connect(fd: c_int, address: *const c_void, length: u32) -> c_int {
    crate::pthread::testcancel();
    errno::status(connect_to(fd, address, length))
}

fn start_listening(fd: c_int, backlog: c_int) -> Result<c_int, Errno> {
    let Socket { entry, inet, .. } = socket_of(fd)?;
    match inet {
        true => inet::socket(entry.file).listen(backlog.max(0) as u32)?,
        false => state::file(entry.file).listen(backlog.max(0) as u32)?,
    }
    Ok(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn listen(fd: c_int, backlog: c_int) -> c_int {
    errno::status(start_listening(fd, backlog))
}

fn write_local(name: &LocalName, address: *mut c_void, length: *mut u32) {
    if address.is_null() || length.is_null() {
        return;
    }
    let room = unsafe { length.read() } as usize;
    let name = name.as_slice();
    let mut raw = [0u8; PATH_OFFSET + SUN_PATH + 1];
    let full = match name.len() {
        0 => PATH_OFFSET,
        n => PATH_OFFSET + n + 1,
    };
    raw[0] = full as u8;
    raw[1] = AF_UNIX as u8;
    raw[PATH_OFFSET..PATH_OFFSET + name.len()].copy_from_slice(name);
    unsafe {
        ptr::copy_nonoverlapping(raw.as_ptr(), address.cast::<u8>(), room.min(full));
        length.write(full as u32);
    }
}

fn write_origin(from: &Origin, address: *mut c_void, length: *mut u32) {
    match from {
        Origin::Unknown => write_local(&LocalName::new(), address, length),
        Origin::Internet(a) => inet::write_address(a, address, length),
        Origin::Local(name) => write_local(name, address, length),
    }
}

fn accept_one(fd: c_int, address: *mut c_void, length: *mut u32, flags: c_int) -> Result<c_int, Errno> {
    if flags & !SOCK_FLAGS != 0 {
        return Err(Errno(EINVAL));
    }
    let socket = socket_of(fd)?;
    if socket.inet {
        let (cap, peer) = socket.patiently(Direction::Read, 0, |wait| inet::accept(socket.entry.file, wait))?;
        let accepted = install(cap, flags & SOCK_CLOEXEC != 0, flags & SOCK_NONBLOCK != 0)?;
        inet::write_address(&peer, address, length);
        return Ok(accepted);
    }
    let cap = socket.patiently(Direction::Read, 0, |wait| {
        let accepted = state::file(socket.entry.file).accept_connection(wait)?;
        Ok(accepted.endpoint().0)
    })?;
    let name = state::file(cap).socket_name(true).unwrap_or_default();
    let accepted = install(cap, flags & SOCK_CLOEXEC != 0, flags & SOCK_NONBLOCK != 0)?;
    write_local(&name, address, length);
    Ok(accepted)
}

fn accept_on(fd: c_int, address: *mut c_void, length: *mut u32, flags: c_int) -> Result<c_int, Errno> {
    let accepted = accept_one(fd, address, length, flags);
    if let Err(e) = accepted {
        let _ = event::transferred(fd, Direction::Read, 1, Err(e));
    }
    accepted
}

#[unsafe(no_mangle)]
pub extern "C" fn accept(fd: c_int, address: *mut c_void, length: *mut u32) -> c_int {
    crate::pthread::testcancel();
    errno::status(accept_on(fd, address, length, 0))
}

#[unsafe(no_mangle)]
pub extern "C" fn accept4(fd: c_int, address: *mut c_void, length: *mut u32, flags: c_int) -> c_int {
    crate::pthread::testcancel();
    errno::status(accept_on(fd, address, length, flags))
}

fn shut(fd: c_int, how: c_int) -> Result<c_int, Errno> {
    let wire = match how {
        SHUT_RD => SHUT_READ,
        SHUT_WR => SHUT_WRITE,
        SHUT_RDWR => SHUT_READ | SHUT_WRITE,
        _ => return Err(Errno(EINVAL)),
    };
    let entry = socket_of(fd)?.entry;
    state::file(entry.file).shutdown(wire)?;
    Ok(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn shutdown(fd: c_int, how: c_int) -> c_int {
    errno::status(shut(fd, how))
}

fn name_of(fd: c_int, address: *mut c_void, length: *mut u32, peer: bool) -> Result<c_int, Errno> {
    let Socket { entry, inet, .. } = socket_of(fd)?;
    if address.is_null() || length.is_null() {
        return Err(Errno(EFAULT));
    }
    if inet {
        let socket = inet::socket(entry.file);
        let name = match peer {
            true => socket.peer_address()?,
            false => socket.local_address()?,
        };
        inet::write_address(&name, address, length);
        return Ok(0);
    }
    write_local(&state::file(entry.file).socket_name(peer)?, address, length);
    Ok(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn getsockname(fd: c_int, address: *mut c_void, length: *mut u32) -> c_int {
    errno::status(name_of(fd, address, length, false))
}

#[unsafe(no_mangle)]
pub extern "C" fn getpeername(fd: c_int, address: *mut c_void, length: *mut u32) -> c_int {
    errno::status(name_of(fd, address, length, true))
}

fn peer_identity(fd: c_int, uid: *mut u32, gid: *mut u32) -> Result<c_int, Errno> {
    let Socket { entry, inet, .. } = socket_of(fd)?;
    if inet {
        return Err(Errno(EOPNOTSUPP));
    }
    if uid.is_null() || gid.is_null() {
        return Err(Errno(EFAULT));
    }
    let peer = state::file(entry.file).peer_credentials()?;
    unsafe {
        uid.write(peer.euid);
        gid.write(peer.egid);
    }
    Ok(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn getpeereid(fd: c_int, uid: *mut u32, gid: *mut u32) -> c_int {
    errno::status(peer_identity(fd, uid, gid))
}

fn inet_option_value(cap: CPtr, name: c_int) -> Result<c_int, Errno> {
    let socket = inet::socket(cap);
    match name {
        SO_TYPE => Ok(match socket.kind()? {
            hxproto::net::STREAM => SOCK_STREAM,
            _ => SOCK_DGRAM,
        }),
        SO_ERROR => {
            use hxproto::Status;
            let code = socket.take_error()? as usize;
            Ok(hxproto::net::Error::from_code(code).map_or(0, |e| Errno::from(e).0))
        }
        SO_DOMAIN => Ok(match socket.local_address()?.family {
            hxproto::net::FAMILY_V6 => super::AF_INET6,
            _ => super::AF_INET,
        }),
        _ => Err(Errno(ENOPROTOOPT)),
    }
}

fn local_option_value(cap: CPtr, name: c_int) -> Result<c_int, Errno> {
    let (kind, listening) = state::file(cap).socket_kind()?;
    match name {
        SO_TYPE => Ok(match kind {
            SOCKET_DATAGRAM => SOCK_DGRAM,
            SOCKET_PACKET => SOCK_SEQPACKET,
            _ => SOCK_STREAM,
        }),
        SO_ACCEPTCONN => Ok(listening.into()),
        SO_DOMAIN => Ok(AF_UNIX),
        _ => common_option_value(name),
    }
}

fn common_option_value(name: c_int) -> Result<c_int, Errno> {
    match name {
        SO_ERROR | SO_REUSEADDR | SO_KEEPALIVE | SO_BROADCAST => Ok(0),
        SO_SNDBUF | SO_RCVBUF => Ok(PIPE_BYTES as c_int),
        _ => Err(Errno(ENOPROTOOPT)),
    }
}

#[repr(C)]
struct Linger {
    enabled: c_int,
    seconds: c_int,
}

fn get_linger(entry: &Fd, inet: bool, value: *mut c_void, length: *mut u32) -> Result<c_int, Errno> {
    if (unsafe { length.read() } as usize) < size_of::<Linger>() {
        return Err(Errno(EINVAL));
    }
    let wire = match inet {
        true => inet::socket(entry.file).option(OPTION_LINGER)?,
        false => 0,
    };
    let shown = Linger {
        enabled: c_int::from(wire != 0),
        seconds: wire.saturating_sub(1) as c_int,
    };
    unsafe {
        value.cast::<Linger>().write_unaligned(shown);
        length.write(size_of::<Linger>() as u32);
    }
    Ok(0)
}

fn set_linger(entry: &Fd, inet: bool, value: *const c_void, length: u32) -> Result<c_int, Errno> {
    if (length as usize) < size_of::<Linger>() {
        return Err(Errno(EINVAL));
    }
    let wanted = unsafe { value.cast::<Linger>().read_unaligned() };
    let seconds = u32::try_from(wanted.seconds).map_err(|_| Errno(EINVAL))?;
    if inet {
        let wire = if wanted.enabled != 0 { seconds + 1 } else { 0 };
        inet::socket(entry.file).set_option(OPTION_LINGER, wire)?;
    }
    Ok(0)
}

fn get_option(fd: c_int, level: c_int, name: c_int, value: *mut c_void, length: *mut u32) -> Result<c_int, Errno> {
    let Socket { entry, inet, .. } = socket_of(fd)?;
    if value.is_null() || length.is_null() {
        return Err(Errno(EFAULT));
    }
    let room = unsafe { length.read() } as usize;
    if level == SOL_SOCKET && matches!(name, SO_RCVTIMEO | SO_SNDTIMEO) {
        let us = match name {
            SO_RCVTIMEO => entry.patience.receive_us,
            _ => entry.patience.send_us,
        };
        let shown = Timeval {
            tv_sec: (us / MICROS_PER_SECOND) as i64,
            tv_usec: (us % MICROS_PER_SECOND) as i64,
        };
        if room < size_of::<Timeval>() {
            return Err(Errno(EINVAL));
        }
        unsafe {
            value.cast::<Timeval>().write_unaligned(shown);
            length.write(size_of::<Timeval>() as u32);
        }
        return Ok(0);
    }
    if level == SOL_SOCKET && name == SO_LINGER {
        return get_linger(&entry, inet, value, length);
    }
    if room < size_of::<c_int>() {
        return Err(Errno(EINVAL));
    }
    let v = match (inet, level) {
        (true, SOL_SOCKET) if matches!(name, SO_TYPE | SO_ERROR | SO_DOMAIN) => inet_option_value(entry.file, name)?,
        (true, _) => inet::option_value(entry.file, level, name)?,
        (false, SOL_SOCKET) => local_option_value(entry.file, name)?,
        (false, _) => return Err(Errno(ENOPROTOOPT)),
    };
    unsafe {
        value.cast::<c_int>().write_unaligned(v);
        length.write(size_of::<c_int>() as u32);
    }
    Ok(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn getsockopt(fd: c_int, level: c_int, name: c_int, value: *mut c_void, length: *mut u32) -> c_int {
    errno::status(get_option(fd, level, name, value, length))
}

fn set_patience(fd: c_int, name: c_int, value: *const c_void, length: u32) -> Result<c_int, Errno> {
    if (length as usize) < size_of::<Timeval>() {
        return Err(Errno(EINVAL));
    }
    let wanted = unsafe { value.cast::<Timeval>().read_unaligned() };
    let seconds = u64::try_from(wanted.tv_sec).map_err(|_| Errno(EDOM))?;
    let micros = u64::try_from(wanted.tv_usec)
        .ok()
        .filter(|&us| us < MICROS_PER_SECOND)
        .ok_or(Errno(EDOM))?;
    let total = seconds.saturating_mul(MICROS_PER_SECOND).saturating_add(micros);
    state::lock()?.change_description(fd, |entry| match name {
        SO_RCVTIMEO => entry.patience.receive_us = total,
        _ => entry.patience.send_us = total,
    })?;
    Ok(0)
}

fn set_option(fd: c_int, level: c_int, name: c_int, value: *const c_void, length: u32) -> Result<c_int, Errno> {
    let Socket { entry, inet, .. } = socket_of(fd)?;
    if value.is_null() || (length as usize) < size_of::<c_int>() {
        return Err(Errno(EINVAL));
    }
    if level == SOL_SOCKET && matches!(name, SO_RCVTIMEO | SO_SNDTIMEO) {
        return set_patience(fd, name, value, length);
    }
    if level == SOL_SOCKET && name == SO_LINGER {
        return set_linger(&entry, inet, value, length);
    }
    let requested = unsafe { value.cast::<c_int>().read_unaligned() };
    if inet {
        inet::option(entry.file, level, name, requested)?;
        return Ok(0);
    }
    if level != SOL_SOCKET {
        return Err(Errno(ENOPROTOOPT));
    }
    match name {
        SO_REUSEADDR | SO_KEEPALIVE | SO_SNDBUF | SO_RCVBUF | SO_BROADCAST => Ok(0),
        _ => Err(Errno(ENOPROTOOPT)),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn setsockopt(fd: c_int, level: c_int, name: c_int, value: *const c_void, length: u32) -> c_int {
    errno::status(set_option(fd, level, name, value, length))
}

fn send_any(socket: &Socket, data: &[u8], to: Target, flags: c_int) -> Result<isize, Errno> {
    let sent = match socket.has_messages() {
        true => message::send(socket, data, &to, flags),
        false => send_bytes(socket, data, flags),
    };
    if sent == Err(Errno(EPIPE)) && flags & MSG_NOSIGNAL == 0 {
        crate::signal::broken_pipe();
    }
    sent.map(|n| n as isize)
}

fn send_bytes(socket: &Socket, data: &[u8], flags: c_int) -> Result<usize, Errno> {
    let file = state::file(socket.entry.file);
    let mut done = 0;
    while done < data.len() {
        let end = data.len().min(done + IO_BYTES);
        let wire = Bytes::from_slice(&data[done..end]).ok_or(Errno(EINVAL))?;
        let sent = socket.patiently(Direction::Write, flags, |wait| {
            let sent = if wait { file.write(wire) } else { file.write_now(wire) };
            sent.map_err(Errno::from)
        });
        match sent {
            Ok(0) => break,
            Ok(n) => done += n as usize,
            Err(_) if done > 0 => break,
            Err(e) => return Err(e),
        }
    }
    Ok(done)
}

fn receive_any(socket: &Socket, out: &mut [u8], flags: c_int) -> Result<Arrival, Errno> {
    let peek = flags & MSG_PEEK != 0;
    if socket.has_messages() {
        return message::receive(socket, out, peek, flags);
    }
    let copied = match peek {
        true => socket.repeatedly(Direction::Read, flags, || peek_bytes(socket, out))?,
        false => receive_bytes(socket, out, flags)?,
    };
    let from = match socket.inet {
        true => inet::socket(socket.entry.file)
            .peer_address()
            .map_or(Origin::Unknown, Origin::Internet),
        false => Origin::Unknown,
    };
    Ok(Arrival {
        copied,
        total: copied,
        from,
    })
}

fn receive_on(socket: &Socket, out: &mut [u8], flags: c_int) -> Result<Arrival, Errno> {
    let received = receive_any(socket, out, flags);
    let outcome = received.as_ref().map(|a| a.copied as isize).map_err(|e| *e);
    let _ = event::transferred(socket.fd, Direction::Read, out.len(), outcome);
    received
}

fn peek_bytes(socket: &Socket, out: &mut [u8]) -> Result<usize, Errno> {
    let mut seen = 0;
    while seen < out.len() {
        let (offset, count) = (seen as u32, (out.len() - seen).min(IO_BYTES) as u32);
        let part = match socket.inet {
            true => inet::socket(socket.entry.file).peek(offset, count).map_err(Errno::from),
            false => state::file(socket.entry.file).peek(offset, count).map_err(Errno::from),
        };
        let part = match part {
            Err(_) if seen > 0 => break,
            other => other?,
        };
        let part = part.as_slice();
        if part.is_empty() {
            break;
        }
        out[seen..seen + part.len()].copy_from_slice(part);
        seen += part.len();
    }
    Ok(seen)
}

fn receive_bytes(socket: &Socket, out: &mut [u8], flags: c_int) -> Result<usize, Errno> {
    let file = state::file(socket.entry.file);
    let whole = flags & MSG_WAITALL != 0;
    let mut filled = 0;
    while filled < out.len() {
        let wanted = (out.len() - filled).min(IO_BYTES) as u32;
        let more = if filled > 0 && !whole {
            flags | MSG_DONTWAIT
        } else {
            flags
        };
        let got = socket.patiently(Direction::Read, more, |wait| {
            let got = if wait { file.read(wanted) } else { file.read_now(wanted) };
            got.map_err(Errno::from)
        });
        let got = match got {
            Err(_) if filled > 0 => break,
            other => other?,
        };
        let got = got.as_slice();
        if got.is_empty() {
            break;
        }
        out[filled..filled + got.len()].copy_from_slice(got);
        filled += got.len();
    }
    Ok(filled)
}

pub fn read_socket(fd: c_int, out: &mut [u8]) -> Result<isize, Errno> {
    let arrival = receive_any(&socket_of(fd)?, out, 0)?;
    Ok(arrival.copied as isize)
}

pub fn write_socket(fd: c_int, data: &[u8]) -> Result<isize, Errno> {
    send_any(&socket_of(fd)?, data, Target::Peer, MSG_NOSIGNAL)
}

fn target_of(socket: &Socket, name: *const c_void, length: u32) -> Result<Target, Errno> {
    if name.is_null() || length == 0 {
        return Ok(Target::Peer);
    }
    if socket.inet {
        return Ok(Target::Internet(inet::read_address(name, length)?));
    }
    if !socket.has_messages() {
        return Err(Errno(errno::EISCONN));
    }
    let path = address_path(name, length)?;
    let path = LocalName::from_slice(path.as_slice()).ok_or(Errno(ENAMETOOLONG))?;
    Ok(Target::Local(directory_of(AT_FDCWD)?, path))
}

fn data_of<'a>(data: *const c_void, length: usize) -> Result<&'a [u8], Errno> {
    match (length, data.is_null()) {
        (0, _) => Ok(&[]),
        (_, true) => Err(Errno(EFAULT)),
        _ => Ok(unsafe { core::slice::from_raw_parts(data.cast::<u8>(), length) }),
    }
}

fn send_to(
    fd: c_int,
    data: *const c_void,
    length: usize,
    flags: c_int,
    to: *const c_void,
    to_length: u32,
) -> Result<isize, Errno> {
    if flags & !SEND_FLAGS != 0 {
        return Err(Errno(EOPNOTSUPP));
    }
    let socket = socket_of(fd)?;
    let target = target_of(&socket, to, to_length)?;
    let sent = send_any(&socket, data_of(data, length)?, target, flags);
    event::transferred(fd, Direction::Write, length, sent)
}

fn receive_from(
    fd: c_int,
    data: *mut c_void,
    length: usize,
    flags: c_int,
    from: *mut c_void,
    from_length: *mut u32,
) -> Result<isize, Errno> {
    if flags & !RECEIVE_FLAGS != 0 {
        return Err(Errno(EOPNOTSUPP));
    }
    let socket = socket_of(fd)?;
    if length == 0 && !socket.has_messages() {
        return Ok(0);
    }
    let out = match (length, data.is_null()) {
        (0, _) => &mut [],
        (_, true) => return Err(Errno(EFAULT)),
        _ => unsafe { core::slice::from_raw_parts_mut(data.cast::<u8>(), length) },
    };
    let arrival = receive_on(&socket, out, flags)?;
    write_origin(&arrival.from, from, from_length);
    Ok(arrival.copied as isize)
}

#[unsafe(no_mangle)]
pub extern "C" fn send(fd: c_int, data: *const c_void, length: usize, flags: c_int) -> isize {
    crate::pthread::testcancel();
    errno::size(send_to(fd, data, length, flags, ptr::null(), 0))
}

#[unsafe(no_mangle)]
pub extern "C" fn recv(fd: c_int, data: *mut c_void, length: usize, flags: c_int) -> isize {
    crate::pthread::testcancel();
    errno::size(receive_from(fd, data, length, flags, ptr::null_mut(), ptr::null_mut()))
}

#[unsafe(no_mangle)]
pub extern "C" fn sendto(
    fd: c_int,
    data: *const c_void,
    length: usize,
    flags: c_int,
    address: *const c_void,
    address_length: u32,
) -> isize {
    crate::pthread::testcancel();
    errno::size(send_to(fd, data, length, flags, address, address_length))
}

#[unsafe(no_mangle)]
pub extern "C" fn recvfrom(
    fd: c_int,
    data: *mut c_void,
    length: usize,
    flags: c_int,
    address: *mut c_void,
    address_length: *mut u32,
) -> isize {
    crate::pthread::testcancel();
    errno::size(receive_from(fd, data, length, flags, address, address_length))
}

fn vectors<'a>(message: &MessageHeader) -> Result<&'a [Iovec], Errno> {
    let count = usize::try_from(message.vector_count).map_err(|_| Errno(EMSGSIZE))?;
    match (count, message.vectors.is_null()) {
        (0, _) => Ok(&[]),
        (n, false) if n <= crate::uio::IOV_MAX => Ok(unsafe { core::slice::from_raw_parts(message.vectors, n) }),
        (_, true) => Err(Errno(EFAULT)),
        _ => Err(Errno(EMSGSIZE)),
    }
}

fn rights_in(message: &MessageHeader) -> Result<Vec<c_int>, Errno> {
    let total = message.control_length as usize;
    if total == 0 {
        return Ok(Vec::new());
    }
    if message.control.is_null() {
        return Err(Errno(EFAULT));
    }
    let control = unsafe { core::slice::from_raw_parts(message.control.cast::<u8>(), total) };
    let mut rights = Vec::new();
    let mut at = 0;
    while at + size_of::<ControlHeader>() <= total {
        let header = unsafe { control.as_ptr().add(at).cast::<ControlHeader>().read_unaligned() };
        let length = header.length as usize;
        if length < CONTROL_DATA || at + length > total {
            return Err(Errno(EINVAL));
        }
        if header.level != SOL_SOCKET || header.kind != SCM_RIGHTS {
            return Err(Errno(EINVAL));
        }
        let data = &control[at + CONTROL_DATA..at + length];
        rights.extend(
            data.as_chunks::<{ size_of::<c_int>() }>()
                .0
                .iter()
                .map(|&b| c_int::from_ne_bytes(b)),
        );
        at += control_align(length);
    }
    match rights.len() <= MAX_RIGHTS {
        true => Ok(rights),
        false => Err(Errno(EINVAL)),
    }
}

fn send_message(fd: c_int, message: *const c_void, flags: c_int) -> Result<isize, Errno> {
    if message.is_null() {
        return Err(Errno(EFAULT));
    }
    if flags & !SEND_FLAGS != 0 {
        return Err(Errno(EOPNOTSUPP));
    }
    let message = unsafe { &*message.cast::<MessageHeader>() };
    let socket = socket_of(fd)?;
    let target = target_of(&socket, message.name, message.name_length)?;
    let rights: Vec<Fd> = rights_in(message)?
        .into_iter()
        .map(|n| handle_of(n).map_err(|_| Errno(EBADF)))
        .collect::<Result<_, _>>()?;
    let mut data = Vec::new();
    for v in vectors(message)? {
        data.extend_from_slice(data_of(v.iov_base, v.iov_len)?);
    }
    if socket.inet && !rights.is_empty() {
        return Err(Errno(EINVAL));
    }
    for right in &rights {
        state::file(socket.entry.file).send_right(Cap::Slot(right.file))?;
    }
    let sent = send_any(&socket, &data, target, flags);
    event::transferred(fd, Direction::Write, data.len(), sent)
}

#[unsafe(no_mangle)]
pub extern "C" fn sendmsg(fd: c_int, message: *const c_void, flags: c_int) -> isize {
    crate::pthread::testcancel();
    errno::size(send_message(fd, message, flags))
}

fn scatter(vectors: &[Iovec], data: &[u8]) {
    let mut rest = data;
    for v in vectors {
        if rest.is_empty() {
            break;
        }
        let n = v.iov_len.min(rest.len());
        unsafe { ptr::copy_nonoverlapping(rest.as_ptr(), v.iov_base.cast::<u8>(), n) };
        rest = &rest[n..];
    }
}

fn receive_rights(entry: &Fd, message: &mut MessageHeader, cloexec: bool) -> Result<(), Errno> {
    let room = (message.control_length as usize).saturating_sub(CONTROL_DATA) / size_of::<c_int>();
    message.control_length = 0;
    if message.control.is_null() || room == 0 {
        return Ok(());
    }
    let socket = state::file(entry.file);
    let mut fds = Vec::new();
    while fds.len() < room {
        let Some(cap) = socket.take_right()? else { break };
        fds.push(install(adopt(cap)?, cloexec, false)?);
    }
    if fds.is_empty() {
        return Ok(());
    }
    let data_length = fds.len() * size_of::<c_int>();
    let header = ControlHeader {
        length: control_length(data_length) as u32,
        level: SOL_SOCKET,
        kind: SCM_RIGHTS,
    };
    let base = message.control.cast::<u8>();
    unsafe {
        base.cast::<ControlHeader>().write_unaligned(header);
        for (i, fd) in fds.iter().enumerate() {
            base.add(CONTROL_DATA + i * size_of::<c_int>())
                .cast::<c_int>()
                .write_unaligned(*fd);
        }
    }
    message.control_length = control_space(data_length) as u32;
    Ok(())
}

fn receive_message(fd: c_int, message: *mut c_void, flags: c_int) -> Result<isize, Errno> {
    if message.is_null() {
        return Err(Errno(EFAULT));
    }
    if flags & !RECEIVE_FLAGS != 0 {
        return Err(Errno(EOPNOTSUPP));
    }
    let message = unsafe { &mut *message.cast::<MessageHeader>() };
    let socket = socket_of(fd)?;
    let vectors = vectors(message)?;
    let wanted: usize = vectors.iter().map(|v| v.iov_len).sum();
    let mut data = alloc::vec![0u8; wanted];
    let arrival = receive_on(&socket, &mut data, flags)?;
    let got = arrival.copied;
    scatter(vectors, &data[..got]);
    message.flags = if arrival.total > got { MSG_TRUNC } else { 0 };
    match (&arrival.from, message.name.is_null()) {
        (Origin::Unknown, _) | (_, true) => message.name_length = 0,
        (from, false) => write_origin(from, message.name, &mut message.name_length),
    }
    if socket.inet || flags & MSG_PEEK != 0 {
        message.control_length = 0;
    } else {
        receive_rights(&socket.entry, message, flags & MSG_CMSG_CLOEXEC != 0)?;
    }
    Ok(got as isize)
}

#[unsafe(no_mangle)]
pub extern "C" fn recvmsg(fd: c_int, message: *mut c_void, flags: c_int) -> isize {
    crate::pthread::testcancel();
    errno::size(receive_message(fd, message, flags))
}

#[repr(C)]
struct NumberedMessage {
    header: MessageHeader,
    length: c_uint,
}

fn numbered<'a>(messages: *mut c_void, count: c_uint) -> Result<&'a mut [NumberedMessage], Errno> {
    match (count, messages.is_null()) {
        (0, _) => Ok(&mut []),
        (_, true) => Err(Errno(EFAULT)),
        (n, false) => {
            let count = (n as usize).min(crate::uio::IOV_MAX);
            Ok(unsafe { core::slice::from_raw_parts_mut(messages.cast::<NumberedMessage>(), count) })
        }
    }
}

fn each_message(
    messages: *mut c_void,
    count: c_uint,
    mut transfer: impl FnMut(&mut MessageHeader, usize) -> Result<isize, Errno>,
) -> Result<c_int, Errno> {
    let mut done = 0;
    for entry in numbered(messages, count)? {
        match transfer(&mut entry.header, done) {
            Ok(n) => entry.length = n as c_uint,
            Err(_) if done > 0 => break,
            Err(e) => return Err(e),
        }
        done += 1;
    }
    Ok(done as c_int)
}

#[unsafe(no_mangle)]
pub extern "C" fn sendmmsg(fd: c_int, messages: *mut c_void, count: c_uint, flags: c_int) -> c_int {
    crate::pthread::testcancel();
    errno::status(each_message(messages, count, |header, _| {
        send_message(fd, (&raw const *header).cast(), flags)
    }))
}

#[unsafe(no_mangle)]
pub extern "C" fn recvmmsg(
    fd: c_int,
    messages: *mut c_void,
    count: c_uint,
    flags: c_int,
    timeout: *const Timespec,
) -> c_int {
    crate::pthread::testcancel();
    let deadline = match unsafe { timeout.as_ref() }.map(|t| t.to_ns()).transpose() {
        Ok(limit) => limit.map(|ns| park::deadline_after_ns(ns.max(0).cast_unsigned())),
        Err(e) => return errno::status(Err(e)),
    };
    let first = flags & !MSG_WAITFORONE;
    errno::status(each_message(messages, count, |header, done| {
        let late = deadline.is_some_and(|d| hxrt::time::ticks() >= d);
        if done > 0 && late {
            return Err(Errno(EAGAIN));
        }
        let rest = if done > 0 && flags & MSG_WAITFORONE != 0 {
            MSG_DONTWAIT
        } else {
            0
        };
        receive_message(fd, (&raw mut *header).cast(), first | rest)
    }))
}
