use core::ffi::c_int;

use hxproto::window;
use hxrt::ipc::Endpoint;

use crate::cred::Uid;
use crate::errno::{EIO, ENODEV, EPERM, Errno};

fn give(user: Uid) -> Result<(), Errno> {
    let service = hxrt::lookup(window::SERVICE).ok_or(Errno(ENODEV))?;
    let display = window::Client::connect(Endpoint(service)).map_err(|_| Errno(EIO))?;
    display.seat(user).map_err(|e| match e {
        window::Error::NotPermitted => Errno(EPERM),
        _ => Errno(EIO),
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn hxseat_give(user: Uid) -> c_int {
    match give(user) {
        Ok(()) => 0,
        Err(e) => {
            crate::errno::set(e);
            -1
        }
    }
}
