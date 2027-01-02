use hxlibc_link as _;

mod ffi;

pub mod bootslot;
pub mod confine;
pub mod fd;
pub mod log;
pub mod mode;
pub mod network;
pub mod pattern;
pub mod priority;
pub mod process;
pub mod random;
pub mod resource;
pub mod sessions;
pub mod setup;
pub mod signal;
pub mod swap;
pub mod system;
pub mod terminal;
pub mod test;
pub mod user;
pub mod wireless;

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Errno(pub i32);

pub const EPERM: Errno = Errno(1);
pub const ENOENT: Errno = Errno(2);
pub const ESRCH: Errno = Errno(3);
pub const EINTR: Errno = Errno(4);
pub const EIO: Errno = Errno(5);
pub const EBUSY: Errno = Errno(16);
pub const EBADF: Errno = Errno(9);
pub const ECHILD: Errno = Errno(10);
pub const EACCES: Errno = Errno(13);
pub const EEXIST: Errno = Errno(17);
pub const ENODEV: Errno = Errno(19);
pub const ENOTDIR: Errno = Errno(20);
pub const EISDIR: Errno = Errno(21);
pub const EINVAL: Errno = Errno(22);
pub const ENOTTY: Errno = Errno(25);
pub const EPIPE: Errno = Errno(32);
pub const ENOEXEC: Errno = Errno(8);
pub const ENOMEM: Errno = Errno(12);

impl Errno {
    pub fn last() -> Self {
        Self(unsafe { *ffi::__error() })
    }

    pub fn clear() {
        unsafe { *ffi::__error() = 0 };
    }

    pub fn describe(self) -> String {
        let text = std::io::Error::from_raw_os_error(self.0).to_string();
        match text.find(" (os error") {
            Some(at) => text[..at].to_string(),
            None => text,
        }
    }
}

impl fmt::Display for Errno {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.describe())
    }
}

impl From<std::io::Error> for Errno {
    fn from(e: std::io::Error) -> Self {
        Self(e.raw_os_error().unwrap_or(5))
    }
}

pub type Result<T> = std::result::Result<T, Errno>;

pub(crate) fn check(ret: i32) -> Result<i32> {
    match ret {
        -1 => Err(Errno::last()),
        n => Ok(n),
    }
}

pub(crate) fn check_size(ret: isize) -> Result<usize> {
    usize::try_from(ret).map_err(|_| Errno::last())
}

pub(crate) fn retrying(mut call: impl FnMut() -> i32) -> Result<i32> {
    loop {
        match check(call()) {
            Err(EINTR) => continue,
            other => return other,
        }
    }
}

pub(crate) fn c_string(text: &str) -> Result<std::ffi::CString> {
    std::ffi::CString::new(text).map_err(|_| EINVAL)
}
