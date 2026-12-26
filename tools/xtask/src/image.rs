use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use crate::cpio::{self, Record};
use crate::volume;

pub const MIB: u64 = 1 << 20;
const SECTOR: u64 = 512;
const PARTITION_TABLE_AT: usize = 446;
const PARTITION_ENTRY_BYTES: usize = 16;
const MBR_SIGNATURE: [u8; 2] = [0x55, 0xaa];
const ACTIVE: u8 = 0x80;
const FAR_CHS: [u8; 3] = [0xfe, 0xff, 0xff];
const KIND_EFI: u8 = 0xef;
const KIND_HXFS: u8 = 0x7f;
const FIRST_PARTITION: u64 = 16 * MIB;
pub const VOLUME_MIB_LEAST: u64 = 64;

pub struct Firmware {
    pub offset: u64,
    pub bytes: Vec<u8>,
}

pub struct Layout<'a> {
    pub firmware: Option<Firmware>,
    pub boot: &'a Path,
    pub total: u64,
}

fn failure(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

fn partition(kind: u8, active: bool, start: u64, bytes: u64) -> Result<[u8; PARTITION_ENTRY_BYTES], String> {
    let sectors = |bytes: u64| u32::try_from(bytes / SECTOR).map_err(|_| "the image is larger than 2 TiB".to_string());
    let mut entry = [0; PARTITION_ENTRY_BYTES];
    entry[0] = if active { ACTIVE } else { 0 };
    entry[1..4].copy_from_slice(&FAR_CHS);
    entry[4] = kind;
    entry[5..8].copy_from_slice(&FAR_CHS);
    entry[8..12].copy_from_slice(&sectors(start)?.to_le_bytes());
    entry[12..].copy_from_slice(&sectors(bytes)?.to_le_bytes());
    Ok(entry)
}

fn master_record(partitions: &[[u8; PARTITION_ENTRY_BYTES]]) -> [u8; SECTOR as usize] {
    let mut record = [0; SECTOR as usize];
    for (slot, entry) in partitions.iter().enumerate() {
        let at = PARTITION_TABLE_AT + slot * PARTITION_ENTRY_BYTES;
        record[at..at + PARTITION_ENTRY_BYTES].copy_from_slice(entry);
    }
    record[SECTOR as usize - MBR_SIGNATURE.len()..].copy_from_slice(&MBR_SIGNATURE);
    record
}

pub fn write(out: &Path, layout: Layout, system: &volume::System) -> Result<(), String> {
    let boot_bytes = std::fs::metadata(layout.boot).map_err(failure(layout.boot))?.len();
    let volume_at = (FIRST_PARTITION + boot_bytes).next_multiple_of(MIB);
    let volume_bytes = (layout.total / MIB * MIB)
        .checked_sub(volume_at)
        .filter(|&bytes| bytes >= VOLUME_MIB_LEAST * MIB)
        .ok_or_else(|| {
            let least = volume_at / MIB + VOLUME_MIB_LEAST;
            format!("the image must be at least {least} MiB")
        })?;
    if let Some(firmware) = &layout.firmware
        && firmware.offset + firmware.bytes.len() as u64 > FIRST_PARTITION
    {
        return Err("the board firmware does not fit before the first partition".into());
    }
    let mut image = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(out)
        .map_err(failure(out))?;
    image.set_len(volume_at + volume_bytes).map_err(failure(out))?;
    let table = master_record(&[
        partition(KIND_EFI, true, FIRST_PARTITION, boot_bytes)?,
        partition(KIND_HXFS, false, volume_at, volume_bytes)?,
    ]);
    image.write_all(&table).map_err(failure(out))?;
    if let Some(firmware) = &layout.firmware {
        image.seek(SeekFrom::Start(firmware.offset)).map_err(failure(out))?;
        image.write_all(&firmware.bytes).map_err(failure(out))?;
    }
    image.seek(SeekFrom::Start(FIRST_PARTITION)).map_err(failure(out))?;
    let mut boot = File::open(layout.boot).map_err(failure(layout.boot))?;
    std::io::copy(&mut boot, &mut image).map_err(failure(out))?;
    volume::install(image, volume_at, volume_bytes, system)
}

pub struct Selection<'a> {
    pub is_wanted: &'a dyn Fn(&str) -> bool,
    pub replaced: BTreeMap<&'a str, Vec<u8>>,
}

impl Selection<'_> {
    pub fn apply<'r>(&'r self, records: &[Record<'r>]) -> Vec<Record<'r>> {
        records
            .iter()
            .filter(|record| (self.is_wanted)(record.name))
            .map(|record| Record {
                data: self.replaced.get(record.name).map_or(record.data, Vec::as_slice),
                ..*record
            })
            .collect()
    }
}

pub fn boot_archive(records: &[Record], cmdline: &str) -> Result<Vec<u8>, String> {
    let needed = boot_programs(cmdline);
    let chosen: Vec<Record> = records
        .iter()
        .filter(|record| needed.contains(&record.name) || BOOT_FILES.contains(&record.name))
        .copied()
        .collect();
    if let Some(missing) = needed
        .iter()
        .find(|name| !chosen.iter().any(|record| record.name == **name))
    {
        return Err(format!("{missing} is not in the system, but the system starts it"));
    }
    cpio::rebuild(&chosen)
}

const ROOT_TASK: &str = "hxroot";
const PROGRAM_DIRECTORY: &str = "bin";
const BOOT_FILES: [&str; 3] = [PROGRAM_DIRECTORY, "etc", "etc/hxinit.conf"];

fn boot_programs(cmdline: &str) -> Vec<&str> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '/';
    let mut programs = vec![ROOT_TASK];
    programs.extend(
        cmdline
            .split([',', '=', ' '])
            .filter(|word| word.starts_with("bin/"))
            .map(|word| word.split_once(|c| !is_name(c)).map_or(word, |(name, _)| name)),
    );
    programs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_program_started_at_boot() {
        let programs = boot_programs(crate::userland::SYSTEM_CMDLINE);
        for expected in [
            "hxroot",
            "bin/hxdev",
            "bin/hxcon",
            "bin/hxvfs",
            "bin/hxproc",
            "bin/hxinit",
        ] {
            assert!(programs.contains(&expected), "{expected} in {programs:?}");
        }
    }

    #[test]
    fn describes_both_partitions() {
        let table = master_record(&[
            partition(KIND_EFI, true, FIRST_PARTITION, 64 * MIB).unwrap(),
            partition(KIND_HXFS, false, 80 * MIB, 128 * MIB).unwrap(),
        ]);
        let word = |at: usize| u32::from_le_bytes(table[at..at + 4].try_into().unwrap());
        assert_eq!(table[510..], MBR_SIGNATURE);
        assert_eq!((table[446], table[450]), (ACTIVE, KIND_EFI));
        assert_eq!((word(454), word(458)), (32768, 131072));
        assert_eq!((table[462], table[466]), (0, KIND_HXFS));
        assert_eq!((word(470), word(474)), (163840, 262144));
    }
}
