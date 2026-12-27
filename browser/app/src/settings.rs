use hxrt::println;
use hxweb_wire::Allowed;
use nook_ui::app::{config_value, save_setting};

use crate::chrome;

const OFF: &str = "off";
const ON: &str = "on";
const KEYS: [(u32, &str); 4] = [
    (chrome::SCRIPTS, "browser-javascript"),
    (chrome::STYLES, "browser-styles"),
    (chrome::IMAGES, "browser-images"),
    (chrome::FONTS, "browser-fonts"),
];

pub fn part(allowed: &mut Allowed, command: u32) -> Option<&mut bool> {
    match command {
        chrome::SCRIPTS => Some(&mut allowed.scripts),
        chrome::STYLES => Some(&mut allowed.styles),
        chrome::IMAGES => Some(&mut allowed.images),
        chrome::FONTS => Some(&mut allowed.fonts),
        _ => None,
    }
}

pub fn switches(mut allowed: Allowed) -> impl Iterator<Item = (u32, bool)> {
    KEYS.into_iter()
        .filter_map(move |(command, _)| Some((command, *part(&mut allowed, command)?)))
}

pub fn load() -> Allowed {
    let mut allowed = Allowed::default();
    for (command, key) in KEYS {
        if let Some(on) = part(&mut allowed, command) {
            *on = config_value(key).as_deref() != Some(OFF);
        }
    }
    allowed
}

pub fn save(mut allowed: Allowed, command: u32) {
    let Some(&(_, key)) = KEYS.iter().find(|(c, _)| *c == command) else {
        return;
    };
    let Some(on) = part(&mut allowed, command) else {
        return;
    };
    if save_setting(key, if *on { ON } else { OFF }).is_err() {
        println!("nook-browser: the setting could not be saved");
    }
}
