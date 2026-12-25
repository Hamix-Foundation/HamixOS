use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use nook_ui::app::{file_size, join, parent_of, sorted_entries};

const ROOT: &str = "/";
const KIB: u64 = 1024;
const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub folder: bool,
}

pub struct Browser {
    pub directory: String,
    back: Vec<String>,
    forward: Vec<String>,
    pub show_hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    Copy,
    Move,
}

pub fn human_size(bytes: u64) -> String {
    if bytes < KIB {
        return format!("{bytes} bytes");
    }
    let mut value = bytes;
    let mut unit = 0;
    while value >= KIB * KIB && unit + 1 < UNITS.len() {
        value /= KIB;
        unit += 1;
    }
    let tenths = value * 10 / KIB;
    format!("{}.{} {}", tenths / 10, tenths % 10, UNITS[unit])
}

pub fn describe(directory: &str, item: &Item) -> String {
    match item.folder {
        true => format!("“{}” — folder", item.name),
        false => match file_size(&join(directory, &item.name)) {
            Some(size) => format!("“{}” — {}", item.name, human_size(size)),
            None => format!("“{}”", item.name),
        },
    }
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains('/')
}

pub fn free_name(directory: &str, wanted: &str) -> String {
    let taken = |name: &str| nook_ui::app::exists(&join(directory, name));
    if !taken(wanted) {
        return String::from(wanted);
    }
    let (stem, extension) = match wanted.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, format!(".{extension}")),
        _ => (wanted, String::new()),
    };
    (2..)
        .map(|n| format!("{stem} {n}{extension}"))
        .find(|name| !taken(name))
        .unwrap_or_else(|| String::from(wanted))
}

impl Browser {
    pub fn new(directory: String) -> Self {
        Self {
            directory,
            back: Vec::new(),
            forward: Vec::new(),
            show_hidden: false,
        }
    }

    pub fn items(&self) -> Vec<Item> {
        sorted_entries(&self.directory, self.show_hidden)
            .into_iter()
            .map(|(name, folder)| Item { name, folder })
            .collect()
    }

    pub fn go(&mut self, directory: String) -> bool {
        if directory == self.directory {
            return false;
        }
        let previous = core::mem::replace(&mut self.directory, directory);
        self.back.push(previous);
        self.forward.clear();
        true
    }

    pub fn back(&mut self) -> bool {
        let Some(previous) = self.back.pop() else {
            return false;
        };
        let current = core::mem::replace(&mut self.directory, previous);
        self.forward.push(current);
        true
    }

    pub fn forward(&mut self) -> bool {
        let Some(next) = self.forward.pop() else {
            return false;
        };
        let current = core::mem::replace(&mut self.directory, next);
        self.back.push(current);
        true
    }

    pub fn up(&mut self) -> bool {
        let parent = parent_of(&self.directory);
        self.go(parent)
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    pub fn at_root(&self) -> bool {
        self.directory == ROOT
    }

    pub fn path_of(&self, name: &str) -> String {
        join(&self.directory, name)
    }
}
