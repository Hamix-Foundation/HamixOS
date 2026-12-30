use crate::touch::{Contact, Contacts};

pub const PACKET_BYTES: usize = 6;
pub const ABSOLUTE_MODE: u8 = 0xc1;
pub const IDENTITY: u8 = 0x47;
pub const X_RANGE: (i32, i32) = (1472, 5472);

const LEAST_PRESSURE: u8 = 28;
const TOP: i32 = 4448;
const TWO_FINGERS: u8 = 0;
const THREE_FINGERS: u8 = 1;
const PASS_THROUGH: u8 = 3;
const LEFT: u8 = 1;
const RIGHT: u8 = 2;

pub const fn is_aligned(index: usize, byte: u8) -> bool {
    match index {
        0 => byte & 0xc8 == 0x80,
        3 => byte & 0xc8 == 0xc0,
        _ => true,
    }
}

pub fn decode(packet: &[u8; PACKET_BYTES]) -> Option<Contacts> {
    let [first, high, pressure, second, x_low, y_low] = packet.map(i32::from);
    let width = ((first & 0x30) >> 2 | (first & 0x04) >> 1 | (second & 0x04) >> 2) as u8;
    if width == PASS_THROUGH {
        return None;
    }
    let x = (second & 0x10) << 8 | (high & 0x0f) << 8 | x_low;
    let y = (second & 0x20) << 7 | (high & 0xf0) << 4 | y_low;
    let count = match (pressure as u8 >= LEAST_PRESSURE, width) {
        (false, _) => 0,
        (true, TWO_FINGERS) => 2,
        (true, THREE_FINGERS) => 3,
        (true, _) => 1,
    };
    let clicks = (second ^ first) as u8 & LEFT;
    let buttons = first as u8 & (LEFT | RIGHT) | clicks;
    let fingers = (0..count).map(|id| Contact { id, x, y: TOP - y }).collect();
    Some(Contacts { fingers, buttons })
}
