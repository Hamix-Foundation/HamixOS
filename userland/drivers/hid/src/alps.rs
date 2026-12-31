use alloc::vec::Vec;

use crate::touch::{Contact, Contacts};

pub const PACKET_BYTES: usize = 6;
pub const X_RANGE: (i32, i32) = (0, 0xfff);
pub const REPORT_RATE_REGISTER: u16 = 0xc2c9;
pub const REPORT_RATE: u8 = 0x64;
pub const MODE_REGISTER: u16 = 0xc2c4;
pub const ABSOLUTE_MODE: u8 = 1 << 1;
pub const WAKING_REGISTER: u16 = 0xc2d9;

const FAMILY: u8 = 0x88;
const CLICKPAD: u8 = 0xba;
const Y_MOST: i32 = 0x7ff;
const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const MIDDLE: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Buttons,
    Clickpad,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stick {
    pub x: i32,
    pub y: i32,
    pub buttons: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Packet {
    Touch(Contacts),
    Stick(Stick),
}

pub const fn identify(signature: [u8; 3]) -> Option<Kind> {
    match signature {
        [FAMILY, CLICKPAD, _] => Some(Kind::Clickpad),
        [FAMILY, 0xb0..=0xcf, _] => Some(Kind::Buttons),
        _ => None,
    }
}

pub const fn is_aligned(index: usize, byte: u8) -> bool {
    match index {
        0 => byte & 0x48 == 0x48,
        3 => byte & 0x48 == 0x48,
        _ => true,
    }
}

fn signed(bits: i32) -> i32 {
    i32::from(bits as u8 as i8)
}

fn stick(packet: [i32; PACKET_BYTES]) -> Stick {
    let [_, keys, x, high, y, _] = packet;
    let keys = keys as u8;
    Stick {
        x: signed(x & 0xbf | (high & 0x10) << 2),
        y: -signed(high & 0x07 | y & 0xb8 | (high & 0x20) << 1),
        buttons: keys & (LEFT | RIGHT | MIDDLE),
    }
}

fn first_finger([low, y, x, mixed, _, _]: [i32; PACKET_BYTES]) -> (i32, i32) {
    (
        (x & 0x80) << 4 | (x & 0x3f) << 5 | (mixed & 0x30) >> 1 | mixed & 0x07,
        y << 3 | low & 0x07,
    )
}

fn second_finger([_, _, _, mixed, x, y]: [i32; PACKET_BYTES], is_crowded: bool) -> (i32, i32) {
    let across = (mixed & 0x80) << 4 | (x & 0x80) << 3 | (x & 0x3f) << 4;
    let down = (y & 0x80) << 3 | (y & 0x3f) << 4;
    match is_crowded {
        true => (across & !0x3f, down & !0x20 | (x & 0x02) << 4 | 0x1f),
        false => (across, down | 0x0f),
    }
}

fn buttons(first: u8, kind: Kind) -> u8 {
    let bit = |mask: u8, button: u8| if first & mask != 0 { button } else { 0 };
    match kind {
        Kind::Clickpad => bit(0x80, LEFT),
        Kind::Buttons => bit(0x80, LEFT) | bit(0x20, RIGHT) | bit(0x10, MIDDLE),
    }
}

pub fn decode(packet: &[u8; PACKET_BYTES], kind: Kind) -> Option<Packet> {
    let bytes = packet.map(i32::from);
    if packet[0] == 0x48 && packet[4] & 0x47 == 0x06 {
        return Some(Packet::Stick(stick(bytes)));
    }
    let is_pair = packet[4] & 0x40 != 0;
    let is_crowded = !is_pair && packet[4] & 0x01 != 0;
    let is_idle = packet[1] == 0 && packet[4] == 0;
    if !is_pair && !is_crowded {
        let is_new_touch = packet[0] & 0x10 != 0 && packet[4] & 0x43 == 0;
        return (is_idle && !is_new_touch).then(|| {
            Packet::Touch(Contacts {
                fingers: Vec::new(),
                buttons: buttons(packet[0], kind),
            })
        });
    }
    let first = first_finger(bytes);
    let second = second_finger(bytes, is_crowded);
    let has_second = second.0 != 0 || second.1 & !0x1f != 0;
    let seen = [(first, first != (0, 0)), (second, has_second)];
    let mut fingers: Vec<Contact> = (0..)
        .zip(seen)
        .filter(|(_, (_, is_there))| *is_there)
        .map(|(id, ((x, y), _))| Contact { id, x, y: Y_MOST - y })
        .collect();
    if is_crowded && let Some(&known) = fingers.first() {
        let count = 3 + (packet[5] & 0x03);
        fingers.extend((fingers.len() as u8..count).map(|id| Contact { id: id + 1, ..known }));
        fingers.truncate(crate::MAX_CONTACTS);
    }
    Some(Packet::Touch(Contacts {
        fingers,
        buttons: buttons(packet[0], kind),
    }))
}
