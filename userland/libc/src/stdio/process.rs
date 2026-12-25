use core::ffi::{CStr, c_char, c_int};
use core::ptr;

use crate::errno::{self, EINVAL, Errno};
use crate::fcntl::{F_GETFD, F_SETFD, FD_CLOEXEC, O_CLOEXEC, fcntl};
use crate::spawn::posix_spawn_file_actions_init;
use crate::spawn::{FileActions, posix_spawn, posix_spawn_file_actions_adddup2, posix_spawn_file_actions_destroy};
use crate::unistd::{close, pipe2};
use crate::wait::waitpid;

use super::{Buffering, File, create, fclose, with};

const SHELL: &CStr = c"/bin/sh";
const EXECUTE: c_int = 1;

struct Actions(FileActions);

impl Actions {
    fn new() -> Result<Self, Errno> {
        let mut actions: FileActions = unsafe { core::mem::zeroed() };
        match unsafe { posix_spawn_file_actions_init(&mut actions) } {
            0 => Ok(Self(actions)),
            e => Err(Errno(e)),
        }
    }
}

impl Drop for Actions {
    fn drop(&mut self) {
        unsafe { posix_spawn_file_actions_destroy(&mut self.0) };
    }
}

fn spawn_shell(command: *const c_char, child_end: Option<(c_int, c_int)>) -> Result<c_int, Errno> {
    let mut actions = Actions::new()?;
    if let Some((end, target)) = child_end {
        match end == target {
            true => {
                let flags = unsafe { fcntl(end, F_GETFD) };
                unsafe { fcntl(end, F_SETFD, flags & !FD_CLOEXEC) };
            }
            false => match unsafe { posix_spawn_file_actions_adddup2(&mut actions.0, end, target) } {
                0 => {}
                e => return Err(Errno(e)),
            },
        }
    }
    let argv = [c"sh".as_ptr(), c"-c".as_ptr(), command, ptr::null()];
    let mut pid = 0;
    let environment = unsafe { crate::env::environ }.cast::<*const c_char>();
    match unsafe {
        posix_spawn(
            &mut pid,
            SHELL.as_ptr(),
            &actions.0,
            ptr::null(),
            argv.as_ptr(),
            environment,
        )
    } {
        0 => Ok(pid),
        e => Err(Errno(e)),
    }
}

enum Direction {
    FromChild,
    ToChild,
}

fn direction(mode: &[u8]) -> Result<(Direction, bool), Errno> {
    let close_on_exec = mode.get(1..).is_some_and(|rest| rest == b"e");
    let plain = mode.len() == 1 || close_on_exec;
    match mode.first() {
        Some(b'r') if plain => Ok((Direction::FromChild, close_on_exec)),
        Some(b'w') if plain => Ok((Direction::ToChild, close_on_exec)),
        _ => Err(Errno(EINVAL)),
    }
}

fn open_pipe(command: *const c_char, mode: *const c_char) -> Result<*mut File, Errno> {
    if command.is_null() {
        return Err(Errno(EINVAL));
    }
    let (way, close_on_exec) = direction(crate::path::c_bytes(mode)?)?;
    let mut ends = [0; 2];
    if unsafe { pipe2(ends.as_mut_ptr(), O_CLOEXEC) } != 0 {
        return Err(Errno(errno::get()));
    }
    let [read_end, write_end] = ends;
    let (ours, theirs, target) = match way {
        Direction::FromChild => (read_end, write_end, 1),
        Direction::ToChild => (write_end, read_end, 0),
    };
    let spawned = spawn_shell(command, Some((theirs, target)));
    close(theirs);
    let pid = spawned.inspect_err(|_| {
        close(ours);
    })?;
    if !close_on_exec {
        unsafe { fcntl(ours, F_SETFD, 0) };
    }
    let file = create(ours, Buffering::Full).inspect_err(|_| {
        close(ours);
    })?;
    let _ = with(file, |s| s.child = pid);
    Ok(file)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn popen(command: *const c_char, mode: *const c_char) -> *mut File {
    open_pipe(command, mode).unwrap_or_else(|e| {
        errno::set(e);
        ptr::null_mut()
    })
}

fn wait_for(pid: c_int) -> c_int {
    let mut status = 0;
    loop {
        match unsafe { waitpid(pid, &mut status, 0) } {
            -1 if errno::get() == crate::errno::EINTR => continue,
            -1 => return -1,
            _ => return status,
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pclose(f: *mut File) -> c_int {
    let pid = match with(f, |s| s.child) {
        Ok(pid) if pid > 0 => pid,
        _ => return errno::status(Err(Errno(crate::errno::ECHILD))),
    };
    unsafe { fclose(f) };
    wait_for(pid)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn system(command: *const c_char) -> c_int {
    if command.is_null() {
        return c_int::from(unsafe { crate::perm::access(SHELL.as_ptr(), EXECUTE) } == 0);
    }
    match spawn_shell(command, None) {
        Ok(pid) => wait_for(pid),
        Err(e) => {
            errno::set(e);
            -1
        }
    }
}
