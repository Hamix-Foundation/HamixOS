use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use hxfs_volume::{BLOCK, Disk, DiskError, Identity, Kind, Owner, ROOT, Time, Volume};
use hxfuzz::Random;

const BLOCKS: usize = 512;
const SUPERBLOCKS: std::ops::Range<usize> = 1..9;
const CHECKSUM_AT: usize = 8;
const NOW: Time = Time { seconds: 7, nanos: 9 };

struct Memory {
    bytes: Vec<u8>,
    read: Arc<Mutex<BTreeSet<usize>>>,
}

impl Memory {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            read: Arc::default(),
        }
    }
}

impl Disk for Memory {
    fn blocks(&self) -> u64 {
        (self.bytes.len() / BLOCK) as u64
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        let at = usize::try_from(first).ok().and_then(|f| f.checked_mul(BLOCK));
        let range = at.and_then(|a| Some(a..a.checked_add(out.len())?));
        let found = range.and_then(|r| self.bytes.get(r)).ok_or(DiskError::OutOfRange)?;
        out.copy_from_slice(found);
        let first = first as usize;
        self.read.lock().unwrap().extend(first..first + out.len() / BLOCK);
        Ok(())
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        let at = usize::try_from(first).ok().and_then(|f| f.checked_mul(BLOCK));
        let range = at.and_then(|a| Some(a..a.checked_add(data.len())?));
        let found = range.and_then(|r| self.bytes.get_mut(r)).ok_or(DiskError::OutOfRange)?;
        found.copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        Ok(())
    }
}

const CRC: [u32; 256] = {
    let mut table = [0; 256];
    let mut byte = 0;
    while byte < 256 {
        let mut crc = byte as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0x82f6_3b78 & (crc & 1).wrapping_neg());
            bit += 1;
        }
        table[byte] = crc;
        byte += 1;
    }
    table
};

fn crc32c(data: &[u8]) -> u32 {
    !data
        .iter()
        .fold(!0u32, |crc, &byte| (crc >> 8) ^ CRC[usize::from(crc as u8 ^ byte)])
}

fn block(image: &[u8], index: usize) -> &[u8] {
    &image[index * BLOCK..(index + 1) * BLOCK]
}

fn seal(image: &mut [u8], index: usize) {
    let at = index * BLOCK;
    image[at + CHECKSUM_AT..at + CHECKSUM_AT + 4].fill(0);
    let sum = crc32c(block(image, index));
    image[at + CHECKSUM_AT..at + CHECKSUM_AT + 4].copy_from_slice(&sum.to_le_bytes());
}

fn replace(image: &mut [u8], index: usize, old: u32, new: u32) -> bool {
    let at = index * BLOCK;
    let found = block(image, index).windows(4).position(|w| w == old.to_le_bytes());
    if let Some(offset) = found {
        image[at + offset..at + offset + 4].copy_from_slice(&new.to_le_bytes());
    }
    found.is_some()
}

fn repair(image: &mut [u8], used: &[usize], changed: usize, old: u32) {
    let mut pending = vec![(changed, old)];
    let mut steps = 0;
    while let Some((index, old)) = pending.pop() {
        steps += 1;
        if SUPERBLOCKS.contains(&index) || steps > 64 {
            continue;
        }
        let new = crc32c(block(image, index));
        for &other in used.iter().filter(|&&other| other != index) {
            let before = crc32c(block(image, other));
            if replace(image, other, old, new) {
                match SUPERBLOCKS.contains(&other) {
                    true => seal(image, other),
                    false => pending.push((other, before)),
                }
            }
        }
    }
}

fn identity() -> Identity {
    Identity {
        uuid: [1; 16],
        hash_key: [2; 16],
        label: [0; 32],
    }
}

fn sample() -> Vec<u8> {
    let owner = Owner { uid: 0, gid: 0 };
    let mut volume = Volume::format(Memory::new(vec![0; BLOCKS * BLOCK]), identity(), NOW).unwrap();
    let directory = volume
        .create(ROOT, b"directory", Kind::Directory, 0o755, owner)
        .unwrap();
    for number in 0..150u32 {
        let name = format!("a-rather-long-file-name-{number}");
        let file = volume
            .create(directory, name.as_bytes(), Kind::File, 0o644, owner)
            .unwrap();
        volume.write(file, 0, name.as_bytes()).unwrap();
    }
    let big = volume.create(ROOT, b"big", Kind::File, 0o644, owner).unwrap();
    volume.write(big, 0, &vec![7; 9 * BLOCK]).unwrap();
    volume.write(big, 30 * BLOCK as u64, b"after a hole").unwrap();
    volume.symlink(ROOT, b"link", b"directory/target", owner).unwrap();
    volume.commit().unwrap();
    volume.into_disk().bytes
}

fn explore(disk: Memory) {
    let Ok(mut volume) = Volume::mount(disk) else {
        return;
    };
    let mut pending = vec![ROOT];
    let mut visited = 0;
    let mut data = vec![0; 3 * BLOCK];
    while let Some(directory) = pending.pop() {
        let mut cookie = 0;
        while let Ok(Some(entry)) = volume.entry(directory, cookie) {
            cookie = entry.next;
            visited += 1;
            if visited > 600 {
                break;
            }
            let Ok(id) = volume.lookup(directory, &entry.name) else {
                continue;
            };
            let Ok(inode) = volume.inode(id) else {
                continue;
            };
            let _ = volume.read(id, 0, &mut data);
            let _ = volume.read(id, inode.size.saturating_sub(5), &mut data);
            if inode.kind == Kind::Directory && visited < 600 {
                pending.push(id);
            }
        }
    }
    let owner = Owner { uid: 0, gid: 0 };
    if let Ok(file) = volume.create(ROOT, b"new", Kind::File, 0o600, owner) {
        let _ = volume.write(file, 0, &data);
        let _ = volume.truncate(file, 1);
    }
    let _ = volume.remove(ROOT, b"big");
    let _ = volume.rename(ROOT, b"directory", ROOT, b"moved");
    let _ = volume.commit();
}

#[test]
fn a_damaged_volume_with_valid_checksums_is_refused_without_panic() {
    let clean = sample();
    let disk = Memory::new(clean.clone());
    let read = disk.read.clone();
    explore(disk);
    let used: Vec<usize> = read
        .lock()
        .unwrap()
        .iter()
        .copied()
        .filter(|&i| i > 0 && block(&clean, i).iter().any(|&b| b != 0))
        .collect();
    hxfuzz::run("hxfs", &[b"a volume to damage"], |input| {
        let seed = input
            .iter()
            .fold(0x0100_0000_01b3_u64, |h, &b| h.wrapping_mul(31) ^ u64::from(b));
        let mut random = Random::new(seed);
        let mut image = clean.clone();
        for _ in 0..1 + random.below(3) {
            let index = used[random.below(used.len())];
            let old = crc32c(block(&image, index));
            let mut changed = hxfuzz::mutate(&mut random, &[block(&image, index)]);
            changed.resize(BLOCK, 0);
            image[index * BLOCK..(index + 1) * BLOCK].copy_from_slice(&changed);
            match SUPERBLOCKS.contains(&index) {
                true => seal(&mut image, index),
                false => repair(&mut image, &used, index, old),
            }
        }
        explore(Memory::new(image));
    });
}

#[test]
fn a_tree_deeper_than_the_format_allows_is_refused() {
    const ROOT_LEVEL_AT: usize = 68;
    let mut image = sample();
    for index in SUPERBLOCKS {
        if block(&image, index).iter().any(|&b| b != 0) {
            let at = index * BLOCK + ROOT_LEVEL_AT;
            image[at..at + 4].copy_from_slice(&255u32.to_le_bytes());
            seal(&mut image, index);
        }
    }
    assert!(Volume::mount(Memory::new(image)).is_err());
}

#[test]
fn a_bitmap_offering_the_superblocks_is_refused() {
    const BITMAPS: [usize; 2] = [11, 12];
    const SPARE: usize = 500;
    let mut image = sample();
    let referring: Vec<usize> = (1..11).collect();
    for index in BITMAPS {
        let old = crc32c(block(&image, index));
        let bytes = &mut image[index * BLOCK..(index + 1) * BLOCK];
        if bytes[0] & 2 == 0 || bytes[SPARE / 8] & 1 << (SPARE % 8) != 0 {
            continue;
        }
        bytes[0] &= !2;
        bytes[SPARE / 8] |= 1 << (SPARE % 8);
        repair(&mut image, &referring, index, old);
    }
    let mut volume = Volume::mount(Memory::new(image)).unwrap();
    let owner = Owner { uid: 0, gid: 0 };
    assert!(volume.create(ROOT, b"new", Kind::File, 0o600, owner).is_err());
}
