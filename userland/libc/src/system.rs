use core::ffi::{c_char, c_int};

use alloc::string::String;
use alloc::vec::Vec;

use hxproto::init::{self, CONTROL_SOCKET, REQUEST_BYTES};
use hxproto::proc::{self, DEFAULT_HOST_NAME};
use hxproto::{Bytes, Cap, vfs};

use crate::errno::{self, EFAULT, EINVAL, ENOTSUP, EPERM, Errno};

pub const SYS_NMLN: usize = 256;
pub const RB_AUTOBOOT: c_int = 0;
pub const RB_NOSYNC: c_int = 0x4;
pub const RB_HALT: c_int = 0x8;
pub const RB_POWEROFF: c_int = 0x4000;

pub(crate) const SYSNAME: &str = "HamixOS";
pub(crate) const RELEASE: &str = env!("CARGO_PKG_VERSION");
const VERSION: &str = "MicroHX";

#[cfg(target_arch = "x86_64")]
pub(crate) const MACHINE: &str = "x86_64";
#[cfg(target_arch = "aarch64")]
pub(crate) const MACHINE: &str = "aarch64";
#[cfg(target_arch = "riscv64")]
pub(crate) const MACHINE: &str = "riscv64";

type Field = [c_char; SYS_NMLN];

#[repr(C)]
pub struct Utsname {
    pub sysname: Field,
    pub nodename: Field,
    pub release: Field,
    pub version: Field,
    pub machine: Field,
}

fn processes() -> Result<proc::Client, Errno> {
    let service = crate::state::lock()?.processes()?.service;
    Ok(crate::state::proc_client(service))
}

pub(crate) fn host_name() -> String {
    let known = processes().and_then(|p| p.host_name().map_err(Errno::from));
    match known {
        Ok(name) => String::from_utf8_lossy(name.as_slice()).into_owned(),
        Err(_) => String::from(DEFAULT_HOST_NAME),
    }
}

pub(crate) fn set_host_name(name: &[u8]) -> Result<(), Errno> {
    let name = Bytes::from_slice(name).ok_or(Errno(EINVAL))?;
    processes()?.set_host_name(name).map_err(Errno::from)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sethostname(name: *const c_char, length: c_int) -> c_int {
    let changed = match (name.is_null(), usize::try_from(length)) {
        (true, _) => Err(Errno(EFAULT)),
        (_, Err(_)) => Err(Errno(EINVAL)),
        (false, Ok(length)) => set_host_name(unsafe { core::slice::from_raw_parts(name.cast(), length) }),
    };
    errno::status(changed.map(|()| 0))
}

fn field(text: &str) -> Field {
    let mut out = [0; SYS_NMLN];
    for (slot, &b) in out.iter_mut().zip(text.as_bytes().iter().take(SYS_NMLN - 1)) {
        *slot = b as c_char;
    }
    out
}

#[unsafe(no_mangle)]
pub extern "C" fn uname(out: *mut Utsname) -> c_int {
    if out.is_null() {
        errno::set(Errno(EFAULT));
        return -1;
    }
    let filled = Utsname {
        sysname: field(SYSNAME),
        nodename: field(&host_name()),
        release: field(RELEASE),
        version: field(VERSION),
        machine: field(MACHINE),
    };
    unsafe { out.write(filled) };
    0
}

fn ask_init(request: &str) -> Result<Vec<u8>, Errno> {
    let root = crate::state::file(crate::state::lock()?.files()?.root);
    let socket = root.open_socket()?;
    let path = vfs::path(CONTROL_SOCKET)?;
    let answer = root
        .connect_socket(Cap::Slot(socket.endpoint().0), path)
        .and_then(|()| socket.write_all(request.as_bytes()))
        .and_then(|()| socket.read(REQUEST_BYTES as u32));
    let _ = socket.release();
    Ok(answer?.as_slice().to_vec())
}

fn restart_or_stop(howto: c_int) -> Result<c_int, Errno> {
    if crate::cred::geteuid() != 0 {
        return Err(Errno(EPERM));
    }
    let goal = match howto & !RB_NOSYNC {
        RB_AUTOBOOT => init::REBOOT,
        kind if kind & RB_POWEROFF != 0 => init::POWER_OFF,
        kind if kind & RB_HALT != 0 => init::HALT,
        _ => return Err(Errno(EINVAL)),
    };
    if howto & RB_NOSYNC == 0 {
        crate::stat::sync();
    }
    let answer = ask_init(&alloc::format!("{goal} {}\n", init::AT_ONCE))?;
    match answer.trim_ascii_end() == init::DONE.as_bytes() {
        true => Ok(0),
        false => Err(Errno(ENOTSUP)),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn reboot(howto: c_int) -> c_int {
    errno::status(restart_or_stop(howto))
}
