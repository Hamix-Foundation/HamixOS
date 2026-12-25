#![no_std]

pub const RELEASED: u8 = 0;
pub const PRESSED: u8 = 1;

const ESCAPE: u16 = 1;
const BACKSPACE: u16 = 14;
const TAB: u16 = 15;
const ENTER: u16 = 28;
const LEFT_CTRL: u16 = 29;
const LEFT_SHIFT: u16 = 42;
const RIGHT_SHIFT: u16 = 54;
const LEFT_ALT: u16 = 56;
const CAPS_LOCK: u16 = 58;
const KEYPAD_ENTER: u16 = 96;
const RIGHT_CTRL: u16 = 97;
const RIGHT_ALT: u16 = 100;
const HOME: u16 = 102;
const UP: u16 = 103;
const PAGE_UP: u16 = 104;
const LEFT: u16 = 105;
const RIGHT: u16 = 106;
const END: u16 = 107;
const DOWN: u16 = 108;
const PAGE_DOWN: u16 = 109;
const DELETE: u16 = 111;
const LEFT_LOGO: u16 = 125;
const RIGHT_LOGO: u16 = 126;

const FIRST_PRINTABLE: u16 = 2;
const US_PLAIN: &[u8; 56] = b"1234567890-=\x00\x00qwertyuiop[]\x00\x00asdfghjkl;'`\x00\\zxcvbnm,./\x00*\x00 ";
const US_SHIFTED: &[u8; 56] = b"!@#$%^&*()_+\x00\x00QWERTYUIOP{}\x00\x00ASDFGHJKL:\"~\x00|ZXCVBNM<>?\x00*\x00 ";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    None,
    Char(char),
    Ctrl(char),
    Escape,
    Backspace,
    Tab,
    Enter,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keymap {
    shift: [bool; 2],
    ctrl: [bool; 2],
    alt: [bool; 2],
    logo: [bool; 2],
    caps: bool,
}

impl Keymap {
    pub fn shift(&self) -> bool {
        self.shift.contains(&true)
    }

    pub fn ctrl(&self) -> bool {
        self.ctrl.contains(&true)
    }

    pub fn alt(&self) -> bool {
        self.alt.contains(&true)
    }

    pub fn logo(&self) -> bool {
        self.logo.contains(&true)
    }

    pub fn translate(&mut self, code: u16, action: u8) -> Key {
        let down = action != RELEASED;
        match code {
            LEFT_SHIFT => self.shift[0] = down,
            RIGHT_SHIFT => self.shift[1] = down,
            LEFT_CTRL => self.ctrl[0] = down,
            RIGHT_CTRL => self.ctrl[1] = down,
            LEFT_ALT => self.alt[0] = down,
            RIGHT_ALT => self.alt[1] = down,
            LEFT_LOGO => self.logo[0] = down,
            RIGHT_LOGO => self.logo[1] = down,
            CAPS_LOCK if action == PRESSED => self.caps = !self.caps,
            _ if down => return self.key(code),
            _ => {}
        }
        Key::None
    }

    fn key(&self, code: u16) -> Key {
        match code {
            ESCAPE => Key::Escape,
            BACKSPACE => Key::Backspace,
            TAB => Key::Tab,
            ENTER | KEYPAD_ENTER => Key::Enter,
            UP => Key::Up,
            DOWN => Key::Down,
            LEFT => Key::Left,
            RIGHT => Key::Right,
            HOME => Key::Home,
            END => Key::End,
            PAGE_UP => Key::PageUp,
            PAGE_DOWN => Key::PageDown,
            DELETE => Key::Delete,
            _ => self.printable(code),
        }
    }

    fn printable(&self, code: u16) -> Key {
        let index = usize::from(code.wrapping_sub(FIRST_PRINTABLE));
        let Some(&plain) = US_PLAIN.get(index).filter(|&&c| c != 0) else {
            return Key::None;
        };
        let upper = self.shift() != (self.caps && plain.is_ascii_lowercase());
        let c = if upper { US_SHIFTED[index] } else { plain };
        match self.ctrl() {
            true => Key::Ctrl(char::from(plain)),
            false => Key::Char(char::from(c)),
        }
    }
}
