use alloc::boxed::Box;
use alloc::vec::Vec;
use core::fmt;

use hxhid::{Contacts, Gesture, Keyboard, Layout, Pointer, Touches, Touchpad};

use crate::request::{GET_DESCRIPTOR, Request, UsbError};

const MAX_INTERFACES: usize = 4;

const DESCRIPTOR_INTERFACE: u8 = 4;
pub const DESCRIPTOR_ENDPOINT: u8 = 5;
const DESCRIPTOR_HID: u8 = 0x21;
const DESCRIPTOR_REPORT: u16 = 0x22;
const CLASS_HID: u8 = 3;
const SUBCLASS_BOOT: u8 = 1;
const PROTOCOL_KEYBOARD: u8 = 1;
const PROTOCOL_MOUSE: u8 = 2;
const ENDPOINT_IN: u8 = 0x80;
const TRANSFER_INTERRUPT: u8 = 3;

const SET_IDLE: u8 = 0x0a;
const SET_PROTOCOL: u8 = 0x0b;
const SET_REPORT: u8 = 0x09;
const FEATURE_REPORT: u16 = 3 << 8;
const CLASS_TO_INTERFACE: u8 = 0x21;
const INTERFACE_TO_HOST: u8 = 0x81;
const BOOT_PROTOCOL: u16 = 0;
const REPORT_PROTOCOL: u16 = 1;

#[derive(Clone, Copy, Debug, Default)]
pub struct Interface {
    pub number: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub endpoint: u8,
    pub packet: u16,
    pub interval: u8,
    pub report_length: u16,
}

pub fn interfaces(configuration: &[u8]) -> Vec<Interface> {
    let mut found = Vec::new();
    let mut current: Option<Interface> = None;
    let mut at = 0;
    while let Some(&length) = configuration.get(at) {
        let length = usize::from(length);
        let Some(d) = configuration.get(at..at + length).filter(|_| length >= 2) else {
            break;
        };
        match d[1] {
            DESCRIPTOR_INTERFACE if length >= 9 => {
                current = (d[5] == CLASS_HID && d[3] == 0).then_some(Interface {
                    number: d[2],
                    subclass: d[6],
                    protocol: d[7],
                    ..Interface::default()
                });
            }
            DESCRIPTOR_HID if length >= 9 => {
                if let Some(c) = &mut current {
                    c.report_length = u16::from_le_bytes([d[7], d[8]]);
                }
            }
            DESCRIPTOR_ENDPOINT if length >= 7 => {
                let interrupt_in = d[2] & ENDPOINT_IN != 0 && d[3] & 3 == TRANSFER_INTERRUPT;
                if let Some(c) = current.take_if(|c| interrupt_in && c.endpoint == 0) {
                    let packet = u16::from_le_bytes([d[4], d[5]]) & 0x7ff;
                    if packet > 0 && found.len() < MAX_INTERFACES {
                        found.push(Interface {
                            endpoint: d[2],
                            packet,
                            interval: d[6],
                            ..c
                        });
                    }
                }
            }
            _ => {}
        }
        at += length;
    }
    found
}

pub trait Feed {
    fn attach(&self, repeats: bool) -> Result<Option<u32>, UsbError>;
    fn detach(&self, id: u32);
    fn key(&self, id: u32, code: u16, pressed: bool);
    fn pointer(&self, id: u32, pointer: &Pointer);
    fn gesture(&self, id: u32, gesture: &Gesture);
    fn now_ms(&self) -> u64;
}

pub trait Host {
    type Feed: Feed;

    fn request(&mut self, device: u8, request: Request) -> Result<Vec<u8>, UsbError>;
    fn feed(&self) -> &Self::Feed;
    fn say(&self, text: fmt::Arguments);
}

struct Pad {
    touchpad: Touchpad,
    contacts: Contacts,
    awaited: usize,
}

impl Pad {
    fn new(range: (i32, i32)) -> Self {
        Self {
            touchpad: Touchpad::new(range),
            contacts: Contacts::default(),
            awaited: 0,
        }
    }

    fn take(&mut self, touches: Touches, now: u64) -> Vec<Gesture> {
        if touches.count > 0 || self.awaited == 0 {
            self.contacts.fingers.clear();
            self.awaited = touches.count;
        }
        self.awaited = self.awaited.saturating_sub(touches.reported);
        self.contacts.fingers.extend(touches.fingers);
        self.contacts.fingers.truncate(hxhid::MAX_CONTACTS);
        self.contacts.buttons = touches.buttons;
        match self.awaited {
            0 => self.touchpad.update(&self.contacts, now),
            _ => Vec::new(),
        }
    }
}

pub struct Reader {
    layout: Layout,
    pad: Option<Box<Pad>>,
    keyboard: Keyboard,
    feed_id: Option<u32>,
    last: Pointer,
}

impl Reader {
    pub fn detach(&self, feed: &impl Feed) {
        if let Some(id) = self.feed_id {
            feed.detach(id);
        }
    }

    pub fn report(&mut self, bytes: &[u8], feed: &impl Feed) {
        let report = self.layout.decode(bytes);
        let Some(id) = self.feed_id else {
            return;
        };
        if let Some(keys) = report.keys {
            for change in self.keyboard.update(&keys) {
                feed.key(id, change.code, change.pressed);
            }
        }
        if let Some(pointer) = report.pointer {
            self.pointer(feed, id, pointer);
        }
        if let (Some(touches), Some(pad)) = (report.touches, &mut self.pad) {
            let gestures = pad.take(touches, feed.now_ms());
            gestures.iter().for_each(|gesture| feed.gesture(id, gesture));
        }
    }

    fn pointer(&mut self, feed: &impl Feed, id: u32, p: Pointer) {
        let moved = match p.absolute {
            true => (p.x, p.y) != (self.last.x, self.last.y),
            false => p.x != 0 || p.y != 0,
        };
        let changed = moved || p.wheel != 0 || p.buttons != self.last.buttons;
        self.last = p;
        if !changed {
            return;
        }
        feed.pointer(id, &p);
    }

    pub fn kind(&self) -> &'static str {
        if self.pad.is_some() {
            return "touchpad";
        }
        match (
            self.layout.has_keys(),
            self.layout.has_pointer(),
            self.layout.is_absolute(),
        ) {
            (true, true, _) => "keyboard with pointer",
            (true, false, _) => "keyboard",
            (false, _, true) => "tablet",
            (false, _, false) => "mouse",
        }
    }
}

fn interface_request(
    host: &mut impl Host,
    device: u8,
    (kind, request, value): (u8, u8, u16),
    interface: &Interface,
) -> Result<Vec<u8>, UsbError> {
    let length = match request {
        GET_DESCRIPTOR => interface.report_length,
        _ => 0,
    };
    let request = Request {
        kind,
        request,
        value,
        index: interface.number.into(),
        length,
        payload: 0,
    };
    host.request(device, request)
}

fn wake_touchpad(host: &mut impl Host, device: u8, interface: &Interface, layout: &Layout) {
    let Some(mode) = layout.input_mode() else {
        return;
    };
    let request = Request {
        kind: CLASS_TO_INTERFACE,
        request: SET_REPORT,
        value: FEATURE_REPORT | u16::from(mode.report_id),
        index: interface.number.into(),
        length: mode.length(),
        payload: mode.payload(),
    };
    if let Err(e) = host.request(device, request) {
        host.say(format_args!(
            "interface {}: the touchpad stays a mouse ({e:?})",
            interface.number
        ));
    }
}

fn report_layout(host: &mut impl Host, device: u8, interface: &Interface) -> Result<Layout, UsbError> {
    let is_boot = interface.subclass == SUBCLASS_BOOT;
    let described = match interface.report_length {
        0 => Err(UsbError::Malformed),
        _ => {
            let wanted = (INTERFACE_TO_HOST, GET_DESCRIPTOR, DESCRIPTOR_REPORT << 8);
            interface_request(host, device, wanted, interface)
                .and_then(|bytes| hxhid::parse(&bytes).map_err(|_| UsbError::Malformed))
        }
    };
    let fallback = match (is_boot, interface.protocol) {
        (true, PROTOCOL_KEYBOARD) => Some(Layout::boot_keyboard()),
        (true, PROTOCOL_MOUSE) => Some(Layout::boot_mouse()),
        _ => None,
    };
    let mut use_protocol =
        |protocol| interface_request(host, device, (CLASS_TO_INTERFACE, SET_PROTOCOL, protocol), interface);
    match (described, fallback) {
        (Ok(layout), _) => {
            if is_boot {
                let _ = use_protocol(REPORT_PROTOCOL);
            }
            Ok(layout)
        }
        (Err(UsbError::Gone), _) => Err(UsbError::Gone),
        (Err(e), Some(layout)) => {
            use_protocol(BOOT_PROTOCOL)?;
            host.say(format_args!(
                "interface {}: report descriptor unusable ({e:?}), using the boot protocol",
                interface.number
            ));
            Ok(layout)
        }
        (Err(e), None) => Err(e),
    }
}

pub fn open(host: &mut impl Host, device: u8, interface: &Interface) -> Result<Reader, UsbError> {
    let _ = interface_request(host, device, (CLASS_TO_INTERFACE, SET_IDLE, 0), interface);
    let layout = report_layout(host, device, interface)?;
    let feed_id = host.feed().attach(layout.has_keys())?;
    let pad = layout.touch_range().map(|range| Box::new(Pad::new(range)));
    if pad.is_some() {
        wake_touchpad(host, device, interface, &layout);
    }
    Ok(Reader {
        pad,
        layout,
        keyboard: Keyboard::default(),
        feed_id,
        last: Pointer::default(),
    })
}
