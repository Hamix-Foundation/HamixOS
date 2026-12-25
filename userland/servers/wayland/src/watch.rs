use hxproto::{Cap, vfs};
use hxrt::ipc::Notification;

pub const LISTENER_BIT: u32 = 1;
pub const TRANSFER_BIT: u32 = 2;
pub const FRAME_BIT: u32 = 3;
pub const FIRST_CLIENT_BIT: u32 = 4;

pub struct Watch {
    waker: Notification,
    mask: usize,
    armed: u16,
}

impl Watch {
    pub const fn new(waker: Notification, bit: u32) -> Self {
        Self {
            waker,
            mask: 1 << bit,
            armed: 0,
        }
    }

    pub const fn bit(&self) -> u32 {
        self.mask.trailing_zeros()
    }

    pub fn arm(&mut self, file: &vfs::Client, events: u16) -> bool {
        if self.armed == events {
            return false;
        }
        match file.poll(events, Some(Cap::Slot(self.waker.0))) {
            Ok(0) => {
                self.armed = events;
                false
            }
            Ok(_) => {
                self.armed = 0;
                true
            }
            Err(_) => {
                self.armed = events;
                true
            }
        }
    }

    pub fn fired(&mut self, badges: usize) {
        if badges & self.mask != 0 {
            self.armed = 0;
        }
    }

    pub fn release(self) {
        let _ = self.waker.destroy();
    }
}
