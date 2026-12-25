use alloc::vec::Vec;

use hxrt::ipc::Notification;
use hxrt::sys::abi::CPtr;

use crate::errno::{EAGAIN, EINTR, ENOMEM, Errno};
use crate::park::{self, Wake};
use crate::spin::Spin;

static WAITERS: Spin<Vec<CPtr>> = Spin::new(Vec::new());

pub fn wake_all() {
    WAITERS.with(|w| w.iter().for_each(|&waker| Notification(waker).signal()));
}

struct Registered(CPtr);

impl Registered {
    fn new(waker: CPtr) -> Result<Self, Errno> {
        WAITERS.with(|w| {
            w.try_reserve(1).map_err(|_| Errno(ENOMEM))?;
            w.push(waker);
            Ok(Self(waker))
        })
    }
}

impl Drop for Registered {
    fn drop(&mut self) {
        WAITERS.with(|w| {
            if let Some(i) = w.iter().position(|&c| c == self.0) {
                w.swap_remove(i);
            }
        });
    }
}

pub fn wait(mut take: impl FnMut() -> Option<u8>, deadline: Option<u64>) -> Result<u8, Errno> {
    let parker = park::current()?;
    let _registered = Registered::new(parker.waker)?;
    loop {
        if let Some(number) = take() {
            return Ok(number);
        }
        match parker.sleep(deadline)? {
            Wake::Signalled => {}
            Wake::Expired => return Err(Errno(EAGAIN)),
            Wake::Interrupted => return Err(Errno(EINTR)),
        }
    }
}

pub(super) fn is_quiet() -> bool {
    WAITERS.is_free()
}

pub(super) fn forget_all() {
    WAITERS.with(Vec::clear);
}
