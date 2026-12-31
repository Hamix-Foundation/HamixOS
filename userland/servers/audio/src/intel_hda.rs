use alloc::vec::Vec;

use hxdriver::dma::{Page, barrier};
use hxdriver::pci::Function;
use hxdriver::{DeviceError, Mmio};
use hxhda::{Codec, Jack, Link, RATE, STREAM_FORMAT};
use hxproto::device::Client;
use hxrt::println;
use hxrt::time::{monotonic_ns, sleep_ns};

use crate::sound::{FRAME_BYTES, PERIODS, PERIODS_PER_SECOND, Sound};

pub const CLASS: u32 = 0x0403;

const REGISTER_BYTES: usize = 0x1000;
const CAPABILITIES: usize = 0x00;
const CONTROL: usize = 0x08;
const CODECS: usize = 0x0e;
const INTERRUPTS: usize = 0x20;
const POSITION_BASE: usize = 0x70;
const COMMANDS: usize = 0x40;
const ANSWERS: usize = 0x50;
const RING_HIGH: usize = 0x04;
const RING_WRITE: usize = 0x08;
const COMMAND_READ: usize = 0x4a;
const ANSWERS_EXPECTED: usize = 0x5a;
const RING_CONTROL: usize = 0x0c;
const ANSWERS_STATUS: usize = 0x5d;
const RING_SIZE: usize = 0x0e;
const STREAMS: usize = 0x80;
const STREAM_STRIDE: usize = 0x20;
const STREAM_STATUS: usize = 0x03;
const STREAM_POSITION: usize = 0x04;
const STREAM_LENGTH: usize = 0x08;
const STREAM_LAST: usize = 0x0c;
const STREAM_SHAPE: usize = 0x12;
const STREAM_LIST: usize = 0x18;

const OUT_OF_RESET: u32 = 1;
const RUNS: u8 = 1 << 1;
const ANSWER_INTERRUPT: u8 = 1 << 0;
const RESET_POINTER: u16 = 1 << 15;
const ALL_INTERRUPTS: u32 = 1 << 31;
const STREAM_RESET: u8 = 1 << 0;
const STREAM_RUNS: u8 = 1 << 1;
const STREAM_REPORTS: u8 = 1 << 2;
const STREAM_EVENTS: u8 = 0b111 << 2;
const STREAM_TAG: u8 = 1;
const MOST_CODECS: u8 = 15;

const ANSWERS_AT: usize = 2048;
const ANSWER_BYTES: usize = 8;
const LIST_ENTRY: usize = 16;
const REPORTS: u32 = 1;
const UNASKED: u32 = 1 << 4;

const PATIENCE_NS: u64 = 100_000_000;
const PAUSE_NS: u64 = 20_000;
const CODEC_WAKE_NS: u64 = 2_000_000;
const JACK_CHECK_NS: u64 = 500_000_000;
const PERIOD_BYTES: usize = (RATE / PERIODS_PER_SECOND) as usize * FRAME_BYTES;

struct Controller {
    registers: Mmio,
    rings: Page,
    ring_entries: u16,
    written: u16,
    read: u16,
}

fn wait(mut is_ready: impl FnMut() -> bool) -> Result<(), DeviceError> {
    let deadline = monotonic_ns() + PATIENCE_NS;
    while !is_ready() {
        if monotonic_ns() >= deadline {
            return Err(DeviceError::Unresponsive);
        }
        sleep_ns(PAUSE_NS).map_err(|_| DeviceError::Unresponsive)?;
    }
    Ok(())
}

impl Controller {
    fn set_wide(&self, at: usize, address: u64) {
        self.registers.write(at, address as u32);
        self.registers.write(at + RING_HIGH, (address >> 32) as u32);
    }

    fn reset(&self) -> Result<(), DeviceError> {
        let registers = &self.registers;
        registers.write(COMMANDS + RING_CONTROL, 0u8);
        registers.write(ANSWERS + RING_CONTROL, 0u8);
        registers.write(CONTROL, registers.read::<u32>(CONTROL) & !OUT_OF_RESET);
        wait(|| registers.read::<u32>(CONTROL) & OUT_OF_RESET == 0)?;
        sleep_ns(CODEC_WAKE_NS).map_err(|_| DeviceError::Unresponsive)?;
        registers.write(CONTROL, OUT_OF_RESET);
        wait(|| registers.read::<u32>(CONTROL) & OUT_OF_RESET != 0)?;
        sleep_ns(CODEC_WAKE_NS).map_err(|_| DeviceError::Unresponsive)
    }

    fn largest_ring(&self, base: usize) -> u16 {
        let size: u8 = self.registers.read(base + RING_SIZE);
        let (code, entries) = match size >> 4 {
            abilities if abilities & 0b100 != 0 => (2, 256),
            abilities if abilities & 0b010 != 0 => (1, 16),
            _ => (0, 2),
        };
        self.registers.write(base + RING_SIZE, size & !0b11 | code);
        entries
    }

    fn start_rings(&mut self) -> Result<(), DeviceError> {
        self.ring_entries = self.largest_ring(COMMANDS);
        if self.largest_ring(ANSWERS) != self.ring_entries {
            return Err(DeviceError::Unsupported);
        }
        let registers = &self.registers;
        self.set_wide(COMMANDS, self.rings.phys());
        self.set_wide(ANSWERS, self.rings.phys() + ANSWERS_AT as u64);
        registers.write(COMMANDS + RING_WRITE, 0u16);
        registers.write(COMMAND_READ, RESET_POINTER);
        let _ = wait(|| registers.read::<u16>(COMMAND_READ) & RESET_POINTER != 0);
        registers.write(COMMAND_READ, 0u16);
        wait(|| registers.read::<u16>(COMMAND_READ) & RESET_POINTER == 0)?;
        registers.write(ANSWERS + RING_WRITE, RESET_POINTER);
        registers.write(ANSWERS_EXPECTED, 1u16);
        registers.write(COMMANDS + RING_CONTROL, RUNS);
        registers.write(ANSWERS + RING_CONTROL, RUNS | ANSWER_INTERRUPT);
        Ok(())
    }

    fn answer(&mut self) -> Option<u32> {
        while self.registers.read::<u16>(ANSWERS + RING_WRITE) % self.ring_entries != self.read {
            self.read = (self.read + 1) % self.ring_entries;
            barrier();
            let at = ANSWERS_AT + usize::from(self.read) * ANSWER_BYTES;
            let (value, details) = (self.rings.read::<u32>(at), self.rings.read::<u32>(at + 4));
            if details & UNASKED == 0 {
                return Some(value);
            }
        }
        None
    }
}

impl Link for Controller {
    fn command(&mut self, word: u32) -> Result<u32, hxhda::Error> {
        while self.answer().is_some() {}
        self.written = (self.written + 1) % self.ring_entries;
        self.rings.write(usize::from(self.written) * size_of::<u32>(), word);
        barrier();
        self.registers.write(COMMANDS + RING_WRITE, self.written);
        let mut answer = None;
        let answered = wait(|| {
            answer = self.answer();
            answer.is_some()
        });
        self.registers.write(ANSWERS_STATUS, 0b101u8);
        match (answered, answer) {
            (Ok(()), Some(answer)) => Ok(answer),
            _ => Err(hxhda::Error::Silent),
        }
    }
}

pub struct IntelHda {
    controller: Controller,
    codec: Codec,
    stream: usize,
    list: Page,
    periods: Vec<Page>,
    next: usize,
    checked: u64,
}

fn first_codec(controller: &mut Controller) -> Result<Codec, DeviceError> {
    let present: u16 = controller.registers.read(CODECS);
    let mut reason = DeviceError::NotFound;
    for address in (0..MOST_CODECS).filter(|address| present & 1 << address != 0) {
        match Codec::open(controller, address, STREAM_TAG) {
            Ok(codec) => return Ok(codec),
            Err(hxhda::Error::NoOutput) => {}
            Err(hxhda::Error::Silent) => reason = DeviceError::Unresponsive,
        }
    }
    Err(reason)
}

impl IntelHda {
    pub fn open(devices: &Client, function: &Function) -> Result<Self, DeviceError> {
        function.enable(devices)?;
        let mut controller = Controller {
            registers: Mmio::bar(devices, function, 0, 0, REGISTER_BYTES)?,
            rings: Page::new()?,
            ring_entries: 0,
            written: 0,
            read: 0,
        };
        controller.reset()?;
        let abilities: u16 = controller.registers.read(CAPABILITIES);
        let (inputs, outputs) = (usize::from(abilities >> 8 & 0xf), abilities >> 12);
        if outputs == 0 {
            return Err(DeviceError::Unsupported);
        }
        controller.registers.write(INTERRUPTS, 0u32);
        controller.set_wide(POSITION_BASE, 0);
        controller.start_rings()?;
        let codec = first_codec(&mut controller)?;
        let mut periods = Vec::new();
        for _ in 0..PERIODS {
            periods.push(Page::new()?);
        }
        let mut sound = Self {
            controller,
            codec,
            stream: inputs,
            list: Page::new()?,
            periods,
            next: 0,
            checked: 0,
        };
        sound.prepare()?;
        Ok(sound)
    }

    pub fn codec(&self) -> u32 {
        self.codec.vendor
    }

    pub fn outputs(&self) -> usize {
        self.codec.outputs()
    }

    fn at(&self, register: usize) -> usize {
        STREAMS + self.stream * STREAM_STRIDE + register
    }

    fn prepare(&mut self) -> Result<(), DeviceError> {
        let control = self.at(0);
        let registers = &self.controller.registers;
        registers.write(control, 0u8);
        registers.write(control, STREAM_RESET);
        wait(|| registers.read::<u8>(control) & STREAM_RESET != 0)?;
        registers.write(control, 0u8);
        wait(|| registers.read::<u8>(control) & STREAM_RESET == 0)?;
        for (index, page) in self.periods.iter().enumerate() {
            let entry = index * LIST_ENTRY;
            self.list.write(entry, page.phys());
            self.list.write(entry + 8, PERIOD_BYTES as u32);
            self.list.write(entry + 12, REPORTS);
        }
        registers.write(self.at(STREAM_LENGTH), (PERIOD_BYTES * PERIODS) as u32);
        registers.write(self.at(STREAM_LAST), PERIODS as u16 - 1);
        registers.write(self.at(STREAM_SHAPE), STREAM_FORMAT);
        self.controller.set_wide(self.at(STREAM_LIST), self.list.phys());
        registers.write(control + 2, STREAM_TAG << 4);
        Ok(())
    }

    fn playing(&self) -> usize {
        let position: u32 = self.controller.registers.read(self.at(STREAM_POSITION));
        position as usize / PERIOD_BYTES % PERIODS
    }
}

impl Sound for IntelHda {
    fn name(&self) -> &'static str {
        "Intel HD Audio"
    }

    fn rate(&self) -> u32 {
        RATE
    }

    fn samples(&mut self, period: usize) -> &mut [u8] {
        match self.periods.get_mut(period) {
            Some(page) => page.bytes_mut(0, PERIOD_BYTES),
            None => &mut [],
        }
    }

    fn submit(&mut self, _: usize) {
        barrier();
    }

    fn start(&mut self) -> Result<(), DeviceError> {
        let registers = &self.controller.registers;
        registers.write(self.at(STREAM_STATUS), STREAM_EVENTS);
        registers.write(INTERRUPTS, ALL_INTERRUPTS | 1 << self.stream);
        registers.write(self.at(0), STREAM_RUNS | STREAM_REPORTS);
        Ok(())
    }

    fn played(&mut self) -> Option<usize> {
        self.controller.registers.write(self.at(STREAM_STATUS), STREAM_EVENTS);
        if self.playing() == self.next {
            return None;
        }
        let done = self.next;
        self.next = (self.next + 1) % PERIODS;
        Some(done)
    }

    fn look_around(&mut self) {
        let now = monotonic_ns();
        if now.saturating_sub(self.checked) < JACK_CHECK_NS {
            return;
        }
        self.checked = now;
        match self.codec.follow_jack(&mut self.controller) {
            Ok(Some(Jack::Headphones)) => println!("hxaudio: headphones are plugged in"),
            Ok(Some(Jack::Speakers)) => println!("hxaudio: sound goes to the speakers"),
            Ok(None) | Err(_) => {}
        }
    }
}

impl Drop for IntelHda {
    fn drop(&mut self) {
        self.controller.registers.write(self.at(0), 0u8);
        self.controller.registers.write(INTERRUPTS, 0u32);
        let _ = self.controller.reset();
    }
}
