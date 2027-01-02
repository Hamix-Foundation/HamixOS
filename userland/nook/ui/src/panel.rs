use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use crate::icons::{self, Icon};

pub const ITEMS_KEY: &str = "panel";
pub const EDGE_KEY: &str = "panel-edge";
pub const SIZE_KEY: &str = "panel-size";
pub const HIDES_KEY: &str = "panel-hides";
pub const MOST_ITEMS: usize = 48;
const LAUNCHER_SUFFIX: &str = ".desktop";
const PROGRAM: &str = "program";
const SEPARATOR: &str = "separator";
const ESCAPE: char = '%';
const HEX: u32 = 16;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edge {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

impl Edge {
    pub const ALL: [Self; 4] = [Self::Bottom, Self::Top, Self::Left, Self::Right];

    pub const fn is_side(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Top => "top",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Bottom => "Bottom",
            Self::Top => "Top",
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }

    pub fn named(id: &str) -> Self {
        Self::ALL.into_iter().find(|edge| edge.id() == id).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    Small,
    #[default]
    Normal,
    Large,
}

impl Size {
    pub const ALL: [Self; 3] = [Self::Small, Self::Normal, Self::Large];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Normal => "normal",
            Self::Large => "large",
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Normal => "Normal",
            Self::Large => "Large",
        }
    }

    pub const fn thickness(self) -> u32 {
        match self {
            Self::Small => 30,
            Self::Normal => 36,
            Self::Large => 48,
        }
    }

    pub fn named(id: &str) -> Self {
        Self::ALL.into_iter().find(|size| size.id() == id).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Space,
    Line,
    Dots,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Separator {
    pub look: Look,
    pub stretches: bool,
}

const fn separator(look: Look, stretches: bool) -> Separator {
    Separator { look, stretches }
}

const SEPARATORS: [(&str, &str, Separator); 6] = [
    ("space", "Space", separator(Look::Space, false)),
    ("line", "Line", separator(Look::Line, false)),
    ("dots", "Dots", separator(Look::Dots, false)),
    ("wide-space", "Stretching space", separator(Look::Space, true)),
    ("wide-line", "Stretching line", separator(Look::Line, true)),
    ("wide-dots", "Stretching dots", separator(Look::Dots, true)),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Applications { has_name: bool },
    Program(String),
    Windows { have_titles: bool },
    Separator(Separator),
    Overview,
    Pager,
    ShowDesktop,
    Layout,
    Network,
    Sound,
    Battery,
    Clock { has_date: bool },
    Session,
}

const COMPONENTS: [(&str, Item); 11] = [
    ("applications", Item::Applications { has_name: true }),
    ("windows", Item::Windows { have_titles: true }),
    ("overview", Item::Overview),
    ("pager", Item::Pager),
    ("show-desktop", Item::ShowDesktop),
    ("layout", Item::Layout),
    ("network", Item::Network),
    ("sound", Item::Sound),
    ("battery", Item::Battery),
    ("clock", Item::Clock { has_date: false }),
    ("session", Item::Session),
];

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(byte as char),
            _ => out.push_str(&alloc::format!("{ESCAPE}{byte:02x}")),
        }
    }
    out
}

fn unescaped(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        let byte = match c {
            ESCAPE => chars.next()?.to_digit(HEX)? * HEX + chars.next()?.to_digit(HEX)?,
            c if c.is_ascii() => c as u32,
            _ => return None,
        };
        bytes.push(byte as u8);
    }
    String::from_utf8(bytes).ok()
}

pub fn stem(launcher: &str) -> &str {
    launcher.strip_suffix(LAUNCHER_SUFFIX).unwrap_or(launcher)
}

impl Item {
    pub fn program(launcher: &str) -> Self {
        Self::Program(String::from(stem(launcher)))
    }

    pub fn is_program(&self, launcher: &str) -> bool {
        matches!(self, Self::Program(own) if own == stem(launcher))
    }

    fn parse(word: &str) -> Option<Self> {
        let (kind, rest) = word.split_once(':').unwrap_or((word, ""));
        match kind {
            PROGRAM => unescaped(rest)
                .filter(|id| !id.is_empty() && !id.contains('/'))
                .map(Self::Program),
            SEPARATOR => {
                let known = SEPARATORS.iter().find(|(id, _, _)| *id == rest);
                known.map(|&(_, _, separator)| Self::Separator(separator))
            }
            _ => {
                let (_, usual) = COMPONENTS.iter().find(|(id, _)| *id == kind)?;
                Some(match rest {
                    "other" => usual.with_choice(1),
                    _ => usual.clone(),
                })
            }
        }
    }

    fn word(&self) -> String {
        match self {
            Self::Program(id) => alloc::format!("{PROGRAM}:{}", escaped(id)),
            Self::Separator(own) => {
                let known = SEPARATORS.iter().find(|(_, _, separator)| separator == own);
                alloc::format!("{SEPARATOR}:{}", known.map_or("space", |&(id, _, _)| id))
            }
            other => {
                let known = COMPONENTS.iter().find(|(_, item)| item.is_like(other));
                let id = known.map_or("", |&(id, _)| id);
                match other.choice() {
                    1 => alloc::format!("{id}:other"),
                    _ => String::from(id),
                }
            }
        }
    }

    pub fn is_like(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Program(a), Self::Program(b)) => a == b,
            _ => core::mem::discriminant(self) == core::mem::discriminant(other),
        }
    }

    pub const fn repeats(&self) -> bool {
        matches!(self, Self::Separator(_))
    }

    pub fn name(&self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            Self::Applications { .. } => "Applications",
            Self::Program(id) => return Cow::Owned(id.clone()),
            Self::Windows { .. } => "Windows",
            Self::Separator(_) => "Separator",
            Self::Overview => "Desktops",
            Self::Pager => "Desktop Numbers",
            Self::ShowDesktop => "Show Desktop",
            Self::Layout => "Keyboard Layout",
            Self::Network => "Network",
            Self::Sound => "Sound",
            Self::Battery => "Battery",
            Self::Clock { .. } => "Clock",
            Self::Session => "Session",
        })
    }

    pub const fn about(&self) -> &'static str {
        match self {
            Self::Applications { .. } => "The menu with every program",
            Self::Program(_) => "Opens the program",
            Self::Windows { .. } => "The open windows of this desktop",
            Self::Separator(_) => "Divides the taskbar or pushes its sides apart",
            Self::Overview => "Shows every desktop as a card",
            Self::Pager => "A button for each desktop",
            Self::ShowDesktop => "Hides every window, then brings them back",
            Self::Layout => "The language you are typing in",
            Self::Network => "The connection and its settings",
            Self::Sound => "The volume",
            Self::Battery => "The charge, on a computer that has a battery",
            Self::Clock { .. } => "The time",
            Self::Session => "Log out, restart or shut down",
        }
    }

    pub const fn icon(&self) -> &'static Icon {
        match self {
            Self::Applications { .. } => &icons::APPLICATIONS,
            Self::Program(_) => &icons::APPLICATION,
            Self::Windows { .. } => &icons::WINDOWS,
            Self::Separator(_) => &icons::SEPARATOR,
            Self::Overview => &icons::DESKTOPS,
            Self::Pager => &icons::PAGER,
            Self::ShowDesktop => &icons::DESKTOP,
            Self::Layout => &icons::KEYBOARD,
            Self::Network => &icons::NETWORK,
            Self::Sound => &icons::VOLUME,
            Self::Battery => &icons::BATTERY_FULL,
            Self::Clock { .. } => &icons::CLOCK,
            Self::Session => &icons::SHUT_DOWN,
        }
    }

    pub fn choices(&self) -> Vec<&'static str> {
        match self {
            Self::Applications { .. } => alloc::vec!["Icon and name", "Icon"],
            Self::Windows { .. } => alloc::vec!["Icons and titles", "Icons"],
            Self::Clock { .. } => alloc::vec!["Time", "Time and date"],
            Self::Separator(_) => SEPARATORS.iter().map(|&(_, name, _)| name).collect(),
            _ => Vec::new(),
        }
    }

    pub fn choice(&self) -> usize {
        match self {
            Self::Applications { has_name: is_usual } | Self::Windows { have_titles: is_usual } => {
                usize::from(!is_usual)
            }
            Self::Clock { has_date } => usize::from(*has_date),
            Self::Separator(own) => SEPARATORS.iter().position(|(_, _, known)| known == own).unwrap_or(0),
            _ => 0,
        }
    }

    pub fn with_choice(&self, choice: usize) -> Self {
        match self {
            Self::Applications { .. } => Self::Applications { has_name: choice == 0 },
            Self::Windows { .. } => Self::Windows {
                have_titles: choice == 0,
            },
            Self::Clock { .. } => Self::Clock { has_date: choice == 1 },
            Self::Separator(own) => Self::Separator(SEPARATORS.get(choice).map_or(*own, |&(_, _, known)| known)),
            other => other.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    items: Vec<Item>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            items: alloc::vec![
                Item::Applications { has_name: true },
                Item::Windows { have_titles: true },
                Item::Separator(separator(Look::Space, true)),
                Item::Layout,
                Item::Overview,
                Item::Network,
                Item::Sound,
                Item::Battery,
                Item::Clock { has_date: false },
            ],
        }
    }
}

impl Panel {
    pub fn parse(text: &str) -> Self {
        let mut panel = Self { items: Vec::new() };
        for item in text.split_whitespace().filter_map(Item::parse) {
            panel.insert(panel.items.len(), item);
        }
        match panel.items.is_empty() {
            true => Self::default(),
            false => panel,
        }
    }

    pub fn text(&self) -> String {
        let words: Vec<String> = self.items.iter().map(Item::word).collect();
        words.join(" ")
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn holds(&self, item: &Item) -> bool {
        self.items.iter().any(|own| own.is_like(item))
    }

    pub fn insert(&mut self, place: usize, item: Item) -> bool {
        let is_welcome = self.items.len() < MOST_ITEMS && (item.repeats() || !self.holds(&item));
        if is_welcome {
            self.items.insert(place.min(self.items.len()), item);
        }
        is_welcome
    }

    pub fn remove(&mut self, index: usize) -> bool {
        let can_go = self.items.len() > 1 && index < self.items.len();
        if can_go {
            self.items.remove(index);
        }
        can_go
    }

    pub fn carry(&mut self, from: usize, to: usize) -> bool {
        let can_go = from != to && from < self.items.len() && to < self.items.len();
        if can_go {
            let item = self.items.remove(from);
            self.items.insert(to, item);
        }
        can_go
    }

    pub fn choose(&mut self, index: usize, choice: usize) -> bool {
        let Some(item) = self.items.get_mut(index) else {
            return false;
        };
        let wanted = item.with_choice(choice);
        let has_changed = wanted != *item;
        *item = wanted;
        has_changed
    }

    pub fn usual_place(&self, item: &Item) -> usize {
        let is_leading = |own: &Item| matches!(own, Item::Applications { .. } | Item::Program(_));
        match item {
            Item::Program(_) => self.items.iter().rposition(is_leading).map_or(0, |last| last + 1),
            _ => self.items.len(),
        }
    }

    pub fn absent(&self) -> Vec<Item> {
        let components = COMPONENTS.iter().map(|(_, item)| item.clone());
        let missing = components.filter(|item| !self.holds(item));
        [Item::Separator(separator(Look::Line, false))]
            .into_iter()
            .chain(missing)
            .collect()
    }
}
