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
const SEPARATE_BUTTONS: u8 = 0xba;
const Y_MOST: i32 = 0x7ff;
const COARSE_X_MOST: i32 = 0xff0;
const NOWHERE: (i32, i32) = (0, Y_MOST);
const PAIR: u8 = 0x40;
const CROWD: u8 = 0x01;
const NEW_TOUCH: u8 = 0x10;
const EXTRA_FINGERS: [u8; 2] = [0x20, 0x10];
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
        [FAMILY, SEPARATE_BUTTONS, _] => Some(Kind::Buttons),
        [FAMILY, 0xb0..=0xcf, _] => Some(Kind::Clickpad),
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
        false if (across, down | 0x0f) == (COARSE_X_MOST, Y_MOST) => NOWHERE,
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

fn middle(fingers: &[Contact]) -> Option<Contact> {
    let count = i32::try_from(fingers.len()).ok().filter(|&count| count > 0)?;
    let mean = |along: fn(&Contact) -> i32| fingers.iter().map(along).sum::<i32>() / count;
    Some(Contact {
        id: 0,
        x: mean(|finger| finger.x),
        y: mean(|finger| finger.y),
    })
}

fn contacts(packet: &[u8; PACKET_BYTES], is_crowded: bool, kind: Kind) -> Vec<Contact> {
    let bytes = packet.map(i32::from);
    let places = [first_finger(bytes), second_finger(bytes, is_crowded)];
    let mut fingers: Vec<Contact> = (0..)
        .zip(places.into_iter().filter(|&place| place != NOWHERE))
        .map(|(id, (x, y))| Contact { id, x, y: Y_MOST - y })
        .collect();
    let seen = fingers.len() as u8;
    let counted = if is_crowded { 3 + (packet[5] & 0x03) } else { seen };
    let extra = match kind {
        Kind::Clickpad => EXTRA_FINGERS.iter().filter(|&bit| packet[0] & bit != 0).count() as u8,
        Kind::Buttons => 0,
    };
    if let Some(middle) = middle(&fingers) {
        fingers.extend((seen..counted + extra).map(|id| Contact { id, ..middle }));
        fingers.truncate(crate::MAX_CONTACTS);
    }
    fingers
}

pub fn decode(packet: &[u8; PACKET_BYTES], kind: Kind) -> Option<Packet> {
    if packet[0] == 0x48 && packet[4] & 0x47 == 0x06 {
        return Some(Packet::Stick(stick(packet.map(i32::from))));
    }
    let is_pair = packet[4] & PAIR != 0;
    let is_crowded = !is_pair && packet[4] & CROWD != 0;
    let is_new_touch = packet[0] & NEW_TOUCH != 0 && packet[4] & 0x43 == 0;
    let is_idle = !is_new_touch && packet[1] == 0 && packet[4] == 0;
    let fingers = match is_pair || is_crowded {
        true => contacts(packet, is_crowded, kind),
        false if is_idle => Vec::new(),
        false => return None,
    };
    Some(Packet::Touch(Contacts {
        fingers,
        buttons: buttons(packet[0], kind),
    }))
}
