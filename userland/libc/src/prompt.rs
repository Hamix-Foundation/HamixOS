use core::ffi::{c_char, c_int, c_uchar};
use core::ptr;

use hxproto::vfs::ECHO;

use crate::errno::{self, EINVAL, ENOTTY, Errno};
use crate::fcntl::{AT_FDCWD, O_CLOEXEC, O_RDWR, open_at};
use crate::path::c_bytes;
use crate::termios::{TCSAFLUSH, Termios, tcgetattr, tcsetattr};
use crate::unistd::{STDERR_FILENO, STDIN_FILENO, close, read_into, write};

const RPP_ECHO_ON: c_int = 0x01;
const RPP_REQUIRE_TTY: c_int = 0x02;
const RPP_FORCELOWER: c_int = 0x04;
const RPP_FORCEUPPER: c_int = 0x08;
const RPP_STDIN: c_int = 0x20;
const PASSWORD_BYTES: usize = 129;

struct Quiet {
    fd: c_int,
    before: Option<Termios>,
}

impl Quiet {
    fn new(fd: c_int, echo: bool) -> Self {
        let mut before = Termios::default();
        if echo || unsafe { tcgetattr(fd, &raw mut before) } != 0 {
            return Self { fd, before: None };
        }
        let mut quiet = before;
        quiet.c_lflag &= !ECHO;
        unsafe { tcsetattr(fd, TCSAFLUSH, &raw const quiet) };
        Self {
            fd,
            before: Some(before),
        }
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        if let Some(before) = &self.before {
            unsafe { tcsetattr(self.fd, TCSAFLUSH, before) };
        }
    }
}

fn read_line(input: c_int, out: &mut [u8], flags: c_int) -> Result<(), Errno> {
    let mut used = 0;
    let last = out.len() - 1;
    loop {
        let mut byte: c_uchar = 0;
        if read_into(input, (&raw mut byte).cast(), 1)? == 0 || byte == b'\n' || byte == b'\r' {
            break;
        }
        if used < last {
            out[used] = match () {
                () if flags & RPP_FORCELOWER != 0 => byte.to_ascii_lowercase(),
                () if flags & RPP_FORCEUPPER != 0 => byte.to_ascii_uppercase(),
                () => byte,
            };
            used += 1;
        }
    }
    out[used] = 0;
    Ok(())
}

fn ask(prompt: &[u8], out: &mut [u8], flags: c_int) -> Result<(), Errno> {
    let terminal = match flags & RPP_STDIN {
        0 => open_at(AT_FDCWD, c"/dev/tty".as_ptr(), O_RDWR | O_CLOEXEC, 0).ok(),
        _ => None,
    };
    if terminal.is_none() && flags & RPP_REQUIRE_TTY != 0 {
        return Err(Errno(ENOTTY));
    }
    let (input, output) = terminal.map_or((STDIN_FILENO, STDERR_FILENO), |fd| (fd, fd));
    let echo = flags & RPP_ECHO_ON != 0;
    let quiet = Quiet::new(input, echo);
    unsafe { write(output, prompt.as_ptr().cast(), prompt.len()) };
    let read = read_line(input, out, flags);
    if quiet.before.is_some() {
        unsafe { write(output, b"\n".as_ptr().cast(), 1) };
    }
    drop(quiet);
    if let Some(fd) = terminal {
        close(fd);
    }
    read
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn readpassphrase(
    prompt: *const c_char,
    out: *mut c_char,
    size: usize,
    flags: c_int,
) -> *mut c_char {
    let asked = match out.is_null() || size == 0 {
        true => Err(Errno(EINVAL)),
        false => c_bytes(prompt).and_then(|prompt| {
            let out = unsafe { core::slice::from_raw_parts_mut(out.cast::<u8>(), size) };
            ask(prompt, out, flags)
        }),
    };
    match asked {
        Ok(()) => out,
        Err(e) => {
            errno::set(e);
            ptr::null_mut()
        }
    }
}

static mut PASSWORD: [c_char; PASSWORD_BYTES] = [0; PASSWORD_BYTES];

#[unsafe(no_mangle)]
pub unsafe extern "C" fn getpass(prompt: *const c_char) -> *mut c_char {
    unsafe { readpassphrase(prompt, (&raw mut PASSWORD).cast(), PASSWORD_BYTES, 0) }
}
