use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::{is_system, valid_version};

pub const SLOT_MARK: &str = "@SLOT@";
pub const VOLUME_MARK: &str = "@VOLUME@";
const ENTRY: &str = "entry ";
const VOLUME_BYTES: usize = 32;
const PREVIOUS: &str = " (previous)";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub package: String,
    pub arch: String,
    pub is_whole: bool,
}

impl Release {
    pub fn render(&self) -> String {
        format!(
            "version {}\npackage {}\narch {}\nsoftware {}\n",
            self.version,
            self.package,
            self.arch,
            if self.is_whole { "all" } else { "chosen" }
        )
    }

    pub fn parse(text: &str) -> Option<Self> {
        let value = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix(' '))
                .map(ToString::to_string)
        };
        Some(Self {
            version: value("version").filter(|version| valid_version(version))?,
            package: value("package").filter(|name| is_system(name))?,
            arch: value("arch")?,
            is_whole: value("software")? == "all",
        })
    }
}

fn argument<'a>(menu: &'a str, key: &str) -> Option<&'a str> {
    let is_value = |c: char| c.is_ascii_alphanumeric() || c == '.';
    let rest = &menu[menu.find(key)? + key.len()..];
    let end = rest.find(|c| !is_value(c)).unwrap_or(rest.len());
    Some(&rest[..end])
}

pub fn volume_of(menu: &str) -> Option<&str> {
    argument(menu, ":volume=").filter(|volume| volume.len() == VOLUME_BYTES)
}

pub fn version_of(menu: &str) -> Option<&str> {
    argument(menu, ":base=").filter(|version| valid_version(version))
}

fn first_entry(menu: &str) -> Option<(&str, Vec<&str>)> {
    let mut lines = menu.lines().skip_while(|line| !line.starts_with(ENTRY));
    let title = lines.next()?.strip_prefix(ENTRY)?;
    let body = lines
        .take_while(|line| !line.is_empty() && !line.starts_with(ENTRY))
        .collect();
    Some((title, body))
}

pub fn next_menu(template: &str, running: &str, slot: char) -> Option<String> {
    let mut menu = template
        .replace(SLOT_MARK, slot.encode_utf8(&mut [0; 4]))
        .replace(VOLUME_MARK, volume_of(running)?);
    let (title, body) = first_entry(running)?;
    menu.push_str(&format!("{ENTRY}{title}{PREVIOUS}\n{}\n", body.join("\n")));
    Some(menu)
}
