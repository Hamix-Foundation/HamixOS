use alloc::vec::Vec;
use core::ffi::c_int;

use hxproto::Cap;
use hxproto::proc::signal::{SIGTTIN, SIGTTOU};
use hxproto::proc::{self, SELF};
use hxproto::vfs::{Error as VfsError, TOSTOP};
use hxrt::sys::abi::CPtr;

use crate::errno::{self, EINTR, EINVAL, EIO, EPERM, ESRCH, Errno};
use crate::signal::{self, Disposition};
use crate::spin::Spin;
use crate::state;

const KNOWN_TERMINALS: usize = 64;

static TERMINALS: Spin<Vec<(CPtr, bool)>> = Spin::new(Vec::new());

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    Read,
    Write,
    Control,
}

fn remembered(file: CPtr) -> Option<bool> {
    TERMINALS.with(|t| t.iter().find(|&&(f, _)| f == file).map(|&(_, terminal)| terminal))
}

fn remember(file: CPtr, terminal: bool) {
    TERMINALS.with(|t| {
        if t.len() == KNOWN_TERMINALS {
            t.remove(0);
        }
        t.push((file, terminal));
    });
}

pub(crate) fn forget_terminal(file: CPtr) {
    TERMINALS.with(|t| t.retain(|&(f, _)| f != file));
}

fn job_controlled(file: CPtr, use_: Use) -> bool {
    if remembered(file) == Some(false) {
        return false;
    }
    let attributes = state::file(file).terminal_get();
    remember(file, attributes.is_ok());
    match (attributes, use_) {
        (Err(_), _) => false,
        (Ok(a), Use::Write) => a.lflag & TOSTOP != 0,
        (Ok(_), _) => true,
    }
}

fn in_background(file: CPtr) -> Result<Option<u64>, Errno> {
    let foreground = match state::file(file).terminal_group() {
        Ok(0) | Err(VfsError::NotTerminal) => return Ok(None),
        Ok(group) => group,
        Err(e) => return Err(e.into()),
    };
    let client = processes()?;
    let own = client.group_of(SELF)?;
    if own == foreground {
        return Ok(None);
    }
    let same_session = client
        .session_of(foreground)
        .is_ok_and(|session| client.session_of(SELF).is_ok_and(|own| own == session));
    Ok(same_session.then_some(own))
}

pub(crate) fn may_use_terminal(file: CPtr, use_: Use) -> Result<(), Errno> {
    if !job_controlled(file, use_) {
        return Ok(());
    }
    let number = match use_ {
        Use::Read => SIGTTIN,
        Use::Write | Use::Control => SIGTTOU,
    };
    while let Some(group) = in_background(file)? {
        match (signal::disposition(number), use_) {
            (Disposition::Shielded, Use::Read) => return Err(Errno(EIO)),
            (Disposition::Shielded, _) => return Ok(()),
            (Disposition::Caught, _) => {
                processes()?.signal_group(group, number).map_err(lookup)?;
                return Err(Errno(EINTR));
            }
            (Disposition::Default, _) => {
                if !signal::stop_group(group, number)? {
                    return Err(Errno(EIO));
                }
            }
        }
    }
    Ok(())
}

pub type Pid = c_int;

pub(crate) fn processes() -> Result<proc::Client, Errno> {
    let service = state::lock()?.processes()?.service;
    Ok(state::proc_client(service))
}

pub(crate) fn wire_pid(pid: Pid) -> Result<u64, Errno> {
    u64::try_from(pid).map_err(|_| Errno(EINVAL))
}

fn c_pid(pid: u64) -> Result<Pid, Errno> {
    Pid::try_from(pid).map_err(|_| Errno(ESRCH))
}

fn lookup(error: proc::Error) -> Errno {
    match error {
        proc::Error::NoChild => Errno(ESRCH),
        other => other.into(),
    }
}

fn pid_status(r: Result<Pid, Errno>) -> Pid {
    errno::status(r)
}

fn change_group(pid: Pid, group: Pid) -> Result<(), Errno> {
    let (pid, group) = (wire_pid(pid)?, wire_pid(group)?);
    processes()?.set_group(pid, group).map_err(lookup)
}

#[unsafe(no_mangle)]
pub extern "C" fn setpgid(pid: Pid, group: Pid) -> c_int {
    errno::status(change_group(pid, group).map(|()| 0))
}

#[unsafe(no_mangle)]
pub extern "C" fn setpgrp() -> Pid {
    setpgid(0, 0);
    getpgrp()
}

#[unsafe(no_mangle)]
pub extern "C" fn getpgid(pid: Pid) -> Pid {
    pid_status(wire_pid(pid).and_then(|p| c_pid(processes()?.group_of(p).map_err(lookup)?)))
}

#[unsafe(no_mangle)]
pub extern "C" fn getpgrp() -> Pid {
    getpgid(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn setsid() -> Pid {
    pid_status(processes().and_then(|p| c_pid(p.new_session()?)))
}

#[unsafe(no_mangle)]
pub extern "C" fn getsid(pid: Pid) -> Pid {
    pid_status(wire_pid(pid).and_then(|p| c_pid(processes()?.session_of(p).map_err(lookup)?)))
}

pub(crate) fn signal_group(group: u64, number: u8) -> Result<(), Errno> {
    let client = processes()?;
    client.signal_group(group, number).map_err(lookup)?;
    let own = client.group_of(SELF)?;
    if number != 0 && (group == SELF || group == own) {
        signal::signal_own_process(number, signal::SI_USER);
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn killpg(group: Pid, number: c_int) -> c_int {
    let sent = signal::number_or_probe(number).and_then(|n| match group {
        g if g > 1 => signal_group(wire_pid(g)?, n),
        _ => Err(Errno(EINVAL)),
    });
    errno::status(sent.map(|()| 0))
}

fn foreground(fd: c_int) -> Result<Pid, Errno> {
    let group = crate::termios::terminal(fd)?.terminal_group()?;
    c_pid(group)
}

fn set_foreground(fd: c_int, group: Pid) -> Result<(), Errno> {
    if group <= 0 {
        return Err(Errno(EINVAL));
    }
    let terminal = crate::termios::controlled_terminal(fd)?;
    terminal.terminal_set_group(wire_pid(group)?).map_err(|e| match e {
        VfsError::NoAccess => Errno(EPERM),
        other => other.into(),
    })
}

pub(crate) fn make_controlling(fd: c_int) -> Result<(), Errno> {
    let terminal = crate::termios::terminal(fd)?;
    let Cap::Slot(signaler) = processes()?.session_signaler().map_err(|e| match e {
        proc::Error::NotPermitted => Errno(EPERM),
        other => other.into(),
    })?
    else {
        return Err(Errno(EINVAL));
    };
    let attached = terminal.terminal_attach(Cap::Slot(signaler));
    let _ = hxrt::space::destroy(signaler);
    attached?;
    let client = processes()?;
    client.set_session_terminal(terminal.terminal_number().unwrap_or(proc::CONSOLE_TERMINAL))?;
    let group = client.group_of(SELF)?;
    terminal.terminal_set_group(group)?;
    Ok(())
}

#[unsafe(no_mangle)]
pub extern "C" fn tcgetpgrp(fd: c_int) -> Pid {
    pid_status(foreground(fd))
}

#[unsafe(no_mangle)]
pub extern "C" fn tcsetpgrp(fd: c_int, group: Pid) -> c_int {
    errno::status(set_foreground(fd, group).map(|()| 0))
}

#[unsafe(no_mangle)]
pub extern "C" fn tcsetsid(fd: c_int, pid: Pid) -> c_int {
    let attached = processes()
        .and_then(|p| Ok(p.getpid()?))
        .and_then(|own| match wire_pid(pid)? == own {
            true => make_controlling(fd),
            false => Err(Errno(EPERM)),
        });
    errno::status(attached.map(|()| 0))
}

pub(crate) fn foreground_into(fd: c_int, out: *mut Pid) -> Result<(), Errno> {
    let group = foreground(fd)?;
    unsafe { out.write(group) };
    Ok(())
}

pub(crate) fn foreground_from(fd: c_int, group: *const Pid) -> Result<(), Errno> {
    set_foreground(fd, unsafe { group.read() })
}

pub(crate) fn is_quiet() -> bool {
    TERMINALS.is_free()
}

pub(crate) fn is_alive(pid: u32) -> bool {
    let found = processes().map(|client| client.watch_exit(u64::from(pid), 0, None));
    !matches!(found, Ok(Ok(Some(_)) | Err(hxproto::proc::Error::NoChild)))
}
