use std::fs;
use std::path::{Path, PathBuf};

use hxinstall_plan::{MEBIBYTE, Needs, PAYLOAD};
use hxpantry::release::Release;
use hxslots::format::{Item, least_sectors};

use crate::fault::{Fault, at};

const MENU_BYTES: u64 = 16 << 10;
const SLOT_STEP: u64 = 4 << 20;
const ROOM_FOR_GROWTH: u64 = 2;
const SPARE_SYSTEM: u64 = 128 * MEBIBYTE;
const SLOTS: [[&str; 3]; 2] = [
    ["boot/a/hxboot.cfg", "boot/a/microhx", "boot/a/initrd"],
    ["boot/b/hxboot.cfg", "boot/b/microhx", "boot/b/initrd"],
];
const MARKER: &str = "boot/active";
const FIRST_SLOT: &[u8] = b"a";

pub struct Payload {
    pub menu: String,
    pub kernel: Vec<u8>,
    pub initrd: Vec<u8>,
    pub skeleton: Vec<u8>,
    pub bios: Option<Vec<u8>>,
    pub release: Release,
    pub live_only: Vec<PathBuf>,
    loader: Vec<u8>,
    loader_path: String,
}

fn read(name: &str) -> Result<Vec<u8>, Fault> {
    let path = Path::new(PAYLOAD).join(name);
    fs::read(&path).map_err(at(&path))
}

fn text(name: &'static str) -> Result<String, Fault> {
    String::from_utf8(read(name)?).map_err(|_| Fault::Incomplete(name))
}

const fn slot_bytes(length: usize) -> u64 {
    (ROOM_FOR_GROWTH * length as u64).next_multiple_of(SLOT_STEP)
}

impl Payload {
    pub fn load() -> Result<Self, Fault> {
        if !Path::new(PAYLOAD).exists() {
            return Err(Fault::NotLive);
        }
        let release = Release::parse(&text("release")?).ok_or(Fault::Incomplete("release"))?;
        Ok(Self {
            menu: text("menu")?,
            kernel: read("microhx")?,
            initrd: read("initrd")?,
            skeleton: read("skeleton")?,
            bios: fs::read(Path::new(PAYLOAD).join("loader.bios")).ok(),
            release,
            live_only: text("live-only")?
                .lines()
                .map(|name| Path::new("/").join(name))
                .collect(),
            loader: read("loader.efi")?,
            loader_path: format!("EFI/BOOT/{}", text("loader.name")?.trim()),
        })
    }

    pub fn boot_items<'a>(&'a self, menu: &'a [u8], blank: &'a [u8]) -> [Item<'a>; 8] {
        let item = |path, data: &'a [u8], size| Item { path, data, size };
        let (kernel, initrd) = (slot_bytes(self.kernel.len()), slot_bytes(self.initrd.len()));
        let [[menu_a, kernel_a, initrd_a], [menu_b, kernel_b, initrd_b]] = SLOTS;
        [
            item(&self.loader_path, &self.loader, self.loader.len() as u64),
            item(menu_a, menu, menu.len() as u64),
            item(kernel_a, &self.kernel, kernel),
            item(initrd_a, &self.initrd, initrd),
            item(menu_b, blank, blank.len() as u64),
            item(kernel_b, &[], kernel),
            item(initrd_b, &[], initrd),
            item(MARKER, FIRST_SLOT, 1),
        ]
    }

    pub fn blank_menu() -> Vec<u8> {
        vec![b'\n'; MENU_BYTES as usize]
    }

    pub fn needs(&self, system_bytes: u64) -> Needs {
        let blank = Self::blank_menu();
        let boot = least_sectors(&self.boot_items(&blank, &blank));
        let system = system_bytes / 512 * 5 / 4 + SPARE_SYSTEM;
        Needs {
            boot: boot.next_multiple_of(MEBIBYTE),
            system: system.next_multiple_of(MEBIBYTE),
        }
    }
}
