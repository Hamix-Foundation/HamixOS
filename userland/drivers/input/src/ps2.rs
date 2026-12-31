use alloc::vec::Vec;

use hxdriver::DeviceError;
use hxdriver::wake::{Interrupt, ticks_after_ns};
use hxhid::{Contacts, Touchpad, alps, synaptics};
use hxproto::Cap;
use hxproto::device::{Client, PS2_COMMAND, PS2_DATA};
use hxproto::input::{
    BUTTON_EXTRA, BUTTON_LEFT, BUTTON_MIDDLE, BUTTON_RIGHT, BUTTON_SIDE, PRESSED, PointerEvent, RELEASED,
};
use hxrt::ipc::Notification;
use hxrt::println;
use hxrt::sync::Mutex;
use hxrt::sys;
use hxrt::sys::abi::CPtr;
use hxrt::sys::invoke::{io_port_in8, io_port_out8};

use crate::hub::{Hub, INTERNAL, SourceId};

const HAS_OUTPUT: u8 = 1 << 0;
const INPUT_BUSY: u8 = 1 << 1;
const FROM_POINTER: u8 = 1 << 5;
const NOTHING_THERE: u8 = 0xff;

const READ_CONFIGURATION: u8 = 0x20;
const WRITE_CONFIGURATION: u8 = 0x60;
const DISABLE_POINTER: u8 = 0xa7;
const ENABLE_POINTER: u8 = 0xa8;
const TEST_CONTROLLER: u8 = 0xaa;
const DISABLE_KEYBOARD: u8 = 0xad;
const ENABLE_KEYBOARD: u8 = 0xae;
const TO_POINTER: u8 = 0xd4;
const CONTROLLER_IS_FINE: u8 = 0x55;

const KEYBOARD_INTERRUPT: u8 = 1 << 0;
const POINTER_INTERRUPT: u8 = 1 << 1;
const KEYBOARD_OFF: u8 = 1 << 4;
const POINTER_OFF: u8 = 1 << 5;
const TRANSLATES: u8 = 1 << 6;

const PLAIN_SCALE: u8 = 0xe6;
const DOUBLE_SCALE: u8 = 0xe7;
const STREAM: u8 = 0xea;
const UNWRAP: u8 = 0xec;
const REMOTE: u8 = 0xf0;
const RESET: u8 = 0xff;
const SET_RESOLUTION: u8 = 0xe8;
const STATUS: u8 = 0xe9;
const TOUCHPAD_MODE_RATE: u8 = 20;
const NS_PER_MS: u64 = 1_000_000;
const SET_RATE: u8 = 0xf3;
const IDENTIFY: u8 = 0xf2;
const REPORT: u8 = 0xf4;
const RESTORE_DEFAULTS: u8 = 0xf6;
const ACCEPTED: u8 = 0xfa;
const RESEND: u8 = 0xfe;
const ATTEMPTS: usize = 3;
const WHEEL_KNOCK: [u8; 3] = [200, 100, 80];
const BUTTON_KNOCK: [u8; 3] = [200, 200, 80];
const REPORTS_PER_SECOND: u8 = 100;
const HAS_WHEEL: u8 = 3;
const HAS_SIDE_BUTTONS: u8 = 4;

const ANSWER_NS: u64 = 250_000_000;
const RESET_NS: u64 = 2_000_000_000;
const TRAILING_NS: u64 = 20_000_000;
const PASSED: u8 = 0xaa;
const NIBBLE_RATES: [u8; 7] = [10, 20, 40, 60, 80, 100, 200];
const MOST_STALE_BYTES: usize = 256;
const MOST_BYTES_AT_ONCE: usize = 1024;

const EXTENDED: u8 = 0xe0;
const PAUSE_SEQUENCE: u8 = 0xe1;
const PAUSE_TAIL: u8 = 2;
const IS_RELEASE: u8 = 1 << 7;
const KEY_PAUSE: u16 = 119;
const LAST_PLAIN: u8 = 0x58;

const SYNC: u8 = 1 << 3;
const X_NEGATIVE: u8 = 1 << 4;
const Y_NEGATIVE: u8 = 1 << 5;
const OVERFLOW: u8 = 0b11 << 6;

fn plain_key(scan: u8) -> Option<u16> {
    Some(match scan {
        0x54 => 99,
        0x01..=LAST_PLAIN => scan.into(),
        0x70 => 93,
        0x73 => 89,
        0x79 => 92,
        0x7b => 94,
        0x7d => 124,
        _ => return None,
    })
}

fn extended_key(scan: u8) -> Option<u16> {
    Some(match scan {
        0x10 => 165,
        0x19 => 163,
        0x1c => 96,
        0x1d => 97,
        0x20 => 113,
        0x21 => 140,
        0x22 => 164,
        0x24 => 166,
        0x2e => 114,
        0x30 => 115,
        0x32 => 172,
        0x35 => 98,
        0x37 => 99,
        0x38 => 100,
        0x46 => KEY_PAUSE,
        0x47 => 102,
        0x48 => 103,
        0x49 => 104,
        0x4b => 105,
        0x4d => 106,
        0x4f => 107,
        0x50 => 108,
        0x51 => 109,
        0x52 => 110,
        0x53 => 111,
        0x5b => 125,
        0x5c => 126,
        0x5d => 127,
        0x5e => 116,
        0x5f => 142,
        0x63 => 143,
        _ => return None,
    })
}

#[derive(Default)]
enum Prefix {
    #[default]
    None,
    Extended,
    Pause(u8),
}

#[derive(Default)]
struct Scanner(Prefix);

impl Scanner {
    fn take(&mut self, byte: u8) -> Option<(u16, u8)> {
        let action = if byte & IS_RELEASE == 0 { PRESSED } else { RELEASED };
        let scan = byte & !IS_RELEASE;
        let key = match (core::mem::take(&mut self.0), byte) {
            (Prefix::Pause(left), _) if left > 1 => {
                self.0 = Prefix::Pause(left - 1);
                None
            }
            (Prefix::Pause(_), _) => Some(KEY_PAUSE),
            (_, EXTENDED) => {
                self.0 = Prefix::Extended;
                None
            }
            (_, PAUSE_SEQUENCE) => {
                self.0 = Prefix::Pause(PAUSE_TAIL);
                None
            }
            (Prefix::Extended, _) => extended_key(scan),
            (Prefix::None, _) => plain_key(scan),
        };
        key.map(|code| (code, action))
    }
}

struct Packets {
    bytes: [u8; 4],
    filled: usize,
    model: u8,
    buttons: u8,
}

fn moved(value: u8, is_negative: bool) -> i32 {
    i32::from(value) - if is_negative { 256 } else { 0 }
}

impl Packets {
    fn length(&self) -> usize {
        match self.model {
            HAS_WHEEL | HAS_SIDE_BUTTONS => 4,
            _ => 3,
        }
    }

    fn take(&mut self, byte: u8) -> Option<PointerEvent> {
        if self.filled == 0 && byte & SYNC == 0 {
            return None;
        }
        self.bytes[self.filled] = byte;
        self.filled += 1;
        if self.filled < self.length() {
            return None;
        }
        self.filled = 0;
        let [flags, x, y, extra] = self.bytes;
        let (x, y) = match flags & OVERFLOW {
            0 => (moved(x, flags & X_NEGATIVE != 0), -moved(y, flags & Y_NEGATIVE != 0)),
            _ => (0, 0),
        };
        let wheel = match self.model {
            HAS_WHEEL => -i32::from(extra as i8),
            HAS_SIDE_BUTTONS => -i32::from((extra << 4) as i8 >> 4),
            _ => 0,
        };
        let pressed = [
            (flags & 1 << 0 != 0, BUTTON_LEFT),
            (flags & 1 << 1 != 0, BUTTON_RIGHT),
            (flags & 1 << 2 != 0, BUTTON_MIDDLE),
            (self.model == HAS_SIDE_BUTTONS && extra & 1 << 4 != 0, BUTTON_SIDE),
            (self.model == HAS_SIDE_BUTTONS && extra & 1 << 5 != 0, BUTTON_EXTRA),
        ];
        let buttons = pressed
            .iter()
            .filter(|(is_down, _)| *is_down)
            .fold(0, |all, (_, bit)| all | bit);
        let event = PointerEvent {
            absolute: false,
            x,
            y,
            wheel,
            buttons,
            ..PointerEvent::default()
        };
        let has_news = (x, y, wheel) != (0, 0, 0) || buttons != self.buttons;
        self.buttons = buttons;
        has_news.then_some(event)
    }
}

#[derive(Clone, Copy)]
enum Maker {
    Synaptics,
    Alps(alps::Kind),
}

struct Pad {
    maker: Maker,
    bytes: [u8; synaptics::PACKET_BYTES],
    filled: usize,
    touchpad: Touchpad,
    stick_buttons: u8,
    pad_buttons: u8,
}

impl Pad {
    fn new(maker: Maker) -> Self {
        let range = match maker {
            Maker::Synaptics => synaptics::X_RANGE,
            Maker::Alps(_) => alps::X_RANGE,
        };
        Self {
            maker,
            bytes: [0; synaptics::PACKET_BYTES],
            filled: 0,
            touchpad: Touchpad::new(range),
            stick_buttons: 0,
            pad_buttons: 0,
        }
    }

    fn is_aligned(&self, byte: u8) -> bool {
        match self.maker {
            Maker::Synaptics => synaptics::is_aligned(self.filled, byte),
            Maker::Alps(_) => alps::is_aligned(self.filled, byte),
        }
    }

    fn take(&mut self, byte: u8) -> Vec<PointerEvent> {
        if !self.is_aligned(byte) {
            self.filled = 0;
            return Vec::new();
        }
        self.bytes[self.filled] = byte;
        self.filled += 1;
        if self.filled < self.bytes.len() {
            return Vec::new();
        }
        self.filled = 0;
        let packet = match self.maker {
            Maker::Synaptics => synaptics::decode(&self.bytes).map(alps::Packet::Touch),
            Maker::Alps(kind) => alps::decode(&self.bytes, kind),
        };
        match packet {
            Some(alps::Packet::Touch(contacts)) => self.touch(&contacts),
            Some(alps::Packet::Stick(stick)) => self.nudge(stick).into_iter().collect(),
            None => Vec::new(),
        }
    }

    fn touch(&mut self, contacts: &Contacts) -> Vec<PointerEvent> {
        let now = hxrt::time::monotonic_ns() / NS_PER_MS;
        let gestures = self.touchpad.update(contacts, now);
        if let Some(last) = gestures.last() {
            self.pad_buttons = last.buttons;
        }
        let with_stick = |gesture| {
            let event = PointerEvent::from(gesture);
            PointerEvent {
                buttons: event.buttons | self.stick_buttons,
                ..event
            }
        };
        gestures.iter().map(with_stick).collect()
    }

    fn nudge(&mut self, stick: alps::Stick) -> Option<PointerEvent> {
        let has_news = (stick.x, stick.y) != (0, 0) || stick.buttons != self.stick_buttons;
        self.stick_buttons = stick.buttons;
        has_news.then(|| PointerEvent {
            x: stick.x,
            y: stick.y,
            buttons: stick.buttons | self.pad_buttons,
            ..PointerEvent::default()
        })
    }
}

enum Pointing {
    Mouse(Packets),
    Touchpad(Pad),
}

impl Pointing {
    fn of(model: Model) -> Self {
        match model {
            Model::Mouse(model) => Self::Mouse(Packets {
                bytes: [0; 4],
                filled: 0,
                model,
                buttons: 0,
            }),
            Model::Touchpad(maker) => Self::Touchpad(Pad::new(maker)),
        }
    }

    fn take(&mut self, byte: u8) -> Vec<PointerEvent> {
        match self {
            Self::Mouse(packets) => packets.take(byte).into_iter().collect(),
            Self::Touchpad(pad) => pad.take(byte),
        }
    }
}

#[derive(Clone, Copy)]
enum Model {
    Mouse(u8),
    Touchpad(Maker),
}

struct Ports {
    data: CPtr,
    command: CPtr,
}

impl Ports {
    fn open(devices: &Client) -> Result<Self, DeviceError> {
        let port = |port| match devices.ps2_port(port)? {
            Cap::Slot(cap) => Ok(cap),
            _ => Err(DeviceError::Malformed),
        };
        Ok(Self {
            data: port(PS2_DATA)?,
            command: port(PS2_COMMAND)?,
        })
    }

    fn status(&self) -> Result<u8, DeviceError> {
        Ok(io_port_in8(self.command, PS2_COMMAND)?)
    }

    fn data(&self) -> Result<u8, DeviceError> {
        Ok(io_port_in8(self.data, PS2_DATA)?)
    }

    fn await_status(&self, bit: u8, wanted: bool) -> Result<(), DeviceError> {
        self.await_status_for(bit, wanted, ANSWER_NS)
    }

    fn await_status_for(&self, bit: u8, wanted: bool, patience_ns: u64) -> Result<(), DeviceError> {
        let deadline = ticks_after_ns(patience_ns);
        while (self.status()? & bit != 0) != wanted {
            if sys::counter() >= deadline {
                return Err(DeviceError::Unresponsive);
            }
            sys::yield_now();
        }
        Ok(())
    }

    fn command(&self, command: u8) -> Result<(), DeviceError> {
        self.await_status(INPUT_BUSY, false)?;
        Ok(io_port_out8(self.command, PS2_COMMAND, command)?)
    }

    fn send(&self, byte: u8) -> Result<(), DeviceError> {
        self.await_status(INPUT_BUSY, false)?;
        Ok(io_port_out8(self.data, PS2_DATA, byte)?)
    }

    fn receive(&self) -> Result<u8, DeviceError> {
        self.receive_within(ANSWER_NS)
    }

    fn receive_within(&self, patience_ns: u64) -> Result<u8, DeviceError> {
        self.await_status_for(HAS_OUTPUT, true, patience_ns)?;
        self.data()
    }

    fn discard_stale(&self) -> Result<(), DeviceError> {
        for _ in 0..MOST_STALE_BYTES {
            if self.status()? & HAS_OUTPUT == 0 {
                return Ok(());
            }
            self.data()?;
        }
        Err(DeviceError::Malformed)
    }

    fn configure(&self, configuration: u8) -> Result<(), DeviceError> {
        self.command(WRITE_CONFIGURATION)?;
        self.send(configuration)
    }

    fn configuration(&self) -> Result<u8, DeviceError> {
        self.command(READ_CONFIGURATION)?;
        self.receive()
    }

    fn ask(&self, unit: Unit, byte: u8) -> Result<(), DeviceError> {
        for _ in 0..ATTEMPTS {
            if unit == Unit::Pointer {
                self.command(TO_POINTER)?;
            }
            self.send(byte)?;
            match self.receive()? {
                ACCEPTED => return Ok(()),
                RESEND => {}
                _ => self.discard_stale()?,
            }
        }
        Err(DeviceError::Unresponsive)
    }

    fn rate(&self, per_second: u8) -> Result<(), DeviceError> {
        self.ask(Unit::Pointer, SET_RATE)?;
        self.ask(Unit::Pointer, per_second)
    }

    fn model_after(&self, knock: [u8; 3]) -> Result<u8, DeviceError> {
        knock.into_iter().try_for_each(|rate| self.rate(rate))?;
        self.ask(Unit::Pointer, IDENTIFY)?;
        self.receive()
    }

    fn start_keyboard(&self) -> Result<(), DeviceError> {
        self.command(ENABLE_KEYBOARD)?;
        self.ask(Unit::Keyboard, RESTORE_DEFAULTS)?;
        self.ask(Unit::Keyboard, REPORT)
    }

    fn send_mode(&self, mode: u8) -> Result<(), DeviceError> {
        self.ask(Unit::Pointer, PLAIN_SCALE)?;
        (0..4).rev().try_for_each(|pair| {
            self.ask(Unit::Pointer, SET_RESOLUTION)?;
            self.ask(Unit::Pointer, mode >> (2 * pair) & 0b11)
        })
    }

    fn status_report(&self) -> Result<[u8; 3], DeviceError> {
        self.ask(Unit::Pointer, STATUS)?;
        Ok([self.receive()?, self.receive()?, self.receive()?])
    }

    fn reset_pointer(&self) -> Result<(), DeviceError> {
        self.ask(Unit::Pointer, RESET)?;
        match self.receive_within(RESET_NS)? {
            PASSED => {
                self.receive()?;
                Ok(())
            }
            _ => Err(DeviceError::Malformed),
        }
    }

    fn is_synaptics(&self) -> Result<bool, DeviceError> {
        self.send_mode(0)?;
        Ok(self.status_report()?[1] == synaptics::IDENTITY)
    }

    fn start_synaptics(&self) -> Result<Model, DeviceError> {
        self.send_mode(synaptics::ABSOLUTE_MODE)?;
        self.rate(TOUCHPAD_MODE_RATE)?;
        self.ask(Unit::Pointer, REPORT)?;
        Ok(Model::Touchpad(Maker::Synaptics))
    }

    fn thrice(&self, command: u8) -> Result<[u8; 3], DeviceError> {
        self.ask(Unit::Pointer, SET_RESOLUTION)?;
        self.ask(Unit::Pointer, 0)?;
        (0..3).try_for_each(|_| self.ask(Unit::Pointer, command))?;
        self.status_report()
    }

    fn alps_kind(&self) -> Result<Option<alps::Kind>, DeviceError> {
        let kind = alps::identify(self.thrice(UNWRAP)?);
        self.ask(Unit::Pointer, STREAM)?;
        Ok(kind)
    }

    fn alps_nibble(&self, nibble: u8) -> Result<(), DeviceError> {
        match nibble & 0xf {
            0x0 => self.ask(Unit::Pointer, REMOTE),
            0x1 => self.ask(Unit::Pointer, RESTORE_DEFAULTS),
            0x2 => self.ask(Unit::Pointer, DOUBLE_SCALE),
            rate @ 0x3..=0x9 => self.rate(NIBBLE_RATES[usize::from(rate) - 3]),
            0xa => {
                self.ask(Unit::Pointer, IDENTIFY)?;
                self.receive()?;
                while self.receive_within(TRAILING_NS).is_ok() {}
                Ok(())
            }
            resolution @ 0xb..=0xe => {
                self.ask(Unit::Pointer, SET_RESOLUTION)?;
                self.ask(Unit::Pointer, resolution - 0xb)
            }
            _ => self.ask(Unit::Pointer, PLAIN_SCALE),
        }
    }

    fn alps_byte(&self, value: u8) -> Result<(), DeviceError> {
        self.alps_nibble(value >> 4)?;
        self.alps_nibble(value)
    }

    fn alps_select(&self, register: u16) -> Result<(), DeviceError> {
        self.ask(Unit::Pointer, UNWRAP)?;
        register
            .to_be_bytes()
            .into_iter()
            .try_for_each(|byte| self.alps_byte(byte))
    }

    fn alps_read(&self, register: u16) -> Result<u8, DeviceError> {
        self.alps_select(register)?;
        let [high, low, value] = self.status_report()?;
        match [high, low] == register.to_be_bytes() {
            true => Ok(value),
            false => Err(DeviceError::Malformed),
        }
    }

    fn set_alps_registers(&self) -> Result<(), DeviceError> {
        self.alps_read(alps::WAKING_REGISTER)?;
        self.alps_select(alps::REPORT_RATE_REGISTER)?;
        self.alps_byte(alps::REPORT_RATE)?;
        let mode = self.alps_read(alps::MODE_REGISTER)?;
        self.alps_byte(mode | alps::ABSOLUTE_MODE)
    }

    fn start_alps(&self, kind: alps::Kind) -> Result<Model, DeviceError> {
        self.thrice(UNWRAP)?;
        let set = self.set_alps_registers();
        self.ask(Unit::Pointer, STREAM)?;
        set?;
        self.ask(Unit::Pointer, REPORT)?;
        Ok(Model::Touchpad(Maker::Alps(kind)))
    }

    fn start_touchpad(&self) -> Result<Option<Model>, DeviceError> {
        if self.is_synaptics()? {
            return self.start_synaptics().map(Some);
        }
        match self.alps_kind()? {
            Some(kind) => self.start_alps(kind).map(Some),
            None => Ok(None),
        }
    }

    fn start_mouse(&self) -> Result<Model, DeviceError> {
        self.ask(Unit::Pointer, RESTORE_DEFAULTS)?;
        let model = match self.model_after(WHEEL_KNOCK)? {
            HAS_WHEEL => self.model_after(BUTTON_KNOCK)?,
            plain => plain,
        };
        self.rate(REPORTS_PER_SECOND)?;
        self.ask(Unit::Pointer, REPORT)?;
        Ok(Model::Mouse(model))
    }

    fn start_pointer(&self) -> Result<Model, DeviceError> {
        self.command(ENABLE_POINTER)?;
        if let Err(e) = self.reset_pointer() {
            println!("hxinput: the pointer does not answer a reset: {e:?}");
            self.discard_stale()?;
        }
        self.ask(Unit::Pointer, RESTORE_DEFAULTS)?;
        match self.start_touchpad() {
            Ok(Some(model)) => return Ok(model),
            Ok(None) => {}
            Err(e) => {
                println!("hxinput: the touchpad works as a mouse: {e:?}");
                self.reset_pointer()?;
            }
        }
        self.discard_stale()?;
        self.start_mouse()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Keyboard,
    Pointer,
}

struct Line {
    source: SourceId,
    interrupt: Interrupt,
}

pub struct Controller {
    ports: Ports,
    keyboard: Option<(Line, Scanner)>,
    pointer: Option<(Line, Pointing)>,
}

impl Controller {
    pub fn open(devices: &Client, signal: Notification, hub: &Mutex<Hub>) -> Result<Self, DeviceError> {
        let ports = Ports::open(devices)?;
        if ports.status()? == NOTHING_THERE {
            return Err(DeviceError::NotFound);
        }
        ports.command(DISABLE_KEYBOARD)?;
        ports.command(DISABLE_POINTER)?;
        ports.discard_stale()?;
        let quiet = ports.configuration()? & !(KEYBOARD_INTERRUPT | POINTER_INTERRUPT) | TRANSLATES;
        ports.command(TEST_CONTROLLER)?;
        if ports.receive()? != CONTROLLER_IS_FINE {
            return Err(DeviceError::Malformed);
        }
        ports.configure(quiet)?;
        let has_keyboard = ports.start_keyboard().is_ok();
        ports.command(DISABLE_KEYBOARD)?;
        ports.discard_stale()?;
        let model = ports
            .start_pointer()
            .inspect_err(|e| println!("hxinput: no PS/2 pointer: {e:?}"))
            .ok();
        ports.command(DISABLE_POINTER)?;
        ports.discard_stale()?;
        let line = |unit: Unit| -> Result<Line, DeviceError> {
            Ok(Line {
                interrupt: Interrupt::ps2(devices, unit == Unit::Pointer, signal)?,
                source: hub
                    .lock()
                    .attach(INTERNAL, unit == Unit::Keyboard)
                    .map_err(|_| DeviceError::Malformed)?,
            })
        };
        let keyboard = match has_keyboard {
            true => Some((line(Unit::Keyboard)?, Scanner::default())),
            false => None,
        };
        let pointer = match model {
            Some(model) => Some((line(Unit::Pointer)?, Pointing::of(model))),
            None => None,
        };
        let mut configuration = quiet | KEYBOARD_OFF | POINTER_OFF;
        if keyboard.is_some() {
            configuration = configuration & !KEYBOARD_OFF | KEYBOARD_INTERRUPT;
        }
        if pointer.is_some() {
            configuration = configuration & !POINTER_OFF | POINTER_INTERRUPT;
        }
        ports.configure(configuration)?;
        Ok(Self {
            ports,
            keyboard,
            pointer,
        })
    }

    fn acknowledge(&self) {
        let lines = [
            self.keyboard.as_ref().map(|(line, _)| line),
            self.pointer.as_ref().map(|(line, _)| line),
        ];
        lines.into_iter().flatten().for_each(|line| line.interrupt.ack());
    }

    pub fn describe(&self) -> &'static str {
        match (&self.keyboard, &self.pointer) {
            (Some(_), Some((_, Pointing::Touchpad(_)))) => "keyboard and touchpad",
            (None, Some((_, Pointing::Touchpad(_)))) => "touchpad",
            (Some(_), Some(_)) => "keyboard and mouse",
            (Some(_), None) => "keyboard",
            (None, Some(_)) => "mouse",
            (None, None) => "nothing",
        }
    }

    pub fn drain(&mut self, hub: &Mutex<Hub>) {
        self.acknowledge();
        for _ in 0..MOST_BYTES_AT_ONCE {
            let Ok(status) = self.ports.status() else {
                return;
            };
            if status & HAS_OUTPUT == 0 {
                return;
            }
            let Ok(byte) = self.ports.data() else {
                return;
            };
            match status & FROM_POINTER {
                0 => {
                    if let Some((line, scanner)) = &mut self.keyboard
                        && let Some((code, action)) = scanner.take(byte)
                    {
                        let _ = hub.lock().key(line.source, code, action);
                    }
                }
                _ => {
                    if let Some((line, pointing)) = &mut self.pointer {
                        for event in pointing.take(byte) {
                            let _ = hub.lock().pointer(line.source, event);
                        }
                    }
                }
            }
        }
    }
}
