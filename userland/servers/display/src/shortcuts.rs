use alloc::vec::Vec;

use hxkeymap::LogoTap;
use hxproto::input::{BRIGHTNESS_DOWN, BRIGHTNESS_UP, MUTE, POWER, RELEASED, VOLUME_DOWN, VOLUME_UP};
use hxproto::window::MAX_DESKTOPS;

const ESCAPE: u16 = 1;
const FIRST_DIGIT: u16 = 2;
const LAST_DIGIT: u16 = FIRST_DIGIT + MAX_DESKTOPS as u16 - 1;
const TAB: u16 = 15;
const ENTER: u16 = 28;
const LEFT_SHIFT: u16 = 42;
const RIGHT_SHIFT: u16 = 54;
const LEFT_ALT: u16 = 56;
const SPACE: u16 = 57;
const F4: u16 = 62;
const UP: u16 = 103;
const LEFT: u16 = 105;
const RIGHT: u16 = 106;
const DOWN: u16 = 108;
const LEFT_LOGO: u16 = 125;
const RIGHT_LOGO: u16 = 126;
const SPECIAL: [u16; 6] = [MUTE, VOLUME_DOWN, VOLUME_UP, POWER, BRIGHTNESS_DOWN, BRIGHTNESS_UP];

pub fn is_special(code: u16) -> bool {
    SPECIAL.contains(&code)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    Visit(u8),
    Carry(u8),
    Next,
    Previous,
    Accept,
    Cancel,
    LetGo,
    Menu,
    Switch { is_forward: bool },
    TakeWindow,
    KeepWindow,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Plain,
    Overview,
    Switcher,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    pub is_swallowed: bool,
    pub wish: Option<Wish>,
}

impl Answer {
    const PASS: Self = Self {
        is_swallowed: false,
        wish: None,
    };
    const SWALLOW: Self = Self {
        is_swallowed: true,
        wish: None,
    };
}

#[derive(Default)]
pub struct Shortcuts {
    has_logo: bool,
    has_shift: bool,
    has_alt: bool,
    swallowed: Vec<u16>,
    tap: LogoTap,
}

impl Shortcuts {
    fn switcher_wish(&self, code: u16) -> Option<Wish> {
        Some(match code {
            TAB => Wish::Switch {
                is_forward: !self.has_shift,
            },
            RIGHT | DOWN => Wish::Switch { is_forward: true },
            LEFT | UP => Wish::Switch { is_forward: false },
            ENTER | SPACE => Wish::TakeWindow,
            ESCAPE => Wish::KeepWindow,
            _ => return None,
        })
    }

    fn wish(&self, code: u16, mode: Mode) -> Option<Wish> {
        let in_overview = mode == Mode::Overview;
        let starts_switch = mode == Mode::Plain && code == TAB && self.has_alt && !self.has_logo;
        if mode == Mode::Switcher || starts_switch {
            return self.switcher_wish(code);
        }
        Some(match code {
            FIRST_DIGIT..=LAST_DIGIT if self.has_logo || in_overview => {
                let desktop = (code - FIRST_DIGIT) as u8;
                match self.has_logo && self.has_shift {
                    true => Wish::Carry(desktop),
                    false => Wish::Visit(desktop),
                }
            }
            TAB if (self.has_logo || in_overview) && self.has_shift => Wish::Previous,
            TAB if self.has_logo || in_overview => Wish::Next,
            LEFT | UP if in_overview => Wish::Previous,
            RIGHT | DOWN if in_overview => Wish::Next,
            ENTER | SPACE if in_overview => Wish::Accept,
            ESCAPE if in_overview => Wish::Cancel,
            F4 if mode == Mode::Plain && self.has_alt && !self.has_logo => Wish::Close,
            _ => return None,
        })
    }

    pub fn spoil_tap(&mut self) {
        self.tap.spoil();
    }

    pub fn key(&mut self, code: u16, action: u8, mode: Mode) -> Answer {
        let is_down = action != RELEASED;
        let is_tap = self.tap.key(code, action);
        match code {
            LEFT_SHIFT | RIGHT_SHIFT => {
                self.has_shift = is_down;
                return Answer::PASS;
            }
            LEFT_LOGO | RIGHT_LOGO => {
                self.has_logo = is_down;
                return Answer {
                    is_swallowed: false,
                    wish: (!is_down).then_some(match is_tap && mode == Mode::Plain {
                        true => Wish::Menu,
                        false => Wish::LetGo,
                    }),
                };
            }
            LEFT_ALT => {
                self.has_alt = is_down;
                return Answer {
                    is_swallowed: false,
                    wish: (!is_down && mode == Mode::Switcher).then_some(Wish::TakeWindow),
                };
            }
            _ => {}
        }
        if !is_down {
            let place = self.swallowed.iter().position(|&held| held == code);
            return match place {
                Some(place) => {
                    self.swallowed.swap_remove(place);
                    Answer::SWALLOW
                }
                None => Answer::PASS,
            };
        }
        let wish = self.wish(code, mode);
        if wish == Some(Wish::Close) && self.swallowed.contains(&code) {
            return Answer::SWALLOW;
        }
        if wish.is_none() && mode == Mode::Plain {
            return Answer::PASS;
        }
        if !self.swallowed.contains(&code) {
            self.swallowed.push(code);
        }
        Answer {
            is_swallowed: true,
            wish,
        }
    }
}
