use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::greeter;

const MODE_FILE: &str = "/etc/login-mode";
const STAGED_FILE: &str = "/etc/login-mode.new";
const PUBLIC_MODE: u32 = 0o644;
pub const DESKTOP: &str = "/bin/nook";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Graphical,
    Console,
    Text,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Graphical, Self::Console, Self::Text];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Graphical => "graphical",
            Self::Console => "console",
            Self::Text => "text",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.name() == name.trim())
    }

    pub fn current() -> Self {
        if !Path::new(DESKTOP).exists() {
            return Self::Text;
        }
        let chosen = std::fs::read_to_string(MODE_FILE)
            .ok()
            .and_then(|text| Self::parse(&text));
        match chosen.unwrap_or(Self::Graphical) {
            Self::Graphical if !greeter::is_installed() => Self::Console,
            mode => mode,
        }
    }

    pub fn save(self) -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(PUBLIC_MODE)
            .open(STAGED_FILE)?;
        writeln!(file, "{}", self.name())?;
        file.sync_all()?;
        std::fs::rename(STAGED_FILE, MODE_FILE)
    }
}
