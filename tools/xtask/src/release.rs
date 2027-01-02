use std::path::Path;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::Arch;
use crate::board::Board;
use crate::cpio::{self, Record};

pub use hxpantry::release::VOLUME_MARK;
use hxpantry::release::{Release, SLOT_MARK};

pub const VERSIONS: &str = "system";
const RELEASE_FILE: &str = "usr/release";
const MENU_BYTES: usize = 16 << 10;
const SLOT_STEP: usize = 4 << 20;
const ROOM_FOR_GROWTH: usize = 2;
const MENU_SECONDS: u32 = 3;
const DIRECTORY_MODE: u32 = 0o755;
const FILE_MODE: u32 = 0o644;
const SECONDS_PER_DAY: u64 = 86_400;
const OWN_INODES: u32 = 1 << 30;
const DEFAULTS_INODES: u32 = 1 << 29;
const SLOTS: [&str; 2] = ["a", "b"];

pub fn version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        stamped(now)
    })
}

fn stamped(now: u64) -> String {
    let (year, month, day) = civil(now / SECONDS_PER_DAY);
    let minutes = now % SECONDS_PER_DAY / 60;
    format!(
        "{}.{year:04}{month:02}{day:02}{:02}{:02}",
        env!("CARGO_PKG_VERSION"),
        minutes / 60,
        minutes % 60
    )
}

fn civil(days: u64) -> (u64, u64, u64) {
    let shifted = days + 719_468;
    let era = shifted / 146_097;
    let of_era = shifted % 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    (era * 400 + year_of_era + u64::from(month <= 2), month, day)
}

pub fn package_name(board: Board) -> String {
    match board {
        Board::Generic => "hamixos".into(),
        board => format!("hamixos-{}", board.key()),
    }
}

pub fn describe(version: &str, arch: Arch, board: Board, is_whole: bool) -> Release {
    Release {
        version: version.into(),
        package: package_name(board),
        arch: arch.name().into(),
        is_whole,
    }
}

pub const LIVE_ONLY: [&str; 5] = [
    "bin/hxsetup",
    "bin/hxinstall",
    "bin/nook-install",
    "usr/share/applications/nook-install.desktop",
    "usr/share/icons/hicolor/scalable/apps/nook-install.svg",
];
const COPIED: [&str; 3] = ["bin", "usr", "lib"];
const PACKAGE_STATE: &str = "var/lib/pantry/";

fn is_copied(name: &str) -> bool {
    name.starts_with(PACKAGE_STATE) || COPIED.iter().any(|dir| name.split('/').next() == Some(dir))
}

fn is_base(name: &str) -> bool {
    let is_local = name == "usr/local" || name.starts_with("usr/local/");
    !is_local && ["bin", "usr"].iter().any(|dir| name.split('/').next() == Some(dir))
}

struct Named {
    name: String,
    mode: u32,
    data: Vec<u8>,
}

pub struct Tree<'a> {
    kept: Vec<Record<'a>>,
    moved: Vec<(String, Record<'a>)>,
    own: Vec<Named>,
}

impl<'a> Tree<'a> {
    fn directories(names: &[String]) -> Vec<Named> {
        names
            .iter()
            .map(|name| Named {
                name: name.clone(),
                mode: cpio::DIRECTORY | DIRECTORY_MODE,
                data: Vec::new(),
            })
            .collect()
    }

    fn base(system: &[Record<'a>], defaults: &[Record<'a>], prefix: &str, release: &Release) -> Self {
        let place = |record: &Record<'a>| (format!("{prefix}{}", record.name), *record);
        let is_default =
            |record: &&Record| record.name.split('/').next() == Some("etc") && record.name != "etc/selftest";
        let moved = system
            .iter()
            .filter(|record| is_base(record.name))
            .map(place)
            .chain(defaults.iter().filter(is_default).map(|record| {
                let (name, record) = place(record);
                let inode = record.inode | DEFAULTS_INODES;
                (name, Record { inode, ..record })
            }))
            .collect();
        let mut own = Self::directories(&[format!("{prefix}usr/local")]);
        own.push(Named {
            name: format!("{prefix}{RELEASE_FILE}"),
            mode: cpio::REGULAR | FILE_MODE,
            data: release.render().into_bytes(),
        });
        Self {
            kept: Vec::new(),
            moved,
            own,
        }
    }

    pub fn installed(system: &[Record<'a>], defaults: &[Record<'a>], release: &Release) -> Self {
        let root = format!("{VERSIONS}/{}", release.version);
        let mut tree = Self::base(system, defaults, &format!("{root}/"), release);
        tree.kept = system.iter().filter(|record| !is_base(record.name)).copied().collect();
        let mut places = Self::directories(&[VERSIONS, &root, "bin", "usr", "usr/local"].map(String::from));
        places.retain(|place| tree.kept.iter().all(|record| record.name != place.name));
        places.append(&mut tree.own);
        tree.own = places;
        tree
    }

    pub fn skeleton(mut self) -> Result<Vec<u8>, String> {
        let is_bare = |record: &Record| record.mode & cpio::DIRECTORY != 0 || !is_copied(record.name);
        self.kept.retain(is_bare);
        self.moved.retain(|(_, record)| is_bare(record));
        cpio::rebuild(&self.records())
    }

    pub fn records(&self) -> Vec<Record<'_>> {
        let own = (OWN_INODES..).zip(&self.own).map(|(inode, own)| Record {
            inode,
            name: &own.name,
            mode: own.mode,
            uid: 0,
            gid: 0,
            data: &own.data,
        });
        let moved = self.moved.iter().map(|(name, record)| Record { name, ..*record });
        let mut records: Vec<Record> = own.chain(self.kept.iter().copied()).chain(moved).collect();
        records.sort_by_key(|record| (record.mode & cpio::DIRECTORY == 0, record.name.matches('/').count()));
        records
    }
}

pub struct Menu<'a> {
    pub version: &'a str,
    pub cmdline: &'a str,
    pub initrd_bytes: usize,
}

impl Menu<'_> {
    pub fn template(&self) -> String {
        let entry = |title: &str, extra: &str| {
            format!(
                "entry HamixOS {}{title}\nkernel /boot/{SLOT_MARK}/microhx {}{extra}\nmodule /boot/{SLOT_MARK}/initrd {}\n",
                self.version, self.cmdline, self.initrd_bytes
            )
        };
        format!(
            "title HamixOS\ntimeout {MENU_SECONDS}\ndefault 0\nautodetect off\n{}{}{}",
            entry("", ""),
            entry(" (debug log)", " loglevel=debug splash=console"),
            entry(" (without IOMMU protection)", " iommu=off")
        )
    }
}

fn padded(mut bytes: Vec<u8>, length: usize, with: u8, what: &str) -> Result<Vec<u8>, String> {
    if bytes.len() > length {
        return Err(format!("{what} does not fit into its boot slot"));
    }
    bytes.resize(length, with);
    Ok(bytes)
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn write_slots(files: &Path, menu: &Menu, volume: &str, kernel: &[u8], initrd: &[u8]) -> Result<(), String> {
    let with_room = |bytes: &[u8]| (ROOM_FOR_GROWTH * bytes.len()).next_multiple_of(SLOT_STEP);
    let (kernel_bytes, initrd_bytes) = (with_room(kernel), with_room(initrd));
    let text = menu
        .template()
        .replace(SLOT_MARK, SLOTS[0])
        .replace(VOLUME_MARK, volume);
    let filled = [text.into_bytes(), kernel.to_vec(), initrd.to_vec()];
    for (slot, [menu, kernel, initrd]) in SLOTS.into_iter().zip([filled, Default::default()]) {
        let directory = files.join("boot").join(slot);
        write(
            &directory.join("hxboot.cfg"),
            &padded(menu, MENU_BYTES, b'\n', "the boot menu")?,
        )?;
        write(
            &directory.join("microhx"),
            &padded(kernel, kernel_bytes, 0, "the kernel")?,
        )?;
        write(
            &directory.join("initrd"),
            &padded(initrd, initrd_bytes, 0, "the initrd")?,
        )?;
    }
    write(&files.join("boot/active"), SLOTS[0].as_bytes())
}

pub struct Update<'a> {
    pub system: &'a [Record<'a>],
    pub menu: Menu<'a>,
    pub kernel: &'a [u8],
    pub initrd: &'a [u8],
}

pub fn archive(update: &Update, release: &Release) -> Result<Vec<u8>, String> {
    let mut tree = Tree::base(update.system, update.system, "", release);
    tree.own.extend(Tree::directories(&["boot".to_string()]));
    let files = [
        ("boot/menu", update.menu.template().into_bytes()),
        ("boot/microhx", update.kernel.to_vec()),
        ("boot/initrd", update.initrd.to_vec()),
    ];
    tree.own.extend(files.map(|(name, data)| Named {
        name: name.into(),
        mode: cpio::REGULAR | FILE_MODE,
        data,
    }));
    cpio::rebuild(&tree.records())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_carry_the_time_of_the_build() {
        assert!(stamped(0).ends_with(".197001010000"));
        assert!(stamped(1_798_234_200).ends_with(".202612252130"));
        assert!(stamped(1_709_210_096).ends_with(".202402291234"));
        assert!(hxpantry::valid_version(version()));
    }

    #[test]
    fn default_configuration_is_a_copy_and_not_a_link() {
        let record = |name| Record {
            inode: 5,
            name,
            mode: cpio::REGULAR,
            uid: 0,
            gid: 0,
            data: b"x",
        };
        let records = [record("etc/group")];
        let release = describe("1.0", Arch::X86_64, Board::Generic, true);
        let tree = Tree::installed(&records, &records, &release);
        let of = |name: &str| tree.records().iter().find(|r| r.name == name).unwrap().inode;
        assert_ne!(of("etc/group"), of("system/1.0/etc/group"));
    }

    #[test]
    fn only_programs_and_shared_files_belong_to_the_base() {
        for (name, expected) in [
            ("bin", true),
            ("bin/hxsh", true),
            ("usr/share/icons", true),
            ("usr/local", false),
            ("usr/local/bin/x", false),
            ("etc/passwd", false),
            ("home", false),
        ] {
            assert_eq!(is_base(name), expected, "{name}");
        }
    }
}
