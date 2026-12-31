#![no_std]

use layouts::{ACCENTS, LAYOUTS};
pub use switch::{Pass, Shortcut, Switch};
pub use tap::LogoTap;
pub use xkb::{MAX_GROUPS, write_keymap};

mod compose;
mod layouts;
mod switch;
mod tap;
#[cfg(test)]
mod tests;
mod xkb;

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
const COMPOSE: u16 = 127;
const LEFT_LOGO: u16 = 125;
const RIGHT_LOGO: u16 = 126;

const SPACE: u16 = 57;
const KEYPAD_STAR: u16 = 55;

const KEYS: usize = 48;
const LEVELS: usize = 4;
const PLACES: [(u16, u16); 6] = [(41, 41), (2, 13), (16, 27), (30, 40), (43, 43), (86, 86)];
const LAST_ROW: (u16, u16) = (44, 53);

fn key_place(code: u16) -> Option<usize> {
    let mut before = 0;
    for (first, last) in PLACES.into_iter().chain([LAST_ROW]) {
        if (first..=last).contains(&code) {
            return Some(usize::from(before + code - first));
        }
        before += last - first + 1;
    }
    None
}

struct Accent {
    mark: char,
    alone: char,
    plain: &'static str,
    marked: &'static str,
}

fn accent(mark: char) -> Option<&'static Accent> {
    ACCENTS.iter().find(|a| a.mark == mark)
}

impl Accent {
    fn over(&self, letter: char) -> Option<char> {
        let place = self.plain.chars().position(|c| c == letter)?;
        self.marked.chars().nth(place)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Layout {
    pub id: &'static str,
    pub name: &'static str,
    pub short: &'static str,
    levels: [&'static str; LEVELS],
}

impl Layout {
    pub fn all() -> &'static [Self] {
        &LAYOUTS
    }

    fn at(&self, place: usize, level: usize) -> Option<char> {
        self.levels[level].chars().nth(place).filter(|c| *c != ' ')
    }

    pub fn has_third_level(&self) -> bool {
        !self.levels[2].is_empty()
    }

    fn is_letter(&self, place: usize) -> bool {
        let pair = self.at(place, 0).zip(self.at(place, 1));
        pair.is_some_and(|(small, large)| small != large && small.to_uppercase().eq([large]))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutNumber(u8);

impl LayoutNumber {
    pub fn new(number: u8) -> Option<Self> {
        (usize::from(number) < LAYOUTS.len()).then_some(Self(number))
    }

    pub fn named(id: &str) -> Option<Self> {
        let place = LAYOUTS.iter().position(|l| l.id == id)?;
        Self::new(place as u8)
    }

    pub const fn number(self) -> u8 {
        self.0
    }

    pub fn layout(self) -> &'static Layout {
        &LAYOUTS[usize::from(self.0)]
    }
}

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
    layout: LayoutNumber,
    accent: Option<char>,
    compose: Compose,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Compose {
    #[default]
    Off,
    Started,
    After(char),
}

impl Keymap {
    pub fn shift(&self) -> bool {
        self.shift.contains(&true)
    }

    pub fn ctrl(&self) -> bool {
        self.ctrl.contains(&true)
    }

    pub fn alt(&self) -> bool {
        self.alt[0] || (self.alt[1] && !self.layout.layout().has_third_level())
    }

    fn third_level(&self) -> bool {
        self.alt[1] && self.layout.layout().has_third_level()
    }

    pub fn set_layout(&mut self, layout: LayoutNumber) {
        if self.layout != layout {
            self.layout = layout;
            self.accent = None;
        }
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

    fn key(&mut self, code: u16) -> Key {
        if code == COMPOSE {
            self.accent = None;
            self.compose = Compose::Started;
            return Key::None;
        }
        let key = match code {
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
            _ => return self.printable(code),
        };
        self.accent = None;
        self.compose = Compose::Off;
        key
    }

    fn command_letter(&self, code: u16) -> Option<char> {
        let place = key_place(code)?;
        let own = self.layout.layout().at(place, 0).filter(char::is_ascii);
        own.or_else(|| LAYOUTS[0].at(place, 0))
    }

    fn printable(&mut self, code: u16) -> Key {
        let blank = match code {
            SPACE => Some(' '),
            KEYPAD_STAR => Some('*'),
            _ => None,
        };
        if self.ctrl() && !self.third_level() {
            let letter = blank.or_else(|| self.command_letter(code));
            return letter.map_or(Key::None, Key::Ctrl);
        }
        blank
            .or_else(|| self.typed(code))
            .map_or(Key::None, |c| match self.compose {
                Compose::Off => self.accented(c),
                Compose::Started => {
                    self.compose = Compose::After(c);
                    Key::None
                }
                Compose::After(first) => {
                    self.compose = Compose::Off;
                    compose::composed(first, c).map_or(Key::None, Key::Char)
                }
            })
    }

    fn typed(&self, code: u16) -> Option<char> {
        let place = key_place(code)?;
        let layout = self.layout.layout();
        let is_upper = self.shift() != (self.caps && layout.is_letter(place));
        let level = usize::from(is_upper) + 2 * usize::from(self.third_level());
        layout.at(place, level)
    }

    fn accented(&mut self, typed: char) -> Key {
        let waiting = self.accent.take().and_then(accent);
        let mark = accent(typed);
        match (waiting, mark) {
            (None, Some(mark)) => {
                self.accent = Some(mark.mark);
                Key::None
            }
            (None, None) => Key::Char(typed),
            (Some(before), _) if typed == ' ' || typed == before.mark => Key::Char(before.alone),
            (Some(before), _) => Key::Char(before.over(typed).unwrap_or(typed)),
        }
    }
}
