use crate::{
    CAPS_LOCK, LEFT_ALT, LEFT_CTRL, LEFT_LOGO, LEFT_SHIFT, RELEASED, RIGHT_ALT, RIGHT_CTRL, RIGHT_LOGO, RIGHT_SHIFT,
    SPACE,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shortcut {
    #[default]
    AltShift,
    CtrlShift,
    LogoSpace,
    CtrlSpace,
    CapsLock,
    None,
}

impl Shortcut {
    pub const ALL: [Self; 6] = [
        Self::AltShift,
        Self::CtrlShift,
        Self::LogoSpace,
        Self::CtrlSpace,
        Self::CapsLock,
        Self::None,
    ];

    pub fn from_number(number: u8) -> Option<Self> {
        Self::ALL.get(usize::from(number)).copied()
    }

    pub const fn number(self) -> u8 {
        self as u8
    }

    pub fn named(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.id() == id)
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::AltShift => "alt-shift",
            Self::CtrlShift => "ctrl-shift",
            Self::LogoSpace => "super-space",
            Self::CtrlSpace => "ctrl-space",
            Self::CapsLock => "caps-lock",
            Self::None => "none",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::AltShift => "Alt + Shift",
            Self::CtrlShift => "Ctrl + Shift",
            Self::LogoSpace => "Super + Space",
            Self::CtrlSpace => "Ctrl + Space",
            Self::CapsLock => "Caps Lock",
            Self::None => "Only from the taskbar",
        }
    }

    fn is_part(self, code: u16) -> bool {
        match self {
            Self::AltShift => matches!(code, LEFT_ALT | RIGHT_ALT | LEFT_SHIFT | RIGHT_SHIFT),
            Self::CtrlShift => matches!(code, LEFT_CTRL | RIGHT_CTRL | LEFT_SHIFT | RIGHT_SHIFT),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    On,
    OnAndSwitch,
    Swallow,
    SwallowAndSwitch,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Switch {
    shortcut: Shortcut,
    shift: bool,
    alt: bool,
    ctrl: bool,
    logo: bool,
    is_ready: bool,
    swallowed: Option<u16>,
}

impl Switch {
    pub const fn set(&mut self, shortcut: Shortcut) {
        self.shortcut = shortcut;
        self.is_ready = false;
    }

    pub const fn shortcut(&self) -> Shortcut {
        self.shortcut
    }

    pub fn key(&mut self, code: u16, action: u8) -> Pass {
        let is_down = action != RELEASED;
        if !is_down && self.swallowed.take_if(|c| *c == code).is_some() {
            return Pass::Swallow;
        }
        if is_down && self.swallowed == Some(code) {
            return Pass::Swallow;
        }
        match code {
            LEFT_SHIFT | RIGHT_SHIFT => self.shift = is_down,
            LEFT_ALT | RIGHT_ALT => self.alt = is_down,
            LEFT_CTRL | RIGHT_CTRL => self.ctrl = is_down,
            LEFT_LOGO | RIGHT_LOGO => self.logo = is_down,
            _ => {}
        }
        let is_whole_key = is_down
            && match self.shortcut {
                Shortcut::LogoSpace => code == SPACE && self.logo,
                Shortcut::CtrlSpace => code == SPACE && self.ctrl,
                Shortcut::CapsLock => code == CAPS_LOCK,
                _ => false,
            };
        if is_whole_key {
            self.swallowed = Some(code);
            return Pass::SwallowAndSwitch;
        }
        self.chord(code, is_down)
    }

    fn chord(&mut self, code: u16, is_down: bool) -> Pass {
        if is_down {
            let are_both_held = match self.shortcut {
                Shortcut::AltShift => self.alt && self.shift && !self.ctrl && !self.logo,
                Shortcut::CtrlShift => self.ctrl && self.shift && !self.alt && !self.logo,
                _ => false,
            };
            self.is_ready = are_both_held && self.shortcut.is_part(code);
            return Pass::On;
        }
        match self.shortcut.is_part(code) && core::mem::take(&mut self.is_ready) {
            true => Pass::OnAndSwitch,
            false => Pass::On,
        }
    }
}
