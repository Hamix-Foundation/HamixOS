use alloc::string::String;
use core::ops::RangeInclusive;

use hxproto::window::{
    Effects, MAX_DESKTOPS, MOTION_GLIDE, MOTION_NONE, MOTION_UNFOLD, MOTION_ZOOM, PLAIN_PERCENT, Pointing,
};

use super::files::{FileError, config_value, read_config, save_setting, save_settings, setting};
use super::themes::current_look;

const MOTION_KEY: &str = "motion";
const SWITCHER_KEY: &str = "window-switcher";
const SNAP_KEY: &str = "snap-windows";
const LIFT_KEY: &str = "lift-windows";
const LAUNCHER_KEY: &str = "launcher";
const LAUNCHER_WIDTH_KEY: &str = "launcher-width";
const LAUNCHER_HEIGHT_KEY: &str = "launcher-height";
const GRID: &str = "grid";
const CATEGORIES: &str = "categories";
const EVERYWHERE: &str = "all";
const HERE: &str = "current";
const DESKTOPS_KEY: &str = "desktops";
const POINTER_SPEED: &str = "pointer-speed";
const LEFT_HANDED: &str = "left-handed";
const WHEEL_SPEED: &str = "wheel-speed";
const WHEEL_REVERSED: &str = "wheel-reversed";
const WHEEL_SMOOTH: &str = "wheel-smooth";
const TOUCHPAD_SPEED: &str = "touchpad-speed";
const SCROLL_SPEED: &str = "scroll-speed";
const SCROLL_NATURAL: &str = "scroll-natural";
const SCROLL_INERTIA: &str = "scroll-inertia";
const TAP_TO_CLICK: &str = "tap-to-click";
const YES: &str = "yes";
const NO: &str = "no";
const USUAL_DESKTOPS: u8 = 4;
const PLAIN_ACCENT: u32 = 0xff8e_95a0;

pub const SPEEDS: RangeInclusive<u16> = 25..=300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MotionStyle {
    pub id: &'static str,
    pub name: &'static str,
    pub hint: &'static str,
    pub code: u8,
}

pub const MOTIONS: [MotionStyle; 4] = [
    MotionStyle {
        id: "glide",
        name: "Glide",
        hint: "Windows slide in softly",
        code: MOTION_GLIDE,
    },
    MotionStyle {
        id: "zoom",
        name: "Zoom",
        hint: "Windows grow from their centre",
        code: MOTION_ZOOM,
    },
    MotionStyle {
        id: "unfold",
        name: "Unfold",
        hint: "Windows open like a blind",
        code: MOTION_UNFOLD,
    },
    MotionStyle {
        id: "none",
        name: "Off",
        hint: "Everything changes at once",
        code: MOTION_NONE,
    },
];

fn motion_named(id: Option<String>) -> MotionStyle {
    let known = MOTIONS.into_iter().find(|m| Some(m.id) == id.as_deref());
    known.unwrap_or(MOTIONS[0])
}

pub fn chosen_motion() -> MotionStyle {
    motion_named(config_value(MOTION_KEY))
}

pub fn is_lively() -> bool {
    chosen_motion().code != MOTION_NONE
}

pub fn save_motion(style: &MotionStyle) -> Result<(), FileError> {
    save_setting(MOTION_KEY, style.id)
}

pub fn save_desktops(count: u8) -> Result<(), FileError> {
    save_setting(DESKTOPS_KEY, &alloc::format!("{count}"))
}

pub fn save_switcher(is_everywhere: bool) -> Result<(), FileError> {
    save_setting(SWITCHER_KEY, if is_everywhere { EVERYWHERE } else { HERE })
}

pub fn snaps_windows() -> bool {
    config_value(SNAP_KEY).is_none_or(|value| value != NO)
}

pub fn save_snapping(is_on: bool) -> Result<(), FileError> {
    save_setting(SNAP_KEY, if is_on { YES } else { NO })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LauncherStyle {
    Categories,
    Grid,
}

pub fn chosen_launcher() -> LauncherStyle {
    match config_value(LAUNCHER_KEY).as_deref() {
        Some(GRID) => LauncherStyle::Grid,
        _ => LauncherStyle::Categories,
    }
}

pub const LAUNCHER_WIDTHS: RangeInclusive<u32> = 420..=900;
pub const LAUNCHER_HEIGHTS: RangeInclusive<u32> = 300..=740;

pub fn chosen_launcher_size(style: LauncherStyle) -> (u32, u32) {
    let (width, height) = match style {
        LauncherStyle::Categories => (500, 420),
        LauncherStyle::Grid => (500, 360),
    };
    let saved = |key: &str| config_value(key).and_then(|value| value.parse::<u32>().ok());
    (
        saved(LAUNCHER_WIDTH_KEY)
            .unwrap_or(width)
            .clamp(*LAUNCHER_WIDTHS.start(), *LAUNCHER_WIDTHS.end()),
        saved(LAUNCHER_HEIGHT_KEY)
            .unwrap_or(height)
            .clamp(*LAUNCHER_HEIGHTS.start(), *LAUNCHER_HEIGHTS.end()),
    )
}

pub fn save_launcher_size((width, height): (u32, u32)) -> Result<(), FileError> {
    let width = width.clamp(*LAUNCHER_WIDTHS.start(), *LAUNCHER_WIDTHS.end());
    let height = height.clamp(*LAUNCHER_HEIGHTS.start(), *LAUNCHER_HEIGHTS.end());
    save_settings(&[
        (LAUNCHER_WIDTH_KEY, alloc::format!("{width}")),
        (LAUNCHER_HEIGHT_KEY, alloc::format!("{height}")),
    ])
}

pub fn save_launcher(style: LauncherStyle) -> Result<(), FileError> {
    let value = match style {
        LauncherStyle::Categories => CATEGORIES,
        LauncherStyle::Grid => GRID,
    };
    save_setting(LAUNCHER_KEY, value)
}

pub fn save_lifting(is_on: bool) -> Result<(), FileError> {
    save_setting(LIFT_KEY, if is_on { YES } else { NO })
}

pub fn chosen_effects() -> Effects {
    let config = read_config();
    let desktops = setting(&config, DESKTOPS_KEY).and_then(|count| count.parse().ok());
    Effects {
        motion: motion_named(setting(&config, MOTION_KEY)).code,
        accent: current_look().accent.map_or(PLAIN_ACCENT, |accent| accent.color.0),
        desktops: desktops.unwrap_or(USUAL_DESKTOPS).clamp(1, MAX_DESKTOPS),
        switches_everywhere: setting(&config, SWITCHER_KEY).as_deref() == Some(EVERYWHERE),
        lifts_windows: setting(&config, LIFT_KEY).as_deref() != Some(NO),
    }
}

pub fn chosen_pointing() -> Pointing {
    let config = read_config();
    let speed = |key: &str| {
        let saved = setting(&config, key).and_then(|percent| percent.parse().ok());
        saved.unwrap_or(PLAIN_PERCENT).clamp(*SPEEDS.start(), *SPEEDS.end())
    };
    let is_on = |key: &str, usual: bool| setting(&config, key).map_or(usual, |value| value == YES);
    let usual = Pointing::default();
    Pointing {
        pointer_speed: speed(POINTER_SPEED),
        is_left_handed: is_on(LEFT_HANDED, usual.is_left_handed),
        wheel_speed: speed(WHEEL_SPEED),
        is_wheel_reversed: is_on(WHEEL_REVERSED, usual.is_wheel_reversed),
        wheel_glides: is_on(WHEEL_SMOOTH, usual.wheel_glides),
        touchpad_speed: speed(TOUCHPAD_SPEED),
        scroll_speed: speed(SCROLL_SPEED),
        is_scroll_natural: is_on(SCROLL_NATURAL, usual.is_scroll_natural),
        scroll_coasts: is_on(SCROLL_INERTIA, usual.scroll_coasts),
        taps_click: is_on(TAP_TO_CLICK, usual.taps_click),
    }
}

pub fn save_pointing(pointing: &Pointing) -> Result<(), FileError> {
    let percent = |value: u16| alloc::format!("{value}");
    let choice = |is_on: bool| String::from(if is_on { YES } else { NO });
    save_settings(&[
        (POINTER_SPEED, percent(pointing.pointer_speed)),
        (LEFT_HANDED, choice(pointing.is_left_handed)),
        (WHEEL_SPEED, percent(pointing.wheel_speed)),
        (WHEEL_REVERSED, choice(pointing.is_wheel_reversed)),
        (WHEEL_SMOOTH, choice(pointing.wheel_glides)),
        (TOUCHPAD_SPEED, percent(pointing.touchpad_speed)),
        (SCROLL_SPEED, percent(pointing.scroll_speed)),
        (SCROLL_NATURAL, choice(pointing.is_scroll_natural)),
        (SCROLL_INERTIA, choice(pointing.scroll_coasts)),
        (TAP_TO_CLICK, choice(pointing.taps_click)),
    ])
}
