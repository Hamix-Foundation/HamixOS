use hxfs_volume::{BLOCK, Disk, DiskError};
use hxparts::{ALIGNMENT, Kind, PartError, Range, Scheme, Table, read_sectors, write_sectors};

const MEBIBYTES: usize = 64;

#[derive(Clone)]
struct Memory(Vec<u8>);

impl Memory {
    fn new() -> Self {
        Self(vec![0; MEBIBYTES << 20])
    }

    fn place(&self, first: u64, bytes: usize) -> Result<core::ops::Range<usize>, DiskError> {
        let at = first as usize * BLOCK;
        (at + bytes <= self.0.len())
            .then_some(at..at + bytes)
            .ok_or(DiskError::OutOfRange)
    }
}

impl Disk for Memory {
    fn blocks(&self) -> u64 {
        (self.0.len() / BLOCK) as u64
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        let place = self.place(first, out.len())?;
        out.copy_from_slice(&self.0[place]);
        Ok(())
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        let place = self.place(first, data.len())?;
        self.0[place].copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        Ok(())
    }
}

const fn mebibytes(start: u64, length: u64) -> Range {
    Range {
        start: start * ALIGNMENT,
        sectors: length * ALIGNMENT,
    }
}

fn labelled(scheme: Scheme) -> (Memory, Table) {
    let disk = Memory::new();
    let table = Table::empty(scheme, &disk, [7; 16]).unwrap();
    (disk, table)
}

#[test]
fn an_empty_disk_has_no_table() {
    assert!(Table::read(&mut Memory::new()).unwrap().is_none());
}

#[test]
fn both_schemes_keep_their_parts() {
    for scheme in [Scheme::Classic, Scheme::Guid] {
        let (mut disk, mut table) = labelled(scheme);
        table.add(Kind::Boot, mebibytes(1, 8), [1; 16]).unwrap();
        table.add(Kind::Volume, mebibytes(16, 32), [2; 16]).unwrap();
        table.write(&mut disk).unwrap();
        let read = Table::read(&mut disk).unwrap().unwrap();
        assert_eq!(read.scheme(), scheme);
        assert_eq!(read.parts(), table.parts());
        let found: Vec<_> = read.parts().iter().map(|part| (part.kind, part.range)).collect();
        assert_eq!(
            found,
            [(Kind::Boot, mebibytes(1, 8)), (Kind::Volume, mebibytes(16, 32))]
        );
        assert_eq!(read.free()[0], mebibytes(9, 7));
        assert_eq!(read.free().len(), 2);
    }
}

#[test]
fn a_removed_part_becomes_free_space() {
    for scheme in [Scheme::Classic, Scheme::Guid] {
        let (_, mut table) = labelled(scheme);
        let whole = table.free();
        let number = table.add(Kind::Swap, mebibytes(4, 4), [1; 16]).unwrap();
        assert_eq!(table.free().len(), 2);
        table.remove(number).unwrap();
        assert_eq!(table.free(), whole);
        assert_eq!(table.remove(number), Err(PartError::NotFound));
    }
}

#[test]
fn parts_never_overlap_or_leave_the_disk() {
    for scheme in [Scheme::Classic, Scheme::Guid] {
        let (_, mut table) = labelled(scheme);
        table.add(Kind::Volume, mebibytes(8, 8), [1; 16]).unwrap();
        for range in [
            mebibytes(0, 4),
            mebibytes(4, 5),
            mebibytes(10, 1),
            mebibytes(15, 4),
            mebibytes(60, 5),
            mebibytes(4, 0),
        ] {
            assert_eq!(
                table.add(Kind::Boot, range, [2; 16]),
                Err(PartError::Occupied),
                "{range:?}"
            );
        }
    }
}

#[test]
fn a_classic_table_holds_four_parts() {
    let (_, mut table) = labelled(Scheme::Classic);
    for index in 0..4 {
        table.add(Kind::Volume, mebibytes(1 + index, 1), [0; 16]).unwrap();
    }
    assert_eq!(table.add(Kind::Swap, mebibytes(9, 1), [0; 16]), Err(PartError::Full));
}

#[test]
fn a_damaged_guid_table_is_refused() {
    let (mut disk, table) = labelled(Scheme::Guid);
    table.write(&mut disk).unwrap();
    disk.0[2 * 512 + 3] ^= 1;
    assert_eq!(Table::read(&mut disk).unwrap_err(), PartError::Damaged);
}

#[test]
fn boot_code_leaves_the_table_alone() {
    let (mut disk, mut table) = labelled(Scheme::Classic);
    table.add(Kind::Boot, mebibytes(1, 8), [1; 16]).unwrap();
    table.set_boot_code(&[0x90; 440]).unwrap();
    assert_eq!(table.set_boot_code(&[0x90; 441]), Err(PartError::TooLarge));
    table.write(&mut disk).unwrap();
    assert_eq!(Table::read(&mut disk).unwrap().unwrap().parts(), table.parts());
}

#[test]
fn single_sectors_keep_their_neighbours() {
    let mut disk = Memory::new();
    write_sectors(&mut disk, 0, &[1; 4096]).unwrap();
    write_sectors(&mut disk, 3, &[2; 512]).unwrap();
    let mut out = [0; 1536];
    read_sectors(&mut disk, 2, &mut out).unwrap();
    assert!(out[..512].iter().all(|&b| b == 1) && out[512..1024].iter().all(|&b| b == 2));
    assert!(out[1024..].iter().all(|&b| b == 1));
}

#[test]
fn a_known_tool_accepts_the_tables() {
    for scheme in [Scheme::Classic, Scheme::Guid] {
        let (mut disk, mut table) = labelled(scheme);
        table.add(Kind::Boot, mebibytes(1, 8), [1; 16]).unwrap();
        table.add(Kind::Volume, mebibytes(16, 32), [2; 16]).unwrap();
        table.write(&mut disk).unwrap();
        let path = std::env::temp_dir().join(format!("hxparts-{}-{scheme:?}.img", std::process::id()));
        std::fs::write(&path, &disk.0).unwrap();
        let checked = std::process::Command::new("sfdisk").arg("--verify").arg(&path).output();
        std::fs::remove_file(&path).unwrap();
        if let Ok(output) = checked {
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        }
    }
}

#[test]
fn a_sketch_changes_like_its_table() {
    for scheme in [Scheme::Classic, Scheme::Guid] {
        let (_, mut table) = labelled(scheme);
        let mut sketch = table.sketch();
        for range in [mebibytes(2, 4), mebibytes(10, 3), mebibytes(6, 2)] {
            let numbers = (table.add(Kind::Volume, range, [1; 16]), sketch.add(Kind::Volume, range));
            assert_eq!(numbers.0, numbers.1);
        }
        assert_eq!(table.remove(2), sketch.remove(2));
        assert_eq!(table.sketch(), sketch);
        assert_eq!(table.free(), sketch.free());
    }
}
