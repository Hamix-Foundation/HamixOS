use std::process::Command;

use hxfs_volume::{BLOCK, Disk, DiskError};
use hxparts::{Kind, Range, Scheme, Table};
use hxslots::format::{Item, format, least_sectors};
use hxslots::{Part, Slots};

const START: u64 = 2048;

#[derive(Clone)]
struct Memory(Vec<u8>);

impl Disk for Memory {
    fn blocks(&self) -> u64 {
        (self.0.len() / BLOCK) as u64
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        let at = first as usize * BLOCK;
        out.copy_from_slice(self.0.get(at..at + out.len()).ok_or(DiskError::OutOfRange)?);
        Ok(())
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        let at = first as usize * BLOCK;
        let place = self.0.get_mut(at..at + data.len()).ok_or(DiskError::OutOfRange)?;
        place.copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        Ok(())
    }
}

fn pattern(length: usize) -> Vec<u8> {
    (0..length).map(|i| (i * 31 + i / 509) as u8).collect()
}

fn items<'a>(kernel: &'a [u8], menu: &'a [u8]) -> Vec<Item<'a>> {
    let item = |path, data: &'a [u8], size| Item { path, data, size };
    vec![
        item("EFI/BOOT/BOOTX64.EFI", kernel, kernel.len() as u64),
        item("boot/a/hxboot.cfg", menu, 16 << 10),
        item("boot/a/microhx", kernel, 4 << 20),
        item("boot/a/initrd", kernel, 8 << 20),
        item("boot/b/hxboot.cfg", &[], 16 << 10),
        item("boot/b/microhx", &[], 4 << 20),
        item("boot/b/initrd", &[], 8 << 20),
        item("boot/active", b"a", 1),
    ]
}

fn prepared(scheme: Scheme, extra: u64) -> (Memory, Range, Vec<u8>) {
    let kernel = pattern(1_500_001);
    let items = items(&kernel, b"title HamixOS\n");
    let range = Range {
        start: START,
        sectors: (least_sectors(&items) + extra).next_multiple_of(2048),
    };
    let mut disk = Memory(vec![0xa5; (range.end() as usize + 4096) * 512]);
    let mut table = Table::empty(scheme, &disk, [3; 16]).unwrap();
    table.add(Kind::Boot, range, [4; 16]).unwrap();
    table.write(&mut disk).unwrap();
    format(&mut disk, range, 7, &items).unwrap();
    (disk, range, kernel)
}

#[test]
fn a_fresh_boot_partition_holds_both_slots() {
    for (scheme, extra) in [(Scheme::Classic, 0), (Scheme::Guid, 0), (Scheme::Classic, 600_000)] {
        let (disk, _, kernel) = prepared(scheme, extra);
        let mut slots = Slots::find(disk).unwrap();
        assert_eq!(slots.active().letter(), b'a');
        assert_eq!(slots.capacity(slots.active(), Part::Initrd), 8 << 20);
        let mut out = vec![1; kernel.len() + 100];
        slots.read(slots.active(), Part::Kernel, 0, &mut out).unwrap();
        assert!(out.starts_with(&kernel) && out[kernel.len()..].iter().all(|&b| b == 0));
        slots.write_spare(Part::Menu, 0, b"title next").unwrap();
        assert_eq!(slots.switch().unwrap().letter(), b'b');
    }
}

#[test]
fn a_known_tool_finds_no_mistake() {
    for extra in [0, 600_000] {
        let (disk, range, _) = prepared(Scheme::Classic, extra);
        let path = std::env::temp_dir().join(format!("hxslots-{}-{extra}.img", std::process::id()));
        let bytes = &disk.0[range.start as usize * 512..range.end() as usize * 512];
        std::fs::write(&path, bytes).unwrap();
        let checked = Command::new("fsck.fat").arg("-n").arg(&path).output();
        std::fs::remove_file(&path).unwrap();
        if let Ok(output) = checked {
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
        }
    }
}

#[test]
fn a_small_partition_is_refused() {
    let kernel = pattern(1000);
    let items = items(&kernel, b"");
    let range = Range {
        start: START,
        sectors: 40_000,
    };
    let mut disk = Memory(vec![0; 64 << 20]);
    assert!(format(&mut disk, range, 7, &items).is_err());
}
