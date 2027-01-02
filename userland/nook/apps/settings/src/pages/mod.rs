pub mod about;
pub mod clock;
pub mod desktop;
pub mod display;
pub mod keyboard;
pub mod login;
pub mod motion;
pub mod mouse;
pub mod network;
pub mod panel;
pub mod power;
mod rows;
pub mod sound;
pub mod theme;
pub mod wallpaper;

use nook_ui::icons::{self, Icon};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Theme,
    Wallpaper,
    Motion,
    Desktop,
    Panel,
    Display,
    Mouse,
    Keyboard,
    Sound,
    Power,
    Network,
    Clock,
    Login,
    About,
    Layouts,
    Zones,
    PanelItems,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Group(&'static str),
    Under(Page),
}

pub struct PageInfo {
    pub page: Page,
    pub place: Place,
    pub id: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
    pub icon: &'static Icon,
    pub words: &'static str,
}

const PERSONAL: Place = Place::Group("Personal");
const DEVICES: Place = Place::Group("Devices");
const SYSTEM: Place = Place::Group("System");

pub const PAGES: [PageInfo; 17] = [
    PageInfo {
        page: Page::Theme,
        place: PERSONAL,
        id: "theme",
        title: "Appearance",
        hint: "Theme and accent colour",
        icon: &icons::THEME,
        words: "theme accent colour color dark light look",
    },
    PageInfo {
        page: Page::Wallpaper,
        place: PERSONAL,
        id: "wallpaper",
        title: "Wallpaper",
        hint: "The picture behind the desktop",
        icon: &icons::WALLPAPER,
        words: "background picture image",
    },
    PageInfo {
        page: Page::Motion,
        place: PERSONAL,
        id: "motion",
        title: "Animations",
        hint: "How windows, menus and desktops move",
        icon: &icons::EFFECTS,
        words: "motion effects smooth glide zoom unfold off",
    },
    PageInfo {
        page: Page::Desktop,
        place: PERSONAL,
        id: "desktop",
        title: "Desktops & Windows",
        hint: "Icons, snapping, Alt + Tab and virtual desktops",
        icon: &icons::DESKTOP,
        words: "virtual workspaces icons panel overview snap edges alt tab switch windows",
    },
    PageInfo {
        page: Page::Panel,
        place: PERSONAL,
        id: "panel",
        title: "Taskbar",
        hint: "What stands on the taskbar and in which order",
        icon: &icons::WINDOWS,
        words: "taskbar panel items launcher pin separator clock pager position height",
    },
    PageInfo {
        page: Page::Display,
        place: DEVICES,
        id: "display",
        title: "Display",
        hint: "Resolution and brightness",
        icon: &icons::DISPLAY,
        words: "screen monitor resolution brightness backlight",
    },
    PageInfo {
        page: Page::Mouse,
        place: DEVICES,
        id: "mouse",
        title: "Mouse & Touchpad",
        hint: "Pointer speed and scrolling",
        icon: &icons::MOUSE,
        words: "touchpad trackpad scroll wheel pointer inertia natural tap",
    },
    PageInfo {
        page: Page::Keyboard,
        place: DEVICES,
        id: "keyboard",
        title: "Keyboard",
        hint: "Layouts and how to switch them",
        icon: &icons::KEYBOARD,
        words: "layouts language shortcut input",
    },
    PageInfo {
        page: Page::Sound,
        place: DEVICES,
        id: "sound",
        title: "Sound",
        hint: "Volume and speakers",
        icon: &icons::VOLUME,
        words: "volume mute audio speakers",
    },
    PageInfo {
        page: Page::Power,
        place: DEVICES,
        id: "power",
        title: "Power",
        hint: "Battery, screen and the power button",
        icon: &icons::POWER,
        words: "battery charge laptop screen off sleep energy button shut down",
    },
    PageInfo {
        page: Page::Network,
        place: SYSTEM,
        id: "network",
        title: "Network",
        hint: "Wi-Fi and Ethernet",
        icon: &icons::NETWORK,
        words: "wifi wi-fi wireless ethernet internet address",
    },
    PageInfo {
        page: Page::Clock,
        place: SYSTEM,
        id: "clock",
        title: "Date & Time",
        hint: "The clock is set over the network",
        icon: &icons::CLOCK,
        words: "time zone clock date 24-hour",
    },
    PageInfo {
        page: Page::Login,
        place: SYSTEM,
        id: "login",
        title: "Login",
        hint: "Used from the next start. Only an administrator can change it",
        icon: &icons::LEAVE,
        words: "password user console start",
    },
    PageInfo {
        page: Page::About,
        place: SYSTEM,
        id: "about",
        title: "About",
        hint: "This computer and its system",
        icon: &icons::ABOUT,
        words: "version processor kernel system",
    },
    PageInfo {
        page: Page::Layouts,
        place: Place::Under(Page::Keyboard),
        id: "layouts",
        title: "Keyboard layouts",
        hint: "The first one is used after login",
        icon: &icons::KEYBOARD,
        words: "",
    },
    PageInfo {
        page: Page::Zones,
        place: Place::Under(Page::Clock),
        id: "zones",
        title: "Time zone",
        hint: "Programs that are already open keep the old one",
        icon: &icons::CLOCK,
        words: "",
    },
    PageInfo {
        page: Page::PanelItems,
        place: Place::Under(Page::Panel),
        id: "panel-items",
        title: "Add to the taskbar",
        hint: "Click what you want to add, then move it where you like",
        icon: &icons::NEW,
        words: "",
    },
];

impl PageInfo {
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        self.title.to_lowercase().contains(&query) || self.words.contains(query.as_str())
    }
}

pub fn index_of(page: Page) -> usize {
    PAGES.iter().position(|info| info.page == page).unwrap_or(0)
}

pub fn starting_page() -> usize {
    let wanted = hxrt::args().nth(1).and_then(|a| core::str::from_utf8(a).ok());
    PAGES.iter().position(|p| Some(p.id) == wanted).unwrap_or(0)
}
