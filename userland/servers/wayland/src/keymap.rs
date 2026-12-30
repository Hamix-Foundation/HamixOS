use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::Connection;
use hxkeymap::{Layout, LayoutNumber, write_keymap};
use hxproto::Bytes;
use hxproto::vfs::{self, CREATE, READ, TRUNCATE, WRITE};
use hxrt::println;

const BASE: &str = "/usr/share/X11/xkb/keymap/hamixos-us.xkb";
const MAX_BASE_BYTES: usize = 256 * 1024;
const PRIVATE: u16 = 0o600;
const FORMAT_NONE: u32 = 0;
const FORMAT_XKB_V1: u32 = 1;

pub struct Keymap {
    pub file: vfs::Client,
    pub format: u32,
    pub size: u32,
    layouts: Vec<LayoutNumber>,
    path: String,
}

fn read_whole(root: &vfs::Client, path: &str) -> Option<String> {
    let file = root.open_path(path, READ, 0).ok()?;
    let mut text = Vec::new();
    let complete = loop {
        match file.read(vfs::IO_BYTES as u32) {
            Ok(chunk) if chunk.as_slice().is_empty() => break true,
            Ok(chunk) if text.len() + chunk.as_slice().len() <= MAX_BASE_BYTES => {
                text.extend_from_slice(chunk.as_slice());
            }
            _ => break false,
        }
    };
    let _ = file.release();
    String::from_utf8(text).ok().filter(|_| complete)
}

fn chosen(connection: &Connection) -> Vec<LayoutNumber> {
    let Ok(keyboard) = connection.keyboard() else {
        return Vec::from([LayoutNumber::default()]);
    };
    let numbers = keyboard.layouts.as_slice().iter();
    numbers.filter_map(|&n| LayoutNumber::new(n)).collect()
}

fn text_of(root: &vfs::Client, layouts: &[LayoutNumber]) -> Option<String> {
    let base = read_whole(root, BASE)?;
    let layouts: Vec<&Layout> = layouts.iter().map(|l| l.layout()).collect();
    let mut text = String::with_capacity(2 * base.len());
    write_keymap(&mut text, &base, &layouts).ok()?;
    text.push('\0');
    Some(text)
}

impl Keymap {
    pub fn new(root: &vfs::Client, runtime: &str, connection: &Connection) -> Option<Self> {
        Self::written(root, format!("{runtime}/.hxwayland-keymap"), chosen(connection))
    }

    fn written(root: &vfs::Client, path: String, layouts: Vec<LayoutNumber>) -> Option<Self> {
        let flags = READ | WRITE | CREATE | TRUNCATE;
        let file = root.open_path(&path, flags, PRIVATE).ok()?;
        let _ = root.remove(Bytes::from_slice(path.as_bytes())?, false);
        let text = text_of(root, &layouts).filter(|t| file.write_all(t.as_bytes()).is_ok());
        if text.is_none() {
            println!("hxwayland: no keymap from {BASE}, clients get none");
        }
        Some(Self {
            file,
            format: if text.is_some() { FORMAT_XKB_V1 } else { FORMAT_NONE },
            size: text.map_or(0, |t| t.len() as u32),
            layouts,
            path,
        })
    }

    pub fn group(&self, layout: LayoutNumber) -> u32 {
        self.layouts.iter().position(|l| *l == layout).unwrap_or(0) as u32
    }

    pub fn refresh(&mut self, root: &vfs::Client, connection: &Connection, layout: u8) -> bool {
        let is_known = self.layouts.iter().any(|l| l.number() == layout);
        if is_known {
            return false;
        }
        let Some(fresh) = Self::written(root, self.path.clone(), chosen(connection)) else {
            return false;
        };
        let old = core::mem::replace(self, fresh);
        let _ = old.file.release();
        true
    }
}
