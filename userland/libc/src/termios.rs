use core::ffi::{c_char, c_int, c_uint, c_ulong};

use hxproto::vfs::{
    ECHO, ECHOE, ECHOK, ECHONL, ICANON, ICRNL, IEXTEN, IGNCR, INLCR, IO_BYTES, ISIG, ISTRIP, NCCS, OPOST,
    Termios as Wire,
};

use crate::errno::{self, EFAULT, EINVAL, ENOTTY, Errno};
use crate::poll::{self, POLLIN, PollFd};
use crate::{park, state};

pub type TcFlag = c_uint;
pub type Speed = c_uint;

pub const TCSANOW: c_int = 0;
pub const TCSADRAIN: c_int = 1;
pub const TCSAFLUSH: c_int = 2;
pub const TCSASOFT: c_int = 0x10;
pub const TCIFLUSH: c_int = 1;
pub const TCOFLUSH: c_int = 2;
pub const TCIOFLUSH: c_int = 3;
pub const TIOCGWINSZ: c_ulong = 0x4008_7468;
pub const TIOCSWINSZ: c_ulong = 0x8008_7467;
pub const TIOCSCTTY: c_ulong = 0x2000_7461;
pub const TIOCGPGRP: c_ulong = 0x4004_7477;
pub const TIOCSPGRP: c_ulong = 0x8004_7476;
pub const FIOCLEX: c_ulong = 0x2000_6601;
pub const FIONCLEX: c_ulong = 0x2000_6602;
pub const FIONBIO: c_ulong = 0x8004_667e;
pub const FIONREAD: c_ulong = 0x4004_667f;
pub const FIONSPACE: c_ulong = 0x4004_6676;
pub const TIOCOUTQ: c_ulong = 0x4004_7473;

const BRKINT: TcFlag = 0x2;
const PARMRK: TcFlag = 0x8;
const IXON: TcFlag = 0x200;
const CSIZE: TcFlag = 0x300;
const PARENB: TcFlag = 0x1000;
const CS8: TcFlag = 0x300;
const IGNBRK: TcFlag = 0x1;
const VMIN: usize = 16;
const VTIME: usize = 17;
const NANOS_PER_DECISECOND: u64 = 100_000_000;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Termios {
    pub c_iflag: TcFlag,
    pub c_oflag: TcFlag,
    pub c_cflag: TcFlag,
    pub c_lflag: TcFlag,
    pub c_cc: [u8; NCCS],
    pub c_ispeed: Speed,
    pub c_ospeed: Speed,
}

#[repr(C)]
pub struct Winsize {
    pub ws_row: u16,
    pub ws_col: u16,
    pub ws_xpixel: u16,
    pub ws_ypixel: u16,
}

impl From<Wire> for Termios {
    fn from(w: Wire) -> Self {
        Self {
            c_iflag: w.iflag,
            c_oflag: w.oflag,
            c_cflag: w.cflag,
            c_lflag: w.lflag,
            c_cc: w.cc,
            c_ispeed: w.ispeed,
            c_ospeed: w.ospeed,
        }
    }
}

impl From<&Termios> for Wire {
    fn from(t: &Termios) -> Self {
        Self {
            iflag: t.c_iflag,
            oflag: t.c_oflag,
            cflag: t.c_cflag,
            lflag: t.c_lflag,
            cc: t.c_cc,
            ispeed: t.c_ispeed,
            ospeed: t.c_ospeed,
        }
    }
}

pub(crate) fn terminal(fd: c_int) -> Result<hxproto::vfs::Client, Errno> {
    Ok(state::file(state::lock()?.fd(fd)?.file))
}

fn wait_for_input(fd: c_int, deadline: Option<u64>) -> Result<bool, Errno> {
    let mut entries = [PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    }];
    Ok(poll::wait_until(&mut entries, deadline, false, None)? > 0)
}

pub(crate) fn is_timed(file: &hxproto::vfs::Client) -> bool {
    file.terminal_get().is_ok_and(|attributes| attributes.is_timed())
}

pub(crate) fn timed_read(fd: c_int, file: &hxproto::vfs::Client, out: &mut [u8]) -> Result<isize, Errno> {
    let attributes = file.terminal_get()?;
    let minimum = usize::from(attributes.cc[VMIN]).min(out.len());
    let gap = u64::from(attributes.cc[VTIME]) * NANOS_PER_DECISECOND;
    let deadline = || Some(park::deadline_after_ns(gap));
    let mut filled = 0;
    loop {
        let limit = if filled == 0 && minimum > 0 { None } else { deadline() };
        match wait_for_input(fd, limit) {
            Ok(true) => {}
            Ok(false) => break,
            Err(_) if filled > 0 => break,
            Err(e) => return Err(e),
        }
        let wanted = (out.len() - filled).min(IO_BYTES) as u32;
        let got = file.read_now(wanted)?;
        let got = got.as_slice();
        out[filled..filled + got.len()].copy_from_slice(got);
        filled += got.len();
        if got.is_empty() || filled >= minimum {
            break;
        }
    }
    Ok(filled as isize)
}

pub(crate) fn controlled_terminal(fd: c_int) -> Result<hxproto::vfs::Client, Errno> {
    let file = state::lock()?.fd(fd)?.file;
    crate::job::may_use_terminal(file, crate::job::Use::Control)?;
    Ok(state::file(file))
}

fn attributes(fd: c_int) -> Result<Wire, Errno> {
    Ok(terminal(fd)?.terminal_get()?)
}

fn status(r: Result<(), Errno>) -> c_int {
    errno::status(r.map(|()| 0))
}

#[unsafe(no_mangle)]
pub extern "C" fn isatty(fd: c_int) -> c_int {
    match attributes(fd) {
        Ok(_) => 1,
        Err(e) => {
            errno::set(e);
            0
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcgetattr(fd: c_int, out: *mut Termios) -> c_int {
    status(attributes(fd).map(|a| unsafe { out.write(a.into()) }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcsetattr(fd: c_int, action: c_int, from: *const Termios) -> c_int {
    let flush = match action & !TCSASOFT {
        TCSANOW | TCSADRAIN => false,
        TCSAFLUSH => true,
        _ => return status(Err(Errno(EINVAL))),
    };
    let wanted = Wire::from(unsafe { &*from });
    status(controlled_terminal(fd).and_then(|t| Ok(t.terminal_set(wanted, flush)?)))
}

#[unsafe(no_mangle)]
pub extern "C" fn tcflush(fd: c_int, queue: c_int) -> c_int {
    let flushed = match queue {
        TCIFLUSH | TCIOFLUSH => controlled_terminal(fd).and_then(|t| Ok(t.terminal_set(t.terminal_get()?, true)?)),
        TCOFLUSH => controlled_terminal(fd).and_then(|t| Ok(t.terminal_get().map(drop)?)),
        _ => Err(Errno(EINVAL)),
    };
    status(flushed)
}

#[unsafe(no_mangle)]
pub extern "C" fn tcdrain(fd: c_int) -> c_int {
    crate::pthread::testcancel();
    status(controlled_terminal(fd).and_then(|t| Ok(t.terminal_get().map(drop)?)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcgetwinsize(fd: c_int, out: *mut Winsize) -> c_int {
    let size = terminal(fd).and_then(|t| Ok(t.terminal_size()?));
    status(size.map(|(rows, columns)| unsafe {
        out.write(Winsize {
            ws_row: rows,
            ws_col: columns,
            ws_xpixel: 0,
            ws_ypixel: 0,
        })
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tcsetwinsize(fd: c_int, from: *const Winsize) -> c_int {
    let Some(size) = (unsafe { from.as_ref() }) else {
        return status(Err(Errno(EINVAL)));
    };
    status(terminal(fd).and_then(|t| Ok(t.terminal_resize(size.ws_row, size.ws_col)?)))
}

fn counted(fd: c_int, out: *mut c_int, choose: fn((u32, u32)) -> u32) -> Result<(), Errno> {
    let out = unsafe { out.as_mut() }.ok_or(Errno(EFAULT))?;
    let file = state::lock()?.fd(fd)?.file;
    *out = c_int::try_from(choose(state::file(file).waiting()?)).unwrap_or(c_int::MAX);
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ioctl(fd: c_int, request: c_ulong, mut args: ...) -> c_int {
    match request {
        TIOCGWINSZ => unsafe { tcgetwinsize(fd, args.next_arg::<*mut Winsize>()) },
        TIOCSWINSZ => unsafe { tcsetwinsize(fd, args.next_arg::<*const Winsize>()) },
        TIOCSCTTY => status(crate::job::make_controlling(fd)),
        TIOCGPGRP => status(crate::job::foreground_into(fd, unsafe {
            args.next_arg::<*mut c_int>()
        })),
        TIOCSPGRP => status(crate::job::foreground_from(fd, unsafe {
            args.next_arg::<*const c_int>()
        })),
        FIOCLEX => status(crate::fcntl::set_cloexec(fd, true)),
        FIONCLEX => status(crate::fcntl::set_cloexec(fd, false)),
        FIONBIO => match unsafe { args.next_arg::<*const c_int>().as_ref() } {
            Some(&enabled) => status(crate::fcntl::set_nonblocking(fd, enabled != 0)),
            None => status(Err(Errno(EINVAL))),
        },
        FIONREAD => status(counted(
            fd,
            unsafe { args.next_arg::<*mut c_int>() },
            |(readable, _)| readable,
        )),
        FIONSPACE => status(counted(
            fd,
            unsafe { args.next_arg::<*mut c_int>() },
            |(_, writable)| writable,
        )),
        TIOCOUTQ => status(attributes(fd).and_then(|_| counted(fd, unsafe { args.next_arg::<*mut c_int>() }, |_| 0))),
        audio if crate::audio::handles(audio) => {
            status(crate::audio::ioctl(fd, audio, unsafe { args.next_arg::<*mut c_int>() }))
        }
        interface if crate::net::interfaces::handles(interface) => status(unsafe {
            crate::net::interfaces::ioctl(fd, interface, args.next_arg::<*mut crate::net::interfaces::IfReq>())
        }),
        _ => status(attributes(fd).and(Err(Errno(ENOTTY)))),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cfmakeraw(t: *mut Termios) {
    let t = unsafe { &mut *t };
    t.c_iflag &= !(IGNBRK | BRKINT | PARMRK | ISTRIP | INLCR | IGNCR | ICRNL | IXON);
    t.c_oflag &= !OPOST;
    t.c_lflag &= !(ECHO | ECHOE | ECHOK | ECHONL | ICANON | ISIG | IEXTEN);
    t.c_cflag &= !(CSIZE | PARENB);
    t.c_cflag |= CS8;
    t.c_cc[VMIN] = 1;
    t.c_cc[VTIME] = 0;
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cfgetispeed(t: *const Termios) -> Speed {
    unsafe { (*t).c_ispeed }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cfgetospeed(t: *const Termios) -> Speed {
    unsafe { (*t).c_ospeed }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cfsetispeed(t: *mut Termios, speed: Speed) -> c_int {
    unsafe { (*t).c_ispeed = speed };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cfsetospeed(t: *mut Termios, speed: Speed) -> c_int {
    unsafe { (*t).c_ospeed = speed };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cfsetspeed(t: *mut Termios, speed: Speed) -> c_int {
    unsafe {
        (*t).c_ispeed = speed;
        (*t).c_ospeed = speed;
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn tcsendbreak(fd: c_int, _duration: c_int) -> c_int {
    tcdrain(fd)
}

#[unsafe(no_mangle)]
pub extern "C" fn tcgetsid(fd: c_int) -> c_int {
    match crate::job::tcgetpgrp(fd) {
        group if group > 0 => crate::job::getsid(group),
        _ => -1,
    }
}

const TERMINAL_PATH: &core::ffi::CStr = c"/dev/tty";
const L_CTERMID: usize = 16;
static mut CTERMID: [c_char; L_CTERMID] = [0; L_CTERMID];

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ctermid(out: *mut c_char) -> *mut c_char {
    let out = match out.is_null() {
        true => (&raw mut CTERMID).cast(),
        false => out,
    };
    let path = TERMINAL_PATH.to_bytes_with_nul();
    unsafe { core::ptr::copy_nonoverlapping(path.as_ptr().cast(), out, path.len()) };
    out
}

const TCOOFF: c_int = 1;
const TCOON: c_int = 2;
const TCIOFF: c_int = 3;
const TCION: c_int = 4;

#[unsafe(no_mangle)]
pub extern "C" fn tcflow(fd: c_int, action: c_int) -> c_int {
    status(controlled_terminal(fd).and(match action {
        TCOON | TCION => Ok(()),
        TCOOFF | TCIOFF => Err(Errno(crate::errno::ENOTSUP)),
        _ => Err(Errno(EINVAL)),
    }))
}
