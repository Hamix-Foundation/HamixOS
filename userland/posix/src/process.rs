use std::ffi::{CString, c_char, c_int};
use std::ptr;

use crate::fd::Fd;
use crate::{ECHILD, Errno, Result, c_string, check, ffi, retrying};

pub type Pid = ffi::Pid;

const POSIX_SPAWN_SETPGROUP: i16 = 0x02;
const POSIX_SPAWN_SETSIGDEF: i16 = 0x10;
const WNOHANG: c_int = 1;
const WUNTRACED: c_int = 2;
const WCONTINUED: c_int = 4;
const STOPPED: c_int = 0o177;
const CONTINUED: c_int = 0x13;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Exited(i32),
    Signaled(i32),
    Stopped(i32),
    Continued,
}

impl Status {
    fn decode(raw: c_int) -> Self {
        match raw & 0o177 {
            _ if raw == CONTINUED => Self::Continued,
            0 => Self::Exited((raw >> 8) & 0xff),
            STOPPED => Self::Stopped(raw >> 8),
            signal => Self::Signaled(signal),
        }
    }

    pub fn code(self) -> i32 {
        match self {
            Self::Exited(code) => code,
            Self::Signaled(n) | Self::Stopped(n) => 128 + n,
            Self::Continued => 0,
        }
    }
}

pub struct Wait {
    pub hang: bool,
    pub stopped: bool,
    pub continued: bool,
}

impl Wait {
    pub const BLOCK: Self = Self {
        hang: true,
        stopped: false,
        continued: false,
    };
    pub const JOB: Self = Self {
        hang: true,
        stopped: true,
        continued: false,
    };
    pub const POLL: Self = Self {
        hang: false,
        stopped: true,
        continued: true,
    };

    fn options(&self) -> c_int {
        let mut options = 0;
        if !self.hang {
            options |= WNOHANG;
        }
        if self.stopped {
            options |= WUNTRACED;
        }
        if self.continued {
            options |= WCONTINUED;
        }
        options
    }
}

pub fn wait(pid: Pid, how: Wait) -> Result<Option<(Pid, Status)>> {
    let mut raw = 0;
    let options = how.options();
    match retrying(|| unsafe { ffi::waitpid(pid, &mut raw, options) }) {
        Ok(0) => Ok(None),
        Ok(found) => Ok(Some((found, Status::decode(raw)))),
        Err(e) => Err(e),
    }
}

pub fn wait_any_child_left() -> bool {
    !matches!(
        wait(
            -1,
            Wait {
                hang: false,
                stopped: false,
                continued: false
            }
        ),
        Err(ECHILD)
    )
}

pub fn signal(pid: Pid, number: i32) -> Result<()> {
    check(unsafe { ffi::kill(pid, number) }).map(drop)
}

pub fn signal_group(group: Pid, number: i32) -> Result<()> {
    check(unsafe { ffi::killpg(group, number) }).map(drop)
}

pub fn id() -> Pid {
    unsafe { ffi::getpid() }
}

pub fn parent_id() -> Pid {
    unsafe { ffi::getppid() }
}

pub fn group() -> Pid {
    unsafe { ffi::getpgrp() }
}

pub fn set_group(pid: Pid, group: Pid) -> Result<()> {
    check(unsafe { ffi::setpgid(pid, group) }).map(drop)
}

pub fn new_session() -> Result<Pid> {
    check(unsafe { ffi::setsid() })
}

pub fn session() -> Result<Pid> {
    check(unsafe { ffi::getsid(0) })
}

pub fn exit_now(code: i32) -> ! {
    unsafe { ffi::_exit(code) }
}

struct Strings {
    _owned: Vec<CString>,
    pointers: Vec<*const c_char>,
}

impl Strings {
    fn new(items: &[String]) -> Result<Self> {
        let owned = items.iter().map(|s| c_string(s)).collect::<Result<Vec<_>>>()?;
        let mut pointers: Vec<*const c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        pointers.push(ptr::null());
        Ok(Self {
            _owned: owned,
            pointers,
        })
    }
}

pub struct Spawn {
    actions: ffi::FileActions,
    attr: ffi::SpawnAttr,
    flags: i16,
    directories: Vec<CString>,
}

impl Spawn {
    pub fn new() -> Result<Self> {
        let mut spawn = Self {
            actions: ffi::FileActions {
                actions: ptr::null_mut(),
            },
            attr: ffi::SpawnAttr {
                flags: 0,
                group: 0,
                default: ffi::SigSet::default(),
                mask: ffi::SigSet::default(),
            },
            flags: 0,
            directories: Vec::new(),
        };
        Errno::from_status(unsafe { ffi::posix_spawn_file_actions_init(&mut spawn.actions) })?;
        Errno::from_status(unsafe { ffi::posix_spawnattr_init(&mut spawn.attr) })?;
        Ok(spawn)
    }

    pub fn duplicate(&mut self, from: Fd, to: Fd) -> Result<()> {
        Errno::from_status(unsafe { ffi::posix_spawn_file_actions_adddup2(&mut self.actions, from, to) })
    }

    pub fn close(&mut self, fd: Fd) -> Result<()> {
        Errno::from_status(unsafe { ffi::posix_spawn_file_actions_addclose(&mut self.actions, fd) })
    }

    pub fn change_dir(&mut self, path: &str) -> Result<()> {
        let path = c_string(path)?;
        let added = unsafe { ffi::posix_spawn_file_actions_addchdir(&mut self.actions, path.as_ptr()) };
        self.directories.push(path);
        Errno::from_status(added)
    }

    pub fn group(&mut self, group: Pid) -> Result<()> {
        self.flags |= POSIX_SPAWN_SETPGROUP;
        Errno::from_status(unsafe { ffi::posix_spawnattr_setpgroup(&mut self.attr, group) })
    }

    pub fn default_signals(&mut self, numbers: &[i32]) -> Result<()> {
        let mut set = ffi::SigSet::default();
        unsafe { ffi::sigemptyset(&mut set) };
        for &n in numbers {
            unsafe { ffi::sigaddset(&mut set, n) };
        }
        self.flags |= POSIX_SPAWN_SETSIGDEF;
        Errno::from_status(unsafe { ffi::posix_spawnattr_setsigdefault(&mut self.attr, &set) })
    }

    pub fn run(&mut self, path: &str, argv: &[String], env: &[String]) -> Result<Pid> {
        Errno::from_status(unsafe { ffi::posix_spawnattr_setflags(&mut self.attr, self.flags) })?;
        let path = c_string(path)?;
        let argv = Strings::new(argv)?;
        let env = Strings::new(env)?;
        let mut pid = 0;
        Errno::from_status(unsafe {
            ffi::posix_spawn(
                &mut pid,
                path.as_ptr(),
                &self.actions,
                &self.attr,
                argv.pointers.as_ptr(),
                env.pointers.as_ptr(),
            )
        })?;
        Ok(pid)
    }
}

impl Drop for Spawn {
    fn drop(&mut self) {
        unsafe {
            ffi::posix_spawn_file_actions_destroy(&mut self.actions);
            ffi::posix_spawnattr_destroy(&mut self.attr);
        }
    }
}

pub fn execute(path: &str, argv: &[String], env: &[String]) -> Errno {
    let (Ok(path), Ok(argv), Ok(env)) = (c_string(path), Strings::new(argv), Strings::new(env)) else {
        return crate::EINVAL;
    };
    unsafe { ffi::execve(path.as_ptr(), argv.pointers.as_ptr(), env.pointers.as_ptr()) };
    Errno::last()
}

impl Errno {
    fn from_status(status: c_int) -> Result<()> {
        match status {
            0 => Ok(()),
            e => Err(Errno(e)),
        }
    }
}

pub fn arguments() -> Vec<String> {
    std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect()
}

pub fn environment() -> Vec<(String, String)> {
    std::env::vars_os()
        .map(|(name, value)| {
            (
                name.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .collect()
}
