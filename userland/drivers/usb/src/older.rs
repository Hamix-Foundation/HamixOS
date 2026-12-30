use alloc::string::String;
use core::fmt;

use hxdriver::dma::{self, Block};
use hxdriver::pci::Function;
use hxdriver::{DeviceError, Mmio};
use hxhid::{Gesture, Pointer};
use hxproto::device::Client;
use hxrt::space::PAGE_SIZE;
use hxrt::time;
use hxusbhost::hid::Feed;
use hxusbhost::request::UsbError;
use hxusbhost::tree::{Board, SHARED_BYTES};

use crate::inputs::Inputs;

const REGISTER_BAR: u8 = 0;

pub struct Machine {
    registers: Mmio,
    offset: usize,
    shared: Block,
    inputs: Inputs,
    name: String,
}

pub fn refusal(e: UsbError) -> DeviceError {
    match e {
        UsbError::Timeout => DeviceError::Unresponsive,
        UsbError::NoMemory => DeviceError::Unsupported,
        _ => DeviceError::Malformed,
    }
}

impl Machine {
    pub fn new(devices: &Client, function: &Function, name: &str, offset: usize) -> Result<Self, DeviceError> {
        Ok(Self {
            registers: Mmio::bar(devices, function, REGISTER_BAR, 0, PAGE_SIZE)?,
            offset,
            shared: Block::new(SHARED_BYTES)?,
            inputs: Inputs::connect(),
            name: name.into(),
        })
    }
}

impl Board for Machine {
    fn read(&self, register: usize) -> u32 {
        self.registers.read(self.offset + register)
    }

    fn write(&self, register: usize, value: u32) {
        self.registers.write(self.offset + register, value);
    }

    fn load(&self, offset: usize) -> u32 {
        self.shared.read(offset)
    }

    fn store(&self, offset: usize, value: u32) {
        self.shared.write(offset, value);
    }

    fn copy_out(&self, offset: usize, out: &mut [u8]) {
        self.shared.copy_out(offset, out);
    }

    fn settle(&self) {
        dma::barrier();
    }

    fn bus_address(&self) -> u64 {
        self.shared.phys()
    }

    fn now_ns(&self) -> u64 {
        time::monotonic_ns()
    }

    fn pause(&self, ns: u64) {
        let _ = time::sleep_ns(ns);
    }

    fn say(&self, text: fmt::Arguments) {
        hxrt::println!("hxusb: {}: {text}", self.name);
    }
}

impl Feed for Machine {
    fn attach(&self, repeats: bool) -> Result<Option<u32>, UsbError> {
        self.inputs.attach(repeats)
    }

    fn detach(&self, id: u32) {
        self.inputs.detach(id);
    }

    fn key(&self, id: u32, code: u16, pressed: bool) {
        self.inputs.key(id, code, pressed);
    }

    fn pointer(&self, id: u32, pointer: &Pointer) {
        self.inputs.pointer(id, pointer);
    }

    fn gesture(&self, id: u32, gesture: &Gesture) {
        self.inputs.gesture(id, gesture);
    }

    fn now_ms(&self) -> u64 {
        self.inputs.now_ms()
    }
}
