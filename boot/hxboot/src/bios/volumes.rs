use crate::config::{Config, Entry, Kind, VolumeSpec, intern};
use crate::disk::{Disk, SECTOR};
use crate::error::Error;
use crate::fat::u32_at;

const BDA_DISKS: usize = 0x475;
const MAX_DISKS: usize = 16;
const MAX_LOGICAL: usize = 64;
const EXTENDED: [u8; 3] = [0x05, 0x0f, 0x85];
const PROTECTIVE: u8 = 0xee;
const ENTRY_AT: usize = 0x7be;
const BOOT_SECTOR_AT: usize = 0x7c00;

unsafe extern "C" {
    fn hxboot_bios_chain(drive: u32, si: u32) -> !;
}

#[derive(Clone, Copy)]
pub struct Partition {
    pub number: usize,
    pub kind: u8,
    pub lba: u64,
    pub entry: [u8; 16],
}

pub fn disks() -> usize {
    (unsafe { (BDA_DISKS as *const u8).read_volatile() } as usize).clamp(1, MAX_DISKS)
}

pub fn drive(disk: usize) -> u8 {
    0x80 + disk as u8
}

fn boot_signature(s: &[u8; SECTOR]) -> bool {
    s[510..512] == [0x55, 0xaa]
}

fn has_code(s: &[u8; SECTOR]) -> bool {
    boot_signature(s) && s[0] != 0 && s[..440].iter().any(|&b| b != 0)
}

pub fn partitions(disk: &Disk, mut f: impl FnMut(Partition) -> bool) -> Result<(), Error> {
    let mut mbr = [0u8; SECTOR];
    disk.read(0, &mut mbr)?;
    if !boot_signature(&mbr) {
        return Ok(());
    }
    let mut extended = None;
    for i in 0..4 {
        let e: [u8; 16] = mbr[446 + 16 * i..462 + 16 * i].try_into().unwrap();
        let lba = u64::from(u32_at(&e, 8));
        if e[4] == 0 || lba == 0 {
            continue;
        }
        if e[4] == PROTECTIVE {
            return Ok(());
        }
        if EXTENDED.contains(&e[4]) {
            extended.get_or_insert(lba);
            continue;
        }
        if !f(Partition {
            number: i + 1,
            kind: e[4],
            lba,
            entry: e,
        }) {
            return Ok(());
        }
    }
    let Some(base) = extended else { return Ok(()) };
    let mut ebr_lba = base;
    for n in 0..MAX_LOGICAL {
        let mut ebr = [0u8; SECTOR];
        disk.read(ebr_lba, &mut ebr)?;
        if !boot_signature(&ebr) {
            break;
        }
        let mut e: [u8; 16] = ebr[446..462].try_into().unwrap();
        let rel = u64::from(u32_at(&e, 8));
        if e[4] != 0 && rel != 0 {
            let lba = ebr_lba + rel;
            e[8..12].copy_from_slice(&(lba.min(u32::MAX as u64) as u32).to_le_bytes());
            if !f(Partition {
                number: 5 + n,
                kind: e[4],
                lba,
                entry: e,
            }) {
                break;
            }
        }
        let next = &ebr[462..478];
        let link = u64::from(u32_at(next, 8));
        if !EXTENDED.contains(&next[4]) || link == 0 {
            break;
        }
        ebr_lba = base + link;
    }
    Ok(())
}

pub fn resolve(spec: &str) -> Result<(Disk, Option<Partition>), Error> {
    let v = VolumeSpec::parse(spec).ok_or(Error::Kernel("a BIOS volume is hdN or hdN,M"))?;
    if v.disk >= disks() {
        return Err(Error::Missing("the disk of this entry"));
    }
    let disk = Disk::open(drive(v.disk))?;
    if v.partition == 0 {
        return Ok((disk, None));
    }
    let mut found = None;
    partitions(&disk, |p| {
        if p.number == v.partition {
            found = Some(p);
            return false;
        }
        true
    })?;
    match found {
        Some(p) => Ok((disk, Some(p))),
        None => Err(Error::Missing("the partition of this entry")),
    }
}

pub fn chain(disk: &Disk, partition: Option<Partition>) -> Result<(), Error> {
    let mut sector = [0u8; SECTOR];
    disk.read(partition.map_or(0, |p| p.lba), &mut sector)?;
    if !boot_signature(&sector) {
        return Err(Error::Kernel("the boot sector has no 55 AA signature"));
    }
    crate::println!(
        "hxboot: starting the boot sector of drive {:#x}{}",
        disk.drive,
        if partition.is_some() { ", partition" } else { "" }
    );
    let mut entry = partition.map_or([0u8; 16], |p| p.entry);
    entry[0] = 0x80;
    unsafe {
        core::ptr::copy_nonoverlapping(entry.as_ptr(), ENTRY_AT as *mut u8, 16);
        core::ptr::copy_nonoverlapping(sector.as_ptr(), BOOT_SECTOR_AT as *mut u8, SECTOR);
        hxboot_bios_chain(u32::from(disk.drive), ENTRY_AT as u32)
    }
}

fn add(cfg: &mut Config<'static>, name: core::fmt::Arguments, spec: VolumeSpec) -> bool {
    let Some(volume) = intern(format_args!("{spec}")) else {
        return false;
    };
    if cfg.has(volume, Kind::Chain, "") {
        return true;
    }
    let Some(name) = intern(name) else { return false };
    cfg.add(Entry {
        name,
        kind: Kind::Chain,
        volume: Some(volume),
        ..Entry::default()
    })
}

fn scan(cfg: &mut Config<'static>, index: usize, boot: u8) -> Result<bool, Error> {
    let disk = Disk::open(drive(index))?;
    let mut mbr = [0u8; SECTOR];
    disk.read(0, &mut mbr)?;
    let whole = VolumeSpec {
        disk: index,
        partition: 0,
    };
    if disk.drive != boot && has_code(&mbr) && !add(cfg, format_args!("Disk {whole}"), whole) {
        return Ok(false);
    }
    let mut ok = true;
    let mut sector = [0u8; SECTOR];
    partitions(&disk, |p| {
        if disk.read(p.lba, &mut sector).is_err() || !has_code(&sector) {
            return true;
        }
        let spec = VolumeSpec {
            disk: index,
            partition: p.number,
        };
        ok = match p.kind {
            0x07 if &sector[3..11] == b"NTFS    " => add(cfg, format_args!("Windows ({spec})"), spec),
            0x83 => add(cfg, format_args!("Linux ({spec})"), spec),
            _ => true,
        };
        ok
    })?;
    Ok(ok)
}

pub fn detect(cfg: &mut Config<'static>, boot: u8) {
    let before = cfg.count;
    for index in 0..disks() {
        match scan(cfg, index, boot) {
            Ok(true) => {}
            Ok(false) => {
                crate::println!("hxboot: autodetect: the menu is full");
                break;
            }
            Err(_) => continue,
        }
    }
    if cfg.count > before {
        let n = cfg.count - before;
        crate::println!(
            "hxboot: autodetect: {n} entr{} on {} disk(s)",
            if n == 1 { "y" } else { "ies" },
            disks()
        );
    }
}
