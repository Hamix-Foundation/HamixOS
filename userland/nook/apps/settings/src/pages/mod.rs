pub mod about;
pub mod clock;
pub mod desktop;
pub mod keyboard;
pub mod login;
pub mod network;
mod rows;
pub mod sound;
pub mod theme;
pub mod wallpaper;

use nook_ui::icons::{self, Icon};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Theme,
    Wallpaper,
    Desktop,
    Keyboard,
    Sound,
    Network,
    Clock,
    Login,
    About,
}

pub struct PageInfo {
    pub page: Page,
    pub id: &'static str,
    pub title: &'static str,
    pub icon: &'static Icon,
}

pub const PAGES: [PageInfo; 9] = [
    PageInfo {
        page: Page::Theme,
        id: "theme",
        title: "Theme",
        icon: &icons::THEME,
    },
    PageInfo {
        page: Page::Wallpaper,
        id: "wallpaper",
        title: "Wallpaper",
        icon: &icons::WALLPAPER,
    },
    PageInfo {
        page: Page::Desktop,
        id: "desktop",
        title: "Desktop & Panel",
        icon: &icons::DESKTOP,
    },
    PageInfo {
        page: Page::Keyboard,
        id: "keyboard",
        title: "Keyboard",
        icon: &icons::KEYBOARD,
    },
    PageInfo {
        page: Page::Sound,
        id: "sound",
        title: "Sound",
        icon: &icons::VOLUME,
    },
    PageInfo {
        page: Page::Network,
        id: "network",
        title: "Network",
        icon: &icons::NETWORK,
    },
    PageInfo {
        page: Page::Clock,
        id: "clock",
        title: "Date & Time",
        icon: &icons::CLOCK,
    },
    PageInfo {
        page: Page::Login,
        id: "login",
        title: "Login",
        icon: &icons::LEAVE,
    },
    PageInfo {
        page: Page::About,
        id: "about",
        title: "About",
        icon: &icons::ABOUT,
    },
];

pub const FIRST_SYSTEM_PAGE: usize = 3;

pub fn starting_page() -> usize {
    let wanted = hxrt::args().nth(1).and_then(|a| core::str::from_utf8(a).ok());
    PAGES.iter().position(|p| Some(p.id) == wanted).unwrap_or(0)
}
