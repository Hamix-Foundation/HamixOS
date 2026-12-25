use crate::disk::{Disk, SECTOR};
use crate::error::Error;
use crate::memory;
use crate::platform::{PAGE, pages_for};

pub const FAT_TYPES: [u8; 7] = [0x01, 0x04, 0x06, 0x0b, 0x0c, 0x0e, 0xef];
const ATTR_LFN: u8 = 0x0f;
const ATTR_VOLUME: u8 = 0x08;
const ATTR_DIR: u8 = 0x10;
const NAME_MAX: usize = 255;
const FILE_MAX: u32 = 1 << 30;

fn u16_at(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

pub fn u32_at(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

pub struct Fat<'d> {
    disk: &'d Disk,
    pub start: u64,
    spc: u32,
    fat_lba: u64,
    root_lba: u64,
    root_sectors: u32,
    data_lba: u64,
    clusters: u32,
    pub fat32: bool,
    root_cluster: u32,
}

#[derive(Clone, Copy)]
struct Node {
    cluster: u32,
    size: u32,
    dir: bool,
}

pub struct Loaded {
    pub base: u64,
    pub len: usize,
    pub capacity: usize,
}

impl Loaded {
    pub fn bytes(&self) -> &'static [u8] {
        unsafe { core::slice::from_raw_parts(self.base as *const u8, self.len) }
    }

    pub fn free(self) {
        memory::free(self.base, self.capacity);
    }
}

struct Lfn {
    name: [u8; NAME_MAX],
    len: usize,
    valid: bool,
}

impl Lfn {
    fn add(&mut self, e: &[u8]) {
        let seq = (e[0] & 0x1f) as usize;
        if seq == 0 {
            self.valid = false;
            return;
        }
        if e[0] & 0x40 != 0 {
            self.name = [0; NAME_MAX];
            self.len = 0;
            self.valid = true;
        }
        let at = (seq - 1) * 13;
        for (i, off) in [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].into_iter().enumerate() {
            let unit = u16_at(e, off);
            if unit == 0 || unit == 0xffff || at + i >= NAME_MAX {
                continue;
            }
            self.name[at + i] = if unit < 0x80 { unit as u8 } else { b'?' };
            self.len = self.len.max(at + i + 1);
        }
    }

    fn matches(&self, want: &str) -> bool {
        self.valid && self.name[..self.len].eq_ignore_ascii_case(want.as_bytes())
    }
}

fn short_matches(e: &[u8], want: &str) -> bool {
    let base = e[..8].trim_ascii_end();
    let ext = e[8..11].trim_ascii_end();
    let want = want.as_bytes();
    if ext.is_empty() {
        return base.eq_ignore_ascii_case(want);
    }
    want.len() == base.len() + 1 + ext.len()
        && want[..base.len()].eq_ignore_ascii_case(base)
        && want[base.len()] == b'.'
        && want[base.len() + 1..].eq_ignore_ascii_case(ext)
}

impl<'d> Fat<'d> {
    pub fn mount(disk: &'d Disk) -> Result<Self, Error> {
        let mut mbr = [0u8; SECTOR];
        disk.read(0, &mut mbr)?;
        let mut start = None;
        if mbr[510..512] == [0x55, 0xaa] {
            let entries = (0..4).map(|i| &mbr[446 + 16 * i..462 + 16 * i]);
            let fat = |e: &&[u8]| FAT_TYPES.contains(&e[4]) && u32_at(e, 8) != 0;
            start = entries
                .clone()
                .filter(fat)
                .find(|e| e[0] == 0x80)
                .or_else(|| entries.clone().find(fat))
                .map(|e| u64::from(u32_at(e, 8)));
        }
        Self::mount_at(disk, start.unwrap_or(0))
    }

    pub fn mount_at(disk: &'d Disk, start: u64) -> Result<Self, Error> {
        let mut bpb = [0u8; SECTOR];
        disk.read(start, &mut bpb)?;
        if usize::from(u16_at(&bpb, 11)) != SECTOR || bpb[510..512] != [0x55, 0xaa] {
            return Err(Error::Missing("a FAT partition with 512-byte sectors on the boot disk"));
        }
        let spc = u32::from(bpb[13]);
        let reserved = u32::from(u16_at(&bpb, 14));
        let fats = u32::from(bpb[16]);
        let root_entries = u32::from(u16_at(&bpb, 17));
        let total = match u16_at(&bpb, 19) {
            0 => u32_at(&bpb, 32),
            t => u32::from(t),
        };
        let fat_size = match u16_at(&bpb, 22) {
            0 => u32_at(&bpb, 36),
            f => u32::from(f),
        };
        if spc == 0 || !spc.is_power_of_two() || fats == 0 || reserved == 0 || fat_size == 0 {
            return Err(Error::Kernel("the FAT boot sector is damaged"));
        }
        let root_sectors = (root_entries * 32).div_ceil(SECTOR as u32);
        let first_data = reserved + fats * fat_size + root_sectors;
        let clusters = total.saturating_sub(first_data) / spc;
        if clusters < 4085 {
            return Err(Error::Kernel("FAT12 is not supported"));
        }
        let fat32 = clusters >= 65525;
        Ok(Self {
            disk,
            start,
            spc,
            fat_lba: start + u64::from(reserved),
            root_lba: start + u64::from(reserved + fats * fat_size),
            root_sectors,
            data_lba: start + u64::from(first_data),
            clusters,
            fat32,
            root_cluster: if fat32 { u32_at(&bpb, 44) } else { 0 },
        })
    }

    fn cluster_lba(&self, c: u32) -> u64 {
        self.data_lba + u64::from(c - 2) * u64::from(self.spc)
    }

    fn next(&self, c: u32, cache: &mut (u64, [u8; SECTOR])) -> Result<Option<u32>, Error> {
        let width = if self.fat32 { 4 } else { 2 };
        let offset = c as usize * width;
        let lba = self.fat_lba + (offset / SECTOR) as u64;
        if cache.0 != lba {
            self.disk.read(lba, &mut cache.1)?;
            cache.0 = lba;
        }
        let at = offset % SECTOR;
        let (value, end) = if self.fat32 {
            (u32_at(&cache.1, at) & 0x0fff_ffff, 0x0fff_fff8)
        } else {
            (u32::from(u16_at(&cache.1, at)), 0xfff8)
        };
        if value >= end {
            return Ok(None);
        }
        if value < 2 || value >= self.clusters + 2 {
            return Err(Error::Kernel("broken FAT cluster chain"));
        }
        Ok(Some(value))
    }

    fn walk(&self, first: u32, mut f: impl FnMut(u64, u32) -> Result<bool, Error>) -> Result<(), Error> {
        let mut cache = (u64::MAX, [0u8; SECTOR]);
        let mut cluster = Some(first);
        let mut guard = 0;
        while let Some(c) = cluster {
            if c < 2 || c >= self.clusters + 2 || guard > self.clusters {
                return Err(Error::Kernel("broken FAT cluster chain"));
            }
            guard += 1;
            let mut run = 1;
            let mut next = self.next(c, &mut cache)?;
            while next == Some(c + run) {
                run += 1;
                next = self.next(c + run - 1, &mut cache)?;
            }
            if !f(self.cluster_lba(c), run * self.spc)? {
                return Ok(());
            }
            cluster = next;
        }
        Ok(())
    }

    fn scan_sectors(
        &self,
        lba: u64,
        count: u32,
        want: &str,
        lfn: &mut Lfn,
        found: &mut Option<Node>,
    ) -> Result<bool, Error> {
        let mut sector = [0u8; SECTOR];
        for s in 0..u64::from(count) {
            self.disk.read(lba + s, &mut sector)?;
            for e in sector.as_chunks::<32>().0 {
                match (e[0], e[11]) {
                    (0, _) => return Ok(false),
                    (0xe5, _) => lfn.valid = false,
                    (_, ATTR_LFN) => lfn.add(e),
                    (_, attr) if attr & ATTR_VOLUME != 0 => lfn.valid = false,
                    (_, attr) => {
                        if lfn.matches(want) || short_matches(e, want) {
                            let hi = if self.fat32 { u32::from(u16_at(e, 20)) << 16 } else { 0 };
                            *found = Some(Node {
                                cluster: hi | u32::from(u16_at(e, 26)),
                                size: u32_at(e, 28),
                                dir: attr & ATTR_DIR != 0,
                            });
                            return Ok(false);
                        }
                        lfn.valid = false;
                    }
                }
            }
        }
        Ok(true)
    }

    fn find(&self, dir: Option<Node>, want: &str) -> Result<Option<Node>, Error> {
        let mut lfn = Lfn {
            name: [0; NAME_MAX],
            len: 0,
            valid: false,
        };
        let mut found = None;
        match dir {
            None if !self.fat32 => {
                self.scan_sectors(self.root_lba, self.root_sectors, want, &mut lfn, &mut found)?;
            }
            _ => {
                let first = dir.map_or(self.root_cluster, |d| d.cluster);
                self.walk(first, |lba, count| {
                    self.scan_sectors(lba, count, want, &mut lfn, &mut found)
                })?;
            }
        }
        Ok(found)
    }

    pub fn read(&self, path: &str) -> Result<Loaded, Error> {
        let mut node = None;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            if node.is_some_and(|n: Node| !n.dir) {
                return Err(Error::Kernel("a path component is not a directory"));
            }
            match self.find(node, part)? {
                Some(n) if n.dir && n.cluster == 0 => node = None,
                Some(n) => node = Some(n),
                None => {
                    crate::println!("hxboot: cannot open {path}");
                    return Err(Error::Missing("the file"));
                }
            }
        }
        let Some(file) = node.filter(|n| !n.dir) else {
            return Err(Error::Kernel("not a file"));
        };
        if file.size > FILE_MAX {
            return Err(Error::Kernel("file larger than 1 GiB"));
        }
        let cluster_bytes = self.spc as usize * SECTOR;
        let len = file.size as usize;
        let capacity = pages_for(len.next_multiple_of(cluster_bytes).max(PAGE)) * PAGE;
        let base = memory::allocate_data(capacity, PAGE, None)?;
        if len != 0 {
            let out = unsafe { core::slice::from_raw_parts_mut(base as *mut u8, capacity) };
            let mut done = 0;
            self.walk(file.cluster, |lba, count| {
                let bytes = (count as usize * SECTOR).min(len.next_multiple_of(SECTOR) - done);
                self.disk.read(lba, &mut out[done..done + bytes])?;
                done += bytes;
                Ok(done < len)
            })?;
            if done < len {
                memory::free(base, capacity);
                return Err(Error::Kernel("file is shorter than its directory entry"));
            }
        }
        Ok(Loaded { base, len, capacity })
    }
}
