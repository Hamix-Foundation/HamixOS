use alloc::borrow::Cow;
use alloc::vec::Vec;

use hxdraw::Path;

use crate::arc::Arc;
use crate::svg::{self, Layer};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon {
    pub name: Cow<'static, str>,
    pub svg: Cow<'static, str>,
}

macro_rules! builtin {
    ($constant:ident, $name:literal) => {
        pub const $constant: Icon = Icon {
            name: Cow::Borrowed($name),
            svg: Cow::Borrowed(include_str!(concat!("../../icons/", $name, ".svg"))),
        };
    };
}

builtin!(LOGO, "hamixos");
builtin!(NOOK, "nook");
builtin!(CLOSE, "window-close");
builtin!(NEW, "document-new");
builtin!(SAVE, "document-save");
builtin!(CHECK, "object-select");
builtin!(SHUT_DOWN, "system-shutdown");
builtin!(LEAVE, "system-log-out");
builtin!(SEARCH, "system-search");
builtin!(APPLICATION, "application-default");
builtin!(FOLDER, "folder");
builtin!(FOLDER_NEW, "folder-new");
builtin!(DOCUMENT, "text-x-generic");
builtin!(DELETE, "edit-delete");
builtin!(RENAME, "edit-rename");
builtin!(OPEN, "document-open");
builtin!(WALLPAPER, "image-x-generic");
builtin!(THEME, "preferences-desktop-theme");
builtin!(DESKTOP, "user-desktop");
builtin!(DISK, "drive-harddisk");
builtin!(ABOUT, "help-about");
builtin!(CLOCK, "preferences-system-time");
builtin!(KEYBOARD, "input-keyboard");
builtin!(COMMAND_LINE, "utilities-terminal");
builtin!(PREFERENCES, "preferences-system");
builtin!(MOUSE, "input-mouse");
builtin!(APPLICATIONS, "view-app-grid");
builtin!(DESKTOPS, "view-desktops");
builtin!(PAGER, "view-pager");
builtin!(WINDOWS, "view-windows");
builtin!(SEPARATOR, "panel-separator");
builtin!(PIN, "panel-pin");
builtin!(EFFECTS, "preferences-desktop-effects");
pub const TERMINAL: Icon = Icon {
    name: Cow::Borrowed("nook-terminal"),
    svg: Cow::Borrowed(include_str!("../../apps/terminal/data/nook-terminal.svg")),
};
pub const SETTINGS: Icon = Icon {
    name: Cow::Borrowed("nook-settings"),
    svg: Cow::Borrowed(include_str!("../../apps/settings/data/nook-settings.svg")),
};
builtin!(MAXIMIZE, "window-maximize");
builtin!(MINIMIZE, "window-minimize");
builtin!(RESTORE, "window-restore");
builtin!(EXPAND, "pan-down");
builtin!(NEXT_LEVEL, "pan-end");
builtin!(COPY, "edit-copy");
builtin!(CUT, "edit-cut");
builtin!(PASTE, "edit-paste");
builtin!(VOLUME, "audio-volume-high");
builtin!(VOLUME_LOW, "audio-volume-low");
builtin!(MUTED, "audio-volume-muted");
builtin!(NETWORK, "network-wired");
builtin!(OFFLINE, "network-offline");
builtin!(BACK, "go-previous");
builtin!(FORWARD, "go-next");
builtin!(UP, "go-up");
builtin!(HOME, "go-home");
builtin!(REFRESH, "view-refresh");
builtin!(MENU, "open-menu");
builtin!(BATTERY_EMPTY, "battery-empty");
builtin!(BATTERY_LOW, "battery-low");
builtin!(BATTERY_MEDIUM, "battery-medium");
builtin!(BATTERY_GOOD, "battery-good");
builtin!(BATTERY_FULL, "battery-full");
builtin!(BATTERY_CHARGING, "battery-charging");
builtin!(POWER, "preferences-system-power");
builtin!(DISPLAY, "video-display");
builtin!(BRIGHTNESS, "display-brightness");
builtin!(CATEGORY_INTERNET, "category-internet");
builtin!(CATEGORY_OFFICE, "category-office");
builtin!(CATEGORY_GRAPHICS, "category-graphics");
builtin!(CATEGORY_MEDIA, "category-media");
builtin!(CATEGORY_GAMES, "category-games");
builtin!(CATEGORY_DEVELOPMENT, "category-development");
builtin!(CATEGORY_ACCESSORIES, "category-accessories");
builtin!(CATEGORY_SYSTEM, "category-system");
builtin!(CATEGORY_OTHER, "category-other");
pub const FILES: Icon = Icon {
    name: Cow::Borrowed("nook-files"),
    svg: Cow::Borrowed(include_str!("../../apps/files/data/nook-files.svg")),
};

pub const NOTEPAD: Icon = Icon {
    name: Cow::Borrowed("nook-notepad"),
    svg: Cow::Borrowed(include_str!("../../apps/notepad/data/nook-notepad.svg")),
};

pub const PICTURES: Icon = Icon {
    name: Cow::Borrowed("nook-pictures"),
    svg: Cow::Borrowed(include_str!("../../apps/pictures/data/nook-pictures.svg")),
};

pub const BUILTIN: [&Icon; 75] = [
    &DISK,
    &PAGER,
    &WINDOWS,
    &SEPARATOR,
    &PIN,
    &LOGO,
    &NOOK,
    &CLOSE,
    &NEW,
    &SAVE,
    &CHECK,
    &SHUT_DOWN,
    &LEAVE,
    &SEARCH,
    &APPLICATION,
    &FOLDER,
    &FOLDER_NEW,
    &DOCUMENT,
    &DELETE,
    &RENAME,
    &OPEN,
    &WALLPAPER,
    &THEME,
    &DESKTOP,
    &ABOUT,
    &CLOCK,
    &KEYBOARD,
    &COMMAND_LINE,
    &PREFERENCES,
    &MOUSE,
    &APPLICATIONS,
    &DESKTOPS,
    &EFFECTS,
    &TERMINAL,
    &SETTINGS,
    &MAXIMIZE,
    &MINIMIZE,
    &RESTORE,
    &EXPAND,
    &NEXT_LEVEL,
    &COPY,
    &CUT,
    &PASTE,
    &VOLUME,
    &VOLUME_LOW,
    &MUTED,
    &NETWORK,
    &OFFLINE,
    &BACK,
    &FORWARD,
    &UP,
    &HOME,
    &REFRESH,
    &MENU,
    &BATTERY_EMPTY,
    &BATTERY_LOW,
    &BATTERY_MEDIUM,
    &BATTERY_GOOD,
    &BATTERY_FULL,
    &BATTERY_CHARGING,
    &POWER,
    &DISPLAY,
    &BRIGHTNESS,
    &FILES,
    &NOTEPAD,
    &PICTURES,
    &CATEGORY_INTERNET,
    &CATEGORY_OFFICE,
    &CATEGORY_GRAPHICS,
    &CATEGORY_MEDIA,
    &CATEGORY_GAMES,
    &CATEGORY_DEVELOPMENT,
    &CATEGORY_ACCESSORIES,
    &CATEGORY_SYSTEM,
    &CATEGORY_OTHER,
];

pub fn builtin(name: &str) -> Option<Icon> {
    BUILTIN.iter().find(|i| i.name == name).map(|&i| i.clone())
}

fn number(text: &[u8], at: &mut usize) -> Option<f32> {
    while *at < text.len() && (text[*at] == b' ' || text[*at] == b',' || text[*at].is_ascii_whitespace()) {
        *at += 1;
    }
    let start = *at;
    if *at < text.len() && (text[*at] == b'-' || text[*at] == b'+') {
        *at += 1;
    }
    let mut dot = false;
    while *at < text.len() && (text[*at].is_ascii_digit() || (text[*at] == b'.' && !dot)) {
        dot |= text[*at] == b'.';
        *at += 1;
    }
    core::str::from_utf8(&text[start..*at]).ok()?.parse().ok()
}

fn flag(text: &[u8], at: &mut usize) -> Option<bool> {
    while text.get(*at).is_some_and(|c| *c == b',' || c.is_ascii_whitespace()) {
        *at += 1;
    }
    let is_set = match text.get(*at)? {
        b'0' => false,
        b'1' => true,
        _ => return None,
    };
    *at += 1;
    Some(is_set)
}

fn starts_number(text: &[u8], at: usize) -> bool {
    let mut i = at;
    while i < text.len() && (text[i] == b',' || text[i].is_ascii_whitespace()) {
        i += 1;
    }
    i < text.len() && (text[i].is_ascii_digit() || text[i] == b'-' || text[i] == b'.' || text[i] == b'+')
}

pub fn trace(path: &mut Path, data: &str) -> Option<()> {
    let text = data.as_bytes();
    let (mut at, mut command) = (0usize, b'M');
    let (mut x, mut y, mut start) = (0.0f32, 0.0f32, (0.0f32, 0.0f32));
    while at < text.len() {
        if text[at] == b',' || text[at].is_ascii_whitespace() {
            at += 1;
            continue;
        }
        if text[at].is_ascii_alphabetic() {
            command = text[at];
            at += 1;
        } else if !starts_number(text, at) {
            return None;
        }
        let relative = command.is_ascii_lowercase();
        let (bx, by) = if relative { (x, y) } else { (0.0, 0.0) };
        match command.to_ascii_uppercase() {
            b'M' => {
                x = bx + number(text, &mut at)?;
                y = by + number(text, &mut at)?;
                path.move_to(x, y);
                start = (x, y);
                command = if relative { b'l' } else { b'L' };
            }
            b'L' => {
                x = bx + number(text, &mut at)?;
                y = by + number(text, &mut at)?;
                path.line_to(x, y);
            }
            b'H' => {
                x = bx + number(text, &mut at)?;
                path.line_to(x, y);
            }
            b'V' => {
                y = by + number(text, &mut at)?;
                path.line_to(x, y);
            }
            b'Q' => {
                let (cx, cy) = (bx + number(text, &mut at)?, by + number(text, &mut at)?);
                x = bx + number(text, &mut at)?;
                y = by + number(text, &mut at)?;
                path.quad_to(cx, cy, x, y);
            }
            b'C' => {
                let (ax, ay) = (bx + number(text, &mut at)?, by + number(text, &mut at)?);
                let (cx, cy) = (bx + number(text, &mut at)?, by + number(text, &mut at)?);
                x = bx + number(text, &mut at)?;
                y = by + number(text, &mut at)?;
                path.cubic_to(ax, ay, cx, cy, x, y);
            }
            b'A' => {
                let radii = (number(text, &mut at)?, number(text, &mut at)?);
                let rotation = number(text, &mut at)?;
                if rotation != 0.0 && radii.0 != radii.1 {
                    return None;
                }
                let (is_large, is_clockwise) = (flag(text, &mut at)?, flag(text, &mut at)?);
                let from = (x, y);
                x = bx + number(text, &mut at)?;
                y = by + number(text, &mut at)?;
                let arc = Arc {
                    from,
                    to: (x, y),
                    radii,
                    is_large,
                    is_clockwise,
                };
                arc.trace(path);
            }
            b'Z' => {
                path.close();
                (x, y) = start;
                if starts_number(text, at) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(())
}

pub fn render(icon: &Icon, size: u32) -> Vec<Layer> {
    svg::render(&icon.svg, size)
        .or_else(|_| svg::render(&APPLICATION.svg, size))
        .unwrap_or_default()
}
