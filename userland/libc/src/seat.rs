use core::ffi::c_int;

use hxproto::window;
use hxrt::ipc::Endpoint;

use crate::cred::Uid;
use crate::errno::{EINVAL, EIO, ENODEV, EPERM, Errno};
use crate::job::Pid;

fn display() -> Result<window::Client, Errno> {
    let service = hxrt::lookup(window::SERVICE).ok_or(Errno(ENODEV))?;
    window::Client::connect(Endpoint(service)).map_err(|_| Errno(EIO))
}

fn refusal(e: window::Error) -> Errno {
    match e {
        window::Error::NotPermitted => Errno(EPERM),
        _ => Errno(EIO),
    }
}

fn report(answer: Result<(), Errno>) -> c_int {
    match answer {
        Ok(()) => 0,
        Err(e) => {
            crate::errno::set(e);
            -1
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn hxseat_give(user: Uid) -> c_int {
    report(display().and_then(|d| d.seat(user).map_err(refusal)))
}

#[unsafe(no_mangle)]
pub extern "C" fn hxseat_shell(process: Pid) -> c_int {
    let appointed = u64::try_from(process).map_err(|_| Errno(EINVAL));
    report(appointed.and_then(|process| display()?.appoint_shell(process).map_err(refusal)))
}
