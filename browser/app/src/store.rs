use alloc::format;
use alloc::string::String;

use hxproto::time;
use hxrt::println;
use hxweb_wire::Allowed;
use nook_browser_core::{Page, Settings, Shelf};
use nook_ui::app::{
    FileError, config_value, home_directory, is_directory, make_dir, read_limited, rename_path, write_private_file,
};

const DATA: [&str; 3] = [".local", "share", "nook-browser"];
const CONFIG: [&str; 2] = [".config", "nook-browser"];
const BOOKMARKS: &str = "bookmarks";
const HISTORY: &str = "history";
const SETTINGS: &str = "settings";
const MAX_FILE: usize = 8 << 20;
const OFF: &str = "off";

pub struct Store {
    pub shelf: Shelf,
}

fn folder(parts: &[&str]) -> String {
    let home = home_directory().unwrap_or_default();
    parts
        .iter()
        .fold(home, |path, part| format!("{}/{part}", path.trim_end_matches('/')))
}

fn read(parts: &[&str], name: &str) -> Option<String> {
    let bytes = read_limited(&format!("{}/{name}", folder(parts)), MAX_FILE)?;
    String::from_utf8(bytes).ok()
}

fn write(parts: &[&str], name: &str, text: &str) -> Result<(), FileError> {
    for depth in 1..=parts.len() {
        let path = folder(&parts[..depth]);
        if !is_directory(&path) {
            make_dir(&path)?;
        }
    }
    let path = format!("{}/{name}", folder(parts));
    let draft = format!("{path}.new");
    write_private_file(&draft, text.as_bytes())?;
    rename_path(&draft, &path)
}

fn save(parts: &[&str], name: &str, text: &str) {
    if let Err(e) = write(parts, name, text) {
        println!("nook-browser: cannot save the {name}: {e:?}");
    }
}

fn now() -> u64 {
    time::now().seconds.max(0) as u64
}

fn earlier_settings() -> Settings {
    let is_on = |key: &str| config_value(key).as_deref() != Some(OFF);
    Settings {
        allowed: Allowed {
            scripts: is_on("browser-javascript"),
            styles: is_on("browser-styles"),
            images: is_on("browser-images"),
            fonts: is_on("browser-fonts"),
        },
        ..Settings::default()
    }
}

impl Store {
    pub fn open() -> Self {
        let mut shelf = Shelf::read(
            &read(&DATA, BOOKMARKS).unwrap_or_default(),
            &read(&DATA, HISTORY).unwrap_or_default(),
            "",
        );
        shelf.settings = read(&CONFIG, SETTINGS).map_or_else(earlier_settings, |text| Settings::read(&text));
        Self { shelf }
    }

    pub fn marks(&self) -> &[Page] {
        match self.shelf.settings.shows_bookmarks {
            true => &self.shelf.bookmarks,
            false => &[],
        }
    }

    pub fn save_settings(&self) {
        save(&CONFIG, SETTINGS, &self.shelf.settings.text());
    }

    pub fn save_history(&self) {
        save(&DATA, HISTORY, &self.shelf.history_text());
    }

    pub fn toggle_mark(&mut self, url: &str, title: &str) {
        self.shelf.toggle_mark(url, title, now());
        save(&DATA, BOOKMARKS, &self.shelf.bookmarks_text());
    }

    pub fn visit(&mut self, url: &str, title: &str) {
        self.shelf.visit(url, title, now());
    }

    pub fn forget_history(&mut self) {
        self.shelf.history.clear();
        self.save_history();
    }
}
