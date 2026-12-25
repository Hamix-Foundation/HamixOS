use core::ffi::{c_char, c_int};
use core::ptr;

use hxproto::vfs::PTY_DIRECTORY;

use crate::errno::{self, EINVAL, ENOTTY, ERANGE, Errno};
use crate::fcntl::{O_CLOEXEC, O_NOCTTY, O_RDWR, open_at};
use crate::termios::{Termios, Winsize, tcsetattr, tcsetwinsize, terminal};

const AT_FDCWD: c_int = -100;
const MASTER_PATH: &[u8] = b"/dev/ptmx\0";
const CONSOLE_PATH: &[u8] = b"/dev/console";
const NAME_BYTES: usize = 32;
const TCSANOW: c_int = 0;

static mut STATIC_NAME: [c_char; NAME_BYTES] = [0; NAME_BYTES];

fn number(fd: c_int) -> Result<u32, Errno> {
    Ok(terminal(fd)?.terminal_number()?)
}

struct Name {
    bytes: [u8; NAME_BYTES],
    len: usize,
}

impl Name {
    fn console() -> Self {
        let mut bytes = [0u8; NAME_BYTES];
        bytes[..CONSOLE_PATH.len()].copy_from_slice(CONSOLE_PATH);
        Self {
            bytes,
            len: CONSOLE_PATH.len(),
        }
    }

    fn of(number: u32) -> Self {
        let mut bytes = [0u8; NAME_BYTES];
        let prefix = PTY_DIRECTORY.as_bytes();
        bytes[..prefix.len()].copy_from_slice(prefix);
        bytes[prefix.len()] = b'/';
        let mut len = prefix.len() + 1;
        let mut digits = [0u8; 10];
        let mut count = 0;
        let mut rest = number;
        loop {
            digits[count] = b'0' + (rest % 10) as u8;
            count += 1;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        for &d in digits[..count].iter().rev() {
            bytes[len] = d;
            len += 1;
        }
        Self { bytes, len }
    }

    fn copy_to(&self, out: *mut c_char, size: usize) -> Result<(), Errno> {
        if out.is_null() || size <= self.len {
            return Err(Errno(ERANGE));
        }
        unsafe {
            ptr::copy_nonoverlapping(self.bytes.as_ptr(), out.cast::<u8>(), self.len);
            out.add(self.len).write(0);
        }
        Ok(())
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn posix_openpt(flags: c_int) -> c_int {
    if flags & !(O_RDWR | O_NOCTTY | O_CLOEXEC) != 0 || flags & O_RDWR == 0 {
        return errno::status(Err(Errno(EINVAL)));
    }
    errno::status(open_at(AT_FDCWD, MASTER_PATH.as_ptr().cast(), flags & !O_NOCTTY, 0))
}

#[unsafe(no_mangle)]
pub extern "C" fn grantpt(fd: c_int) -> c_int {
    errno::status(number(fd).map(|_| 0))
}

#[unsafe(no_mangle)]
pub extern "C" fn unlockpt(fd: c_int) -> c_int {
    errno::status(number(fd).map(|_| 0))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ptsname_r(fd: c_int, out: *mut c_char, size: usize) -> c_int {
    match number(fd).and_then(|n| Name::of(n).copy_to(out, size)) {
        Ok(()) => 0,
        Err(Errno(e)) => {
            errno::set(Errno(e));
            e
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ptsname(fd: c_int) -> *mut c_char {
    let out = (&raw mut STATIC_NAME).cast::<c_char>();
    match number(fd).and_then(|n| Name::of(n).copy_to(out, NAME_BYTES)) {
        Ok(()) => out,
        Err(e) => {
            errno::set(e);
            ptr::null_mut()
        }
    }
}

pub(crate) fn open_slave(terminal: u32, flags: c_int) -> Result<c_int, Errno> {
    let mut path = [0 as c_char; NAME_BYTES];
    Name::of(terminal).copy_to(path.as_mut_ptr(), NAME_BYTES)?;
    open_at(AT_FDCWD, path.as_ptr(), flags, 0)
}

fn terminal_name(fd: c_int) -> Result<Name, Errno> {
    let device = terminal(fd)?;
    device.terminal_get().map_err(|_| Errno(ENOTTY))?;
    Ok(device.terminal_number().map_or_else(|_| Name::console(), Name::of))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ttyname_r(fd: c_int, out: *mut c_char, size: usize) -> c_int {
    match terminal_name(fd).and_then(|n| n.copy_to(out, size)) {
        Ok(()) => 0,
        Err(Errno(e)) => {
            errno::set(Errno(e));
            e
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ttyname(fd: c_int) -> *mut c_char {
    let out = (&raw mut STATIC_NAME).cast::<c_char>();
    match terminal_name(fd).and_then(|n| n.copy_to(out, NAME_BYTES)) {
        Ok(()) => out,
        Err(e) => {
            errno::set(e);
            ptr::null_mut()
        }
    }
}

fn open_pair(name: *mut c_char) -> Result<(c_int, c_int), Errno> {
    let master = open_at(AT_FDCWD, MASTER_PATH.as_ptr().cast(), O_RDWR, 0)?;
    let mut path = [0 as c_char; NAME_BYTES];
    let slave = number(master)
        .and_then(|n| Name::of(n).copy_to(path.as_mut_ptr(), NAME_BYTES))
        .and_then(|()| open_at(AT_FDCWD, path.as_ptr(), O_RDWR, 0));
    match slave {
        Ok(slave) => {
            if !name.is_null() {
                unsafe { ptr::copy_nonoverlapping(path.as_ptr(), name, NAME_BYTES) };
            }
            Ok((master, slave))
        }
        Err(e) => {
            crate::unistd::close(master);
            Err(e)
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openpty(
    master: *mut c_int,
    slave: *mut c_int,
    name: *mut c_char,
    attributes: *const Termios,
    size: *const Winsize,
) -> c_int {
    if master.is_null() || slave.is_null() {
        return errno::status(Err(Errno(EINVAL)));
    }
    let (m, s) = match open_pair(name) {
        Ok(pair) => pair,
        Err(e) => return errno::status(Err(e)),
    };
    let configured = (attributes.is_null() || unsafe { tcsetattr(s, TCSANOW, attributes) } == 0)
        && (size.is_null() || unsafe { tcsetwinsize(m, size) } == 0);
    if !configured {
        crate::unistd::close(s);
        crate::unistd::close(m);
        return -1;
    }
    unsafe {
        master.write(m);
        slave.write(s);
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn login_tty(fd: c_int) -> c_int {
    crate::job::setsid();
    if let Err(e) = crate::job::make_controlling(fd) {
        return errno::status(Err(e));
    }
    for target in 0..3 {
        if crate::unistd::dup2(fd, target) < 0 {
            return -1;
        }
    }
    if fd > 2 {
        crate::unistd::close(fd);
    }
    0
}
