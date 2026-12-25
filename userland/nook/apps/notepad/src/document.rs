use alloc::format;
use alloc::string::String;

use nook_ui::app::{FileError, read_file, write_file};

const DEFAULT_NAME: &str = "Notes.txt";
const FALLBACK_HOME: &str = "/tmp";
const HOME: &[u8] = b"HOME=";

pub struct Document {
    pub path: String,
    pub modified: bool,
}

fn home() -> &'static str {
    hxrt::environment()
        .find_map(|v| v.strip_prefix(HOME))
        .and_then(|h| core::str::from_utf8(h).ok())
        .filter(|h| h.starts_with('/'))
        .unwrap_or(FALLBACK_HOME)
}

impl Document {
    pub fn from_arguments() -> Self {
        let given = hxrt::args().nth(1).and_then(|a| core::str::from_utf8(a).ok());
        let path = match given {
            Some(path) => String::from(path),
            None => format!("{}/{DEFAULT_NAME}", home().trim_end_matches('/')),
        };
        Self { path, modified: false }
    }

    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    pub fn title(&self) -> String {
        match self.modified {
            true => format!("{} • Notepad", self.name()),
            false => format!("{} — Notepad", self.name()),
        }
    }

    pub fn label(&self) -> String {
        match self.modified {
            true => format!("{} •", self.name()),
            false => String::from(self.name()),
        }
    }

    pub fn load(&self) -> String {
        read_file(&self.path).unwrap_or_default()
    }

    pub fn save(&mut self, text: &str) -> Result<(), FileError> {
        write_file(&self.path, text.as_bytes())?;
        self.modified = false;
        Ok(())
    }
}
