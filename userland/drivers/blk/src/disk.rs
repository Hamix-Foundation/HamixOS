use hxdriver::DeviceError;
use hxdriver::pci::Function;
use hxdriver::wake::{Interrupt, Timer, ticks_after_ns};
use hxproto::blk::Geometry;
use hxproto::device;
use hxrt::ipc::Notification;
use hxrt::sys;

const REQUEST_TIMEOUT_NS: u64 = 30_000_000_000;
const POLLS_PER_SECOND: u64 = 2000;
const STATE_CHECK_NS: u64 = 1_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Read,
    Write,
    Flush,
}

pub struct Span<'a> {
    pub pages: &'a [u64],
    #[cfg_attr(not(feature = "orangepi-zero2w"), expect(dead_code))]
    pub bytes: &'a mut [u8],
}

pub trait Disk {
    fn kind(&self) -> &'static str;
    fn geometry(&self) -> Geometry;
    fn has_interrupt(&self) -> bool;
    fn transfer(&mut self, operation: Operation, first: u64, span: Span) -> bool;
    fn flush(&mut self) -> bool;
}

pub struct Completion {
    signal: Notification,
    interrupt: Option<Interrupt>,
    timeout: Timer,
    _poll: Option<Timer>,
}

impl Completion {
    pub fn new(devices: &device::Client, function: &Function) -> Result<Self, DeviceError> {
        let signal = Notification::new()?;
        let interrupt = Interrupt::of(devices, function, signal)?;
        let poll = match interrupt {
            Some(_) => None,
            None => Some(Timer::periodic(signal, POLLS_PER_SECOND)?),
        };
        Ok(Self {
            signal,
            interrupt,
            timeout: Timer::new(signal)?,
            _poll: poll,
        })
    }

    pub fn has_interrupt(&self) -> bool {
        self.interrupt.is_some()
    }

    pub fn wait_for(&self, mut is_done: impl FnMut() -> bool) -> bool {
        let deadline = ticks_after_ns(REQUEST_TIMEOUT_NS);
        self.timeout.at(deadline);
        while !is_done() {
            if sys::counter() >= deadline {
                return false;
            }
            self.signal.wait();
            if let Some(interrupt) = &self.interrupt {
                interrupt.ack();
            }
        }
        true
    }
}

pub fn settles(within_ns: u64, mut is_settled: impl FnMut() -> bool) -> bool {
    let deadline = ticks_after_ns(within_ns);
    loop {
        if is_settled() {
            return true;
        }
        if sys::counter() >= deadline || hxrt::time::sleep_ns(STATE_CHECK_NS).is_err() {
            return is_settled();
        }
    }
}
