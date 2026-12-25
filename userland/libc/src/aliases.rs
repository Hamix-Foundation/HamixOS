use core::ffi::{CStr, c_char, c_int};

use hxproto::proc::{CONSOLE_TERMINAL, Error as ProcError, SELF};
use hxproto::vfs::Status;

use crate::errno::{EACCES, EBADF, ENOENT, ENXIO, Errno};
use crate::fcntl::{O_ACCMODE, O_CLOEXEC, O_NOCTTY, O_RDWR};
use crate::state;

const DESCRIPTORS: &[u8] = b"/dev/fd/";
const TERMINAL: &[u8] = b"/dev/tty";
const STREAMS: [&[u8]; 3] = [b"/dev/stdin", b"/dev/stdout", b"/dev/stderr"];

#[derive(Clone, Copy)]
pub enum Alias {
    Descriptor(c_int),
    Terminal,
}

fn number(digits: &[u8]) -> Option<c_int> {
    let text = core::str::from_utf8(digits).ok()?;
    let plain = text.bytes().all(|b| b.is_ascii_digit()) && (text.len() == 1 || !text.starts_with('0'));
    text.parse().ok().filter(|_| plain)
}

pub fn alias_of(name: *const c_char) -> Option<Alias> {
    if name.is_null() {
        return None;
    }
    let path = unsafe { CStr::from_ptr(name) }.to_bytes();
    if !path.starts_with(b"/dev/") {
        return None;
    }
    if path == TERMINAL {
        return Some(Alias::Terminal);
    }
    let stream = STREAMS.iter().position(|&stream| stream == path);
    let descriptor = stream
        .map(|n| n as c_int)
        .or_else(|| path.strip_prefix(DESCRIPTORS).and_then(number));
    descriptor.map(Alias::Descriptor)
}

fn allows(status: c_int, flags: c_int) -> bool {
    status & O_ACCMODE == O_RDWR || status & O_ACCMODE == flags & O_ACCMODE
}

fn copy_of(fd: c_int, flags: c_int) -> Result<c_int, Errno> {
    let status = state::lock()?.fd(fd).map_err(|_| Errno(ENOENT))?.status;
    match allows(status, flags) {
        true => crate::fcntl::duplicate_from(fd, 0, flags & O_CLOEXEC != 0),
        false => Err(Errno(EACCES)),
    }
}

fn is_ours(fd: c_int) -> Result<bool, Errno> {
    let client = crate::job::processes()?;
    let file = state::lock()?.fd(fd)?.file;
    let foreground = state::file(file).terminal_group()?;
    match client.session_of(foreground) {
        Ok(session) => Ok(session == client.session_of(SELF)?),
        Err(ProcError::NoChild) => Ok(true),
        Err(e) => Err(e.into()),
    }
}

fn leads_to(fd: &state::Fd, terminal: u32) -> bool {
    let file = state::file(fd.file);
    match terminal {
        _ if fd.queue.is_some() => false,
        CONSOLE_TERMINAL => file.terminal_get().is_ok() && file.terminal_number().is_err(),
        number => file.terminal_number() == Ok(number),
    }
}

fn already_open(terminal: u32, flags: c_int) -> Result<c_int, Errno> {
    let descriptors = state::lock()?.descriptors();
    let is_terminal = |fd: &state::Fd| allows(fd.status, flags) && leads_to(fd, terminal);
    let at = descriptors
        .iter()
        .position(|fd| fd.as_ref().is_some_and(is_terminal))
        .ok_or(Errno(EACCES))?;
    copy_of(at as c_int, flags)
}

fn open_terminal(flags: c_int) -> Result<c_int, Errno> {
    let terminal = crate::job::processes()?.session_terminal()?.ok_or(Errno(ENXIO))?;
    let opened = match terminal {
        CONSOLE_TERMINAL => Err(Errno(EACCES)),
        number => crate::pty::open_slave(number, flags | O_NOCTTY),
    };
    let fd = match opened {
        Err(Errno(EACCES)) => already_open(terminal, flags)?,
        opened => opened.map_err(|_| Errno(ENXIO))?,
    };
    match is_ours(fd) {
        Ok(true) => Ok(fd),
        _ => {
            crate::unistd::close(fd);
            Err(Errno(ENXIO))
        }
    }
}

pub fn open(alias: Alias, flags: c_int) -> Result<c_int, Errno> {
    match alias {
        Alias::Descriptor(fd) => copy_of(fd, flags),
        Alias::Terminal => open_terminal(flags),
    }
}

pub fn status(alias: Alias) -> Result<Status, Errno> {
    match alias {
        Alias::Descriptor(fd) => crate::stat::of_fd(fd).map_err(|e| match e {
            Errno(EBADF) => Errno(ENOENT),
            e => e,
        }),
        Alias::Terminal => {
            let fd = open_terminal(O_RDWR | O_CLOEXEC)?;
            let status = crate::stat::of_fd(fd);
            crate::unistd::close(fd);
            status
        }
    }
}
