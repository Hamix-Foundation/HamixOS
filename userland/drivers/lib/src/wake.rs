use hxproto::Cap;
use hxproto::device::{self, Client};
use hxrt::ipc::Notification;
use hxrt::sys;
use hxrt::sys::abi::CPtr;
use hxrt::sys::invoke::{irq_handler_ack, irq_handler_set_notification};
pub use hxrt::time::Timer;

use crate::DeviceError;
use crate::pci::Function;

pub fn ticks_per_second() -> u64 {
    hxrt::start_info().map_or(0, |s| s.counter_frequency as u64)
}

pub fn ticks_after_ns(ns: u64) -> u64 {
    sys::counter().saturating_add(hxrt::time::ns_to_ticks(ns))
}

pub struct Interrupt(CPtr);

impl Interrupt {
    pub fn of(devices: &Client, function: &Function, signal: Notification) -> Result<Option<Self>, DeviceError> {
        match devices.interrupt(function.index) {
            Ok(Cap::Slot(handler)) => {
                irq_handler_set_notification(handler, signal.0)?;
                Ok(Some(Self(handler)))
            }
            Err(device::Error::Unsupported) => Ok(None),
            Ok(_) => Err(DeviceError::Malformed),
            Err(e) => Err(e.into()),
        }
    }

    pub fn ps2(devices: &Client, of_pointer: bool, signal: Notification) -> Result<Self, DeviceError> {
        let Cap::Slot(handler) = devices.ps2_interrupt(of_pointer)? else {
            return Err(DeviceError::Malformed);
        };
        irq_handler_set_notification(handler, signal.0)?;
        Ok(Self(handler))
    }

    pub fn ack(&self) {
        let _ = irq_handler_ack(self.0);
    }
}
