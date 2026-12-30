use alloc::string::String;
use alloc::vec::Vec;

use hxkeymap::{LayoutNumber, MAX_GROUPS, Shortcut};

use super::files::{FileError, config_value, save_setting};

const LAYOUTS_KEY: &str = "layouts";
const SHORTCUT_KEY: &str = "layout-switch";

pub fn chosen_layouts() -> Vec<LayoutNumber> {
    let saved = config_value(LAYOUTS_KEY).unwrap_or_default();
    let mut layouts: Vec<LayoutNumber> = Vec::new();
    for layout in saved.split_whitespace().filter_map(LayoutNumber::named) {
        if !layouts.contains(&layout) && layouts.len() < MAX_GROUPS {
            layouts.push(layout);
        }
    }
    if layouts.is_empty() {
        layouts.push(LayoutNumber::default());
    }
    layouts
}

pub fn save_layouts(layouts: &[LayoutNumber]) -> Result<(), FileError> {
    let ids: Vec<&str> = layouts.iter().map(|l| l.layout().id).collect();
    save_setting(LAYOUTS_KEY, &ids.join(" "))
}

pub fn chosen_shortcut() -> Shortcut {
    let saved: Option<String> = config_value(SHORTCUT_KEY);
    saved.as_deref().and_then(Shortcut::named).unwrap_or_default()
}

pub fn save_shortcut(shortcut: Shortcut) -> Result<(), FileError> {
    save_setting(SHORTCUT_KEY, shortcut.id())
}
