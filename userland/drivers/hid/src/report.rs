use alloc::vec::Vec;

use crate::descriptor::{Axis, ERROR_ROLL_OVER, Field, Kind, Layout, Part};
use crate::keys::KeySet;
use crate::touch::{Contact, MAX_CONTACTS};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pointer {
    pub buttons: u8,
    pub x: i32,
    pub y: i32,
    pub wheel: i32,
    pub pan: i32,
    pub absolute: bool,
    pub x_range: (i32, i32),
    pub y_range: (i32, i32),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Touches {
    pub fingers: Vec<Contact>,
    pub reported: usize,
    pub count: usize,
    pub buttons: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub keys: Option<KeySet>,
    pub pointer: Option<Pointer>,
    pub touches: Option<Touches>,
}

const MAX_BUTTONS: u16 = 8;

fn bits(data: &[u8], offset: u32, size: u32) -> Option<u32> {
    if size == 0 || size > 32 {
        return None;
    }
    let end = offset.checked_add(size)?;
    if end.div_ceil(8) as usize > data.len() {
        return None;
    }
    let mut value: u64 = 0;
    let first = (offset / 8) as usize;
    let last = ((end - 1) / 8) as usize;
    for (i, &byte) in data[first..=last].iter().enumerate() {
        value |= u64::from(byte) << (8 * i);
    }
    let shifted = value >> (offset % 8);
    Some((shifted & ((1u64 << size) - 1)) as u32)
}

fn value(data: &[u8], field: &Field, index: u32) -> Option<i32> {
    let raw = bits(data, field.offset + index * field.size, field.size)?;
    let signed = field.logical_min < 0 && field.size < 32;
    Some(match signed {
        true => {
            let shift = 32 - field.size;
            ((raw << shift) as i32) >> shift
        }
        false => raw as i32,
    })
}

fn keys(field: &Field, data: &[u8], set: &mut KeySet) -> bool {
    match field.kind {
        Kind::KeyBits { first_usage } => {
            for i in 0..field.count {
                if value(data, field, i) == Some(1) {
                    set.insert(first_usage.wrapping_add(i as u16));
                }
            }
            true
        }
        Kind::KeyArray { usage_min, usage_max } => {
            for i in 0..field.count {
                let Some(v) = value(data, field, i) else {
                    continue;
                };
                if v < field.logical_min || v > field.logical_max {
                    continue;
                }
                let usage = i64::from(usage_min) + i64::from(v) - i64::from(field.logical_min);
                if usage > i64::from(usage_max) || usage <= 0 {
                    continue;
                }
                if usage as u16 == ERROR_ROLL_OVER {
                    return false;
                }
                set.insert(usage as u16);
            }
            true
        }
        _ => true,
    }
}

fn buttons(field: &Field, data: &[u8], first: u16) -> u8 {
    (0..field.count)
        .filter(|&i| value(data, field, i) == Some(1))
        .map(|i| first.saturating_add(i as u16))
        .filter(|button| (1..=MAX_BUTTONS).contains(button))
        .fold(0, |all, button| all | 1 << (button - 1))
}

#[derive(Clone, Copy)]
struct Slot {
    contact: Contact,
    is_down: bool,
    is_sure: bool,
}

const EMPTY_SLOT: Slot = Slot {
    contact: Contact { id: 0, x: 0, y: 0 },
    is_down: false,
    is_sure: true,
};

fn touches(fields: &[&Field], data: &[u8]) -> Touches {
    let mut slots = [EMPTY_SLOT; MAX_CONTACTS];
    let mut touches = Touches::default();
    for field in fields {
        let Some(v) = value(data, field, 0) else {
            continue;
        };
        match field.kind {
            Kind::Finger { slot, part } => {
                let Some(entry) = slots.get_mut(usize::from(slot)) else {
                    continue;
                };
                touches.reported = touches.reported.max(usize::from(slot) + 1);
                match part {
                    Part::Tip => entry.is_down = v != 0,
                    Part::Confidence => entry.is_sure = v != 0,
                    Part::Id => entry.contact.id = v as u8,
                    Part::X => entry.contact.x = v,
                    Part::Y => entry.contact.y = v,
                }
            }
            Kind::ContactCount => touches.count = v.max(0) as usize,
            Kind::PadButtons { first } => touches.buttons |= buttons(field, data, first),
            _ => {}
        }
    }
    let down = slots.iter().filter(|slot| slot.is_down && slot.is_sure);
    touches.fingers = down.map(|slot| slot.contact).collect();
    touches
}

fn pointer(field: &Field, data: &[u8], p: &mut Pointer) {
    match field.kind {
        Kind::Buttons { first } => p.buttons |= buttons(field, data, first),
        Kind::Axis { axis, relative } => {
            let Some(v) = value(data, field, 0) else {
                return;
            };
            let range = (field.logical_min, field.logical_max);
            match axis {
                Axis::X if !relative => (p.x, p.absolute, p.x_range) = (v, true, range),
                Axis::Y if !relative => (p.y, p.absolute, p.y_range) = (v, true, range),
                Axis::X => p.x = v,
                Axis::Y => p.y = v,
                Axis::Wheel => p.wheel = v,
                Axis::Pan => p.pan = v,
            }
        }
        _ => {}
    }
}

impl Layout {
    pub fn decode(&self, report: &[u8]) -> Report {
        let (id, data) = match (self.numbered, report.split_first()) {
            (true, Some((&id, rest))) => (id, rest),
            (true, None) => return Report::default(),
            (false, _) => (0, report),
        };
        let mut set = KeySet::default();
        let mut pointer_state = Pointer::default();
        let (mut has_keys, mut keys_valid, mut has_pointer) = (false, true, false);
        let mut pad: Vec<&Field> = Vec::new();
        for field in self.fields.iter().filter(|f| f.report_id == id) {
            match field.kind {
                Kind::KeyBits { .. } | Kind::KeyArray { .. } => {
                    has_keys = true;
                    keys_valid &= keys(field, data, &mut set);
                }
                Kind::Buttons { .. } | Kind::Axis { .. } => {
                    has_pointer = true;
                    pointer(field, data, &mut pointer_state);
                }
                Kind::Finger { .. } | Kind::ContactCount | Kind::PadButtons { .. } => pad.push(field),
            }
        }
        Report {
            keys: (has_keys && keys_valid).then_some(set),
            pointer: has_pointer.then_some(pointer_state),
            touches: (!pad.is_empty()).then(|| touches(&pad, data)),
        }
    }
}
