use alloc::format;
use alloc::string::String;

use hxinstall_plan::{DiskState, FoundDisk, MEBIBYTE};
use hxparts::Kind;

const GIBIBYTE: u64 = 1024 * MEBIBYTE;
const TENTHS: u64 = 10;

pub fn size(sectors: u64) -> String {
    match sectors {
        GIBIBYTE.. => {
            let tenths = sectors / (GIBIBYTE / TENTHS);
            format!("{}.{} GiB", tenths / TENTHS, tenths % TENTHS)
        }
        _ => format!("{} MiB", sectors / MEBIBYTE),
    }
}

pub const fn kind(kind: Kind, is_new: bool) -> &'static str {
    match (kind, is_new) {
        (Kind::Boot, true) => "Boot",
        (Kind::Boot, false) => "Boot of another system",
        (Kind::Volume, true) => "HamixOS",
        (Kind::Volume, false) => "HamixOS installed before",
        (Kind::Swap, true) => "Swap",
        (Kind::Swap, false) => "Swap of another HamixOS",
        (Kind::Windows, _) => "Windows",
        (Kind::Linux, _) => "Linux",
        (Kind::Extended, _) => "Extended",
        (Kind::Other, _) => "Other",
    }
}

pub const fn kind_class(kind: Kind, is_new: bool) -> &'static str {
    match kind {
        Kind::Boot if is_new => "part-boot",
        Kind::Volume if is_new => "part-system",
        Kind::Swap if is_new => "part-swap",
        _ => "part-other",
    }
}

pub fn disk_state(disk: &FoundDisk) -> String {
    let parts = disk.sketch.as_ref().map_or(0, |sketch| sketch.parts.len());
    match disk.state {
        DiskState::Empty => "Empty".into(),
        DiskState::Damaged => "The partition table is damaged".into(),
        DiskState::Labelled(_) => match parts {
            0 => "No partitions".into(),
            1 => "1 partition".into(),
            count => format!("{count} partitions"),
        },
        DiskState::Medium => "HamixOS is running from it".into(),
        DiskState::ReadOnly => "Cannot be written".into(),
    }
}

pub fn disk_name(disk: &FoundDisk) -> String {
    format!("Disk {}, {}", disk.number + 1, size(disk.sectors))
}

pub fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(letters).chain(['.']).collect()
}
