use hxkeymap::Key;

mod layout;

use layout::{Layout, Symbol};

const XKB_OFFSET: u32 = 8;
const SHIFT: u32 = 1;
const LOCK: u32 = 1 << 1;
const CONTROL: u32 = 1 << 2;
const ALT: u32 = 1 << 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Key(Key),
    Function(u8),
    Modifier,
    Nothing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub depressed: u32,
    pub latched: u32,
    pub locked: u32,
    pub group: u32,
}

impl State {
    const fn modifiers(self) -> u32 {
        self.depressed | self.latched | self.locked
    }
}

#[derive(Default)]
pub struct Keyboard {
    layout: Layout,
    state: State,
}

fn named(name: &str) -> Option<Press> {
    let key = match name {
        "Escape" => Key::Escape,
        "BackSpace" => Key::Backspace,
        "Tab" | "ISO_Left_Tab" | "KP_Tab" => Key::Tab,
        "Return" | "KP_Enter" | "ISO_Enter" => Key::Enter,
        "Up" | "KP_Up" => Key::Up,
        "Down" | "KP_Down" => Key::Down,
        "Left" | "KP_Left" => Key::Left,
        "Right" | "KP_Right" => Key::Right,
        "Home" | "KP_Home" => Key::Home,
        "End" | "KP_End" => Key::End,
        "Prior" | "KP_Prior" | "Page_Up" => Key::PageUp,
        "Next" | "KP_Next" | "Page_Down" => Key::PageDown,
        "Delete" | "KP_Delete" => Key::Delete,
        _ => {
            let number = name.strip_prefix('F')?.parse().ok()?;
            return Some(Press::Function(number));
        }
    };
    Some(Press::Key(key))
}

fn is_modifier(name: &str) -> bool {
    const PARTS: [&str; 9] = [
        "Shift_",
        "Control_",
        "Alt_",
        "Meta_",
        "Super_",
        "Hyper_",
        "ISO_Level",
        "ISO_Next",
        "ISO_Prev",
    ];
    name.ends_with("_Lock") || name == "Mode_switch" || PARTS.iter().any(|part| name.starts_with(part))
}

impl Keyboard {
    pub fn read(text: &str) -> Self {
        Self {
            layout: Layout::parse(text),
            state: State::default(),
        }
    }

    pub const fn set_state(&mut self, state: State) {
        self.state = state;
    }

    pub const fn shift(&self) -> bool {
        self.state.modifiers() & SHIFT != 0
    }

    pub const fn ctrl(&self) -> bool {
        self.state.modifiers() & CONTROL != 0
    }

    pub const fn alt(&self) -> bool {
        self.state.modifiers() & ALT != 0
    }

    pub fn press(&self, code: u16) -> Press {
        let code = u32::from(code) + XKB_OFFSET;
        let modifiers = self.state.modifiers();
        let Some(symbol) = self.layout.symbol(code, self.state.group, modifiers) else {
            return Press::Nothing;
        };
        match symbol {
            Symbol::Name(name) if is_modifier(&name) => Press::Modifier,
            Symbol::Name(name) => named(&name).unwrap_or(Press::Nothing),
            Symbol::Letter(_) if self.ctrl() => {
                let latin = self.layout.latin(code);
                latin.map_or(Press::Nothing, |c| Press::Key(Key::Ctrl(c)))
            }
            Symbol::Letter(letter) => Press::Key(Key::Char(letter)),
        }
    }
}

struct Known {
    name: &'static str,
    number: u32,
    letter: Option<char>,
}

fn known_symbols() -> impl Iterator<Item = Known> {
    include_str!("data/keysyms.txt").lines().filter_map(|line| {
        let mut parts = line.split(' ');
        Some(Known {
            name: parts.next()?,
            number: u32::from_str_radix(parts.next()?, 16).ok()?,
            letter: parts
                .next()
                .and_then(|code| char::from_u32(u32::from_str_radix(code, 16).ok()?)),
        })
    })
}

const fn is_locked(modifiers: u32) -> bool {
    modifiers & LOCK != 0
}

#[cfg(test)]
mod tests;
