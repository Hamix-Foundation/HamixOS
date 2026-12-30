use std::fs::{self, File, Permissions};
use std::io::{self, Write};
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use nook_browser_core::Shelf as Pages;

const FOLDER: &str = "nook-browser";
const MAX_FILE: u64 = 8 << 20;
const PRIVATE: u32 = 0o600;

pub struct Shelf {
    data: Option<PathBuf>,
    config: Option<PathBuf>,
    pages: Pages,
}

impl Deref for Shelf {
    type Target = Pages;

    fn deref(&self) -> &Self::Target {
        &self.pages
    }
}

impl DerefMut for Shelf {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.pages
    }
}

fn folder(variable: &str, fallback: &str) -> Option<PathBuf> {
    let named = std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    let base = named.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(fallback)))?;
    Some(base.join(FOLDER))
}

fn read(folder: Option<&Path>, name: &str) -> String {
    let Some(path) = folder.map(|f| f.join(name)) else {
        return String::new();
    };
    match fs::metadata(&path) {
        Ok(about) if about.len() <= MAX_FILE => fs::read_to_string(path).unwrap_or_default(),
        _ => String::new(),
    }
}

fn write(folder: &Path, name: &str, text: &str) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let draft = folder.join(format!("{name}.new"));
    let mut file = File::create(&draft)?;
    file.set_permissions(Permissions::from_mode(PRIVATE))?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(draft, folder.join(name))
}

fn save(folder: Option<&Path>, name: &str, text: &str) {
    if let Some(folder) = folder
        && let Err(e) = write(folder, name, text)
    {
        eprintln!("nook-browser: cannot save the {name}: {e}");
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Shelf {
    pub fn open() -> Self {
        let data = folder("XDG_DATA_HOME", ".local/share");
        let config = folder("XDG_CONFIG_HOME", ".config");
        let pages = Pages::read(
            &read(data.as_deref(), "bookmarks"),
            &read(data.as_deref(), "history"),
            &read(config.as_deref(), "settings"),
        );
        Self { data, config, pages }
    }

    pub fn save_settings(&self) {
        save(self.config.as_deref(), "settings", &self.settings.text());
    }

    pub fn save_history(&self) {
        save(self.data.as_deref(), "history", &self.history_text());
    }

    pub fn toggle_mark(&mut self, url: &str, title: &str) {
        self.pages.toggle_mark(url, title, now());
        save(self.data.as_deref(), "bookmarks", &self.bookmarks_text());
    }

    pub fn visit(&mut self, url: &str, title: &str) {
        self.pages.visit(url, title, now());
    }

    pub fn forget_history(&mut self) {
        self.history.clear();
        self.save_history();
    }
}
