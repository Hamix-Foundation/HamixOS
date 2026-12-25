use crate::fd::Fd;
use crate::process::Pid;
use crate::{Result, check, ffi};

pub use ffi::Termios;

const TIOCSCTTY: std::ffi::c_ulong = 0x2000_7461;
const TIOCGWINSZ: std::ffi::c_ulong = 0x4008_7468;
const TCSANOW: i32 = 0;
const TCSADRAIN: i32 = 1;
const ICRNL: u32 = 0x100;
const IXON: u32 = 0x200;
const ECHO: u32 = 0x8;
const ICANON: u32 = 0x100;
const ISIG: u32 = 0x80;
const IEXTEN: u32 = 0x400;
const VMIN: usize = 16;
const VTIME: usize = 17;

pub fn is_terminal(fd: Fd) -> bool {
    unsafe { ffi::isatty(fd) == 1 }
}

pub fn attributes(fd: Fd) -> Result<Termios> {
    let mut t = Termios::default();
    check(unsafe { ffi::tcgetattr(fd, &mut t) })?;
    Ok(t)
}

pub fn set_attributes(fd: Fd, t: &Termios) -> Result<()> {
    check(unsafe { ffi::tcsetattr(fd, TCSADRAIN, t) }).map(drop)
}

pub fn set_attributes_now(fd: Fd, t: &Termios) -> Result<()> {
    check(unsafe { ffi::tcsetattr(fd, TCSANOW, t) }).map(drop)
}

pub fn character_mode(from: &Termios) -> Termios {
    let mut t = *from;
    t.iflag &= !(ICRNL | IXON);
    t.lflag &= !(ECHO | ICANON | ISIG | IEXTEN);
    t.cc[VMIN] = 1;
    t.cc[VTIME] = 0;
    t
}

pub fn without_echo(from: &Termios) -> Termios {
    let mut t = *from;
    t.lflag &= !ECHO;
    t
}

pub fn foreground(fd: Fd) -> Result<Pid> {
    check(unsafe { ffi::tcgetpgrp(fd) })
}

pub fn set_foreground(fd: Fd, group: Pid) -> Result<()> {
    check(unsafe { ffi::tcsetpgrp(fd, group) }).map(drop)
}

pub fn make_controlling(fd: Fd) -> Result<()> {
    check(unsafe { ffi::ioctl(fd, TIOCSCTTY, 0) }).map(drop)
}

pub fn size(fd: Fd) -> Option<(u16, u16)> {
    let mut size = ffi::WinSize::default();
    let ok = unsafe { ffi::ioctl(fd, TIOCGWINSZ, &mut size as *mut ffi::WinSize) } == 0;
    (ok && size.columns > 0).then_some((size.rows, size.columns))
}

pub fn name(fd: Fd) -> Option<String> {
    let path = unsafe { ffi::ttyname(fd) };
    if path.is_null() {
        return None;
    }
    let path = unsafe { std::ffi::CStr::from_ptr(path) }.to_string_lossy().into_owned();
    Some(path.strip_prefix("/dev/").unwrap_or(&path).to_string())
}
