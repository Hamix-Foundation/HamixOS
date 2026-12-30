use hxkeymap::LayoutNumber;
use nook_ui::Cursor;
use nook_ui::app::Sides;

use crate::keymap::Keymap;

pub const REPEAT: u32 = 2;
pub const WHEEL_STEP: f32 = 10.0;
pub const FULL_SCREEN_KEY: u16 = 87;
pub const BUTTON_CODES: [(u32, u32); 3] = [(1, 0x110), (2, 0x111), (4, 0x112)];

const LEFT_SHIFT: u16 = 42;
const RIGHT_SHIFT: u16 = 54;
const LEFT_CTRL: u16 = 29;
const RIGHT_CTRL: u16 = 97;
const LEFT_ALT: u16 = 56;
const RIGHT_ALT: u16 = 100;
const LEFT_LOGO: u16 = 125;
const RIGHT_LOGO: u16 = 126;
const CAPS_LOCK: u16 = 58;

const SHIFT: u32 = 1 << 0;
const LOCK: u32 = 1 << 1;
const CONTROL: u32 = 1 << 2;
const ALT: u32 = 1 << 3;
const LOGO: u32 = 1 << 6;
const THIRD_LEVEL: u32 = 1 << 7;

pub fn is_modifier(code: u16) -> bool {
    code == CAPS_LOCK || HELD.iter().any(|&(c, _)| c == code)
}

#[derive(Default)]
pub struct Modifiers {
    held: [bool; 8],
    caps: bool,
    layout: LayoutNumber,
    group: u32,
}

const HELD: [(u16, u32); 8] = [
    (LEFT_SHIFT, SHIFT),
    (RIGHT_SHIFT, SHIFT),
    (LEFT_CTRL, CONTROL),
    (RIGHT_CTRL, CONTROL),
    (LEFT_ALT, ALT),
    (RIGHT_ALT, ALT),
    (LEFT_LOGO, LOGO),
    (RIGHT_LOGO, LOGO),
];

impl Modifiers {
    pub fn update(&mut self, code: u16, pressed: bool) -> bool {
        if code == CAPS_LOCK {
            if pressed {
                self.caps = !self.caps;
            }
            return pressed;
        }
        match HELD.iter().position(|&(c, _)| c == code) {
            Some(i) if self.held[i] != pressed => {
                self.held[i] = pressed;
                true
            }
            _ => false,
        }
    }

    pub fn set_layout(&mut self, number: u8, keymap: &Keymap) -> bool {
        let layout = LayoutNumber::new(number).unwrap_or_default();
        let group = keymap.group(layout);
        let changed = (layout, group) != (self.layout, self.group);
        (self.layout, self.group) = (layout, group);
        changed
    }

    pub const fn group(&self) -> u32 {
        self.group
    }

    fn bit(&self, code: u16, bit: u32) -> u32 {
        match code == RIGHT_ALT && self.layout.layout().has_third_level() {
            true => THIRD_LEVEL,
            false => bit,
        }
    }

    pub fn depressed(&self) -> u32 {
        HELD.iter()
            .zip(self.held)
            .filter(|&(_, down)| down)
            .fold(0, |mask, (&(code, bit), _)| mask | self.bit(code, bit))
    }

    pub fn logo(&self) -> bool {
        self.depressed() & LOGO != 0
    }

    pub fn locked(&self) -> u32 {
        if self.caps { LOCK } else { 0 }
    }
}

pub const fn shape_cursor(shape: u32) -> Option<Cursor> {
    Some(match shape {
        1 | 2 | 3 | 11 | 12 | 33 | 34 => Cursor::Default,
        4 => Cursor::Pointer,
        5 | 6 => Cursor::Wait,
        7 | 8 => Cursor::Crosshair,
        9 | 10 => Cursor::Text,
        13 | 16 | 17 | 32 => Cursor::Move,
        14 | 15 => Cursor::NotAllowed,
        18 | 25 | 26 | 30 => Cursor::ResizeEw,
        19 | 22 | 27 | 31 => Cursor::ResizeNs,
        20 | 24 | 28 => Cursor::ResizeNesw,
        21 | 23 | 29 => Cursor::ResizeNwse,
        _ => return None,
    })
}

pub const fn resize_sides(edges: u32) -> Sides {
    Sides {
        top: edges & 1 != 0,
        bottom: edges & 2 != 0,
        left: edges & 4 != 0,
        right: edges & 8 != 0,
    }
}
