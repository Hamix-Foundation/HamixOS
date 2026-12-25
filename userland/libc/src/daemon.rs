use core::ffi::{c_char, c_int};

use crate::fcntl::{AT_FDCWD, O_RDWR, open_at};
use crate::fork::fork;
use crate::pty::{login_tty, openpty};
use crate::termios::{Termios, Winsize};
use crate::unistd::{_exit, STDERR_FILENO, STDIN_FILENO, chdir, close, dup2};

const NULL_DEVICE: &core::ffi::CStr = c"/dev/null";

#[unsafe(no_mangle)]
pub extern "C" fn daemon(keep_directory: c_int, keep_streams: c_int) -> c_int {
    match fork() {
        -1 => return -1,
        0 => {}
        _ => _exit(0),
    }
    if crate::job::setsid() < 0 {
        return -1;
    }
    if keep_directory == 0 {
        unsafe { chdir(c"/".as_ptr()) };
    }
    if keep_streams == 0
        && let Ok(null) = open_at(AT_FDCWD, NULL_DEVICE.as_ptr(), O_RDWR, 0)
    {
        for stream in STDIN_FILENO..=STDERR_FILENO {
            dup2(null, stream);
        }
        if null > STDERR_FILENO {
            close(null);
        }
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn forkpty(
    master: *mut c_int,
    name: *mut c_char,
    attributes: *const Termios,
    size: *const Winsize,
) -> c_int {
    let (mut own, mut slave) = (-1, -1);
    if unsafe { openpty(&raw mut own, &raw mut slave, name, attributes, size) } != 0 {
        return -1;
    }
    match fork() {
        -1 => {
            let saved = crate::errno::get();
            close(own);
            close(slave);
            crate::errno::set(crate::errno::Errno(saved));
            -1
        }
        0 => {
            close(own);
            match login_tty(slave) {
                0 => 0,
                _ => _exit(1),
            }
        }
        child => {
            close(slave);
            unsafe { master.write(own) };
            child
        }
    }
}
