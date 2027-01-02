use std::collections::BTreeMap;

use hxfs_volume::{BLOCK, Disk, DiskError, FsError, Identity, Kind, Owner, ROOT, Time, Volume, partition, probe};

const NOW: Time = Time { seconds: 7, nanos: 9 };

#[derive(Clone)]
struct Memory {
    bytes: Vec<u8>,
    waiting: Vec<(u64, Vec<u8>)>,
    flushes: Vec<Vec<(u64, Vec<u8>)>>,
    recording: bool,
    reads: usize,
}

impl Memory {
    fn new(blocks: usize) -> Self {
        Self {
            bytes: vec![0; blocks * BLOCK],
            waiting: Vec::new(),
            flushes: Vec::new(),
            recording: false,
            reads: 0,
        }
    }

    fn put(&mut self, first: u64, data: &[u8]) {
        let at = first as usize * BLOCK;
        self.bytes[at..at + data.len()].copy_from_slice(data);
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
        self.reads += 1;
        Ok(())
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        assert!(first > 0 && (first as usize * BLOCK + data.len()) <= self.bytes.len());
        self.put(first, data);
        if self.recording {
            for (i, block) in data.chunks(BLOCK).enumerate() {
                self.waiting.push((first + i as u64, block.into()));
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        if self.recording {
            self.flushes.push(std::mem::take(&mut self.waiting));
        }
        Ok(())
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }
}

fn identity() -> Identity {
    let mut label = [0; 32];
    label[..4].copy_from_slice(b"test");
    Identity {
        uuid: [3; 16],
        hash_key: [5; 16],
        label,
    }
}

fn fresh(blocks: usize) -> Volume<Memory> {
    Volume::format(Memory::new(blocks), identity(), NOW).unwrap()
}

fn assert_clean(volume: &mut Volume<Memory>) {
    let report = volume.check().unwrap();
    assert!(report.is_clean(), "{report:?}");
}

fn contents(volume: &mut Volume<Memory>, id: u64) -> Vec<u8> {
    let size = volume.inode(id).unwrap().size as usize;
    let mut data = vec![0; size];
    assert_eq!(volume.read(id, 0, &mut data), Ok(size));
    data
}

fn listing(volume: &mut Volume<Memory>, dir: u64) -> Vec<(Vec<u8>, u64)> {
    let mut out = Vec::new();
    let mut cookie = 0;
    while let Some(entry) = volume.entry(dir, cookie).unwrap() {
        cookie = entry.next;
        out.push((entry.name, entry.node));
    }
    out.sort();
    out
}

fn tree(volume: &mut Volume<Memory>, dir: u64, path: &str, out: &mut BTreeMap<String, Vec<u8>>) {
    for (name, id) in listing(volume, dir) {
        let path = format!("{path}/{}", String::from_utf8(name).unwrap());
        match volume.inode(id).unwrap().kind {
            Kind::Directory => {
                out.insert(format!("{path}/"), Vec::new());
                tree(volume, id, &path, out);
            }
            _ => {
                let data = contents(volume, id);
                out.insert(path, data);
            }
        }
    }
}

fn snapshot(volume: &mut Volume<Memory>) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    tree(volume, ROOT, "", &mut out);
    out
}

fn file(volume: &mut Volume<Memory>, dir: u64, name: &str) -> u64 {
    volume
        .create(dir, name.as_bytes(), Kind::File, 0o644, Owner::default())
        .unwrap()
}

#[test]
fn files_survive_remounting() {
    let mut volume = fresh(2048);
    let dir = volume
        .create(ROOT, b"home", Kind::Directory, 0o755, Owner { uid: 5, gid: 6 })
        .unwrap();
    let small = file(&mut volume, dir, "small");
    volume.write(small, 0, b"hello").unwrap();
    let big = file(&mut volume, dir, "big");
    let data: Vec<u8> = (0..1_500_000u32).map(|i| ((i * 7) >> 3) as u8).collect();
    for (i, chunk) in data.chunks(768).enumerate() {
        volume.write(big, i as u64 * 768, chunk).unwrap();
    }
    volume.symlink(ROOT, b"link", b"home/small", Owner::default()).unwrap();
    volume.hard_link(ROOT, b"again", small).unwrap();
    assert_eq!(volume.hard_link(ROOT, b"dir", dir), Err(FsError::NotPermitted));
    volume.commit().unwrap();
    let mut volume = Volume::mount(volume.into_disk()).unwrap();
    assert_eq!(volume.identity().label_text(), "test");
    assert_eq!(volume.lookup(ROOT, b"home"), Ok(dir));
    assert_eq!(volume.inode(dir).unwrap().owner, Owner { uid: 5, gid: 6 });
    assert_eq!(contents(&mut volume, small), b"hello");
    assert_eq!(volume.inode(small).unwrap().links, 2);
    assert_eq!(contents(&mut volume, big), data);
    let link = volume.lookup(ROOT, b"link").unwrap();
    assert_eq!(contents(&mut volume, link), b"home/small");
    assert_clean(&mut volume);
}

#[test]
fn sparse_truncated_and_inline_files_keep_their_bytes() {
    let mut volume = fresh(1024);
    let id = file(&mut volume, ROOT, "f");
    volume.write(id, 0, b"head").unwrap();
    volume.commit().unwrap();
    volume.truncate(id, 9000).unwrap();
    volume.write(id, 200_000, b"tail").unwrap();
    volume.commit().unwrap();
    let data = contents(&mut volume, id);
    assert_eq!((&data[..5], &data[200_000..]), (&b"head\0"[..], &b"tail"[..]));
    assert_eq!(volume.inode(id).unwrap().blocks, 2);
    volume.truncate(id, 2).unwrap();
    volume.truncate(id, 6).unwrap();
    volume.commit().unwrap();
    assert_eq!(contents(&mut volume, id), b"he\0\0\0\0");
    assert_eq!(volume.inode(id).unwrap().blocks, 0);
    volume.truncate(id, 0).unwrap();
    assert_clean(&mut volume);
}

#[test]
fn directories_follow_posix_rules() {
    let mut volume = fresh(1024);
    let dir = |v: &mut Volume<Memory>, at, name: &[u8]| v.create(at, name, Kind::Directory, 0o755, Owner::default());
    let a = dir(&mut volume, ROOT, b"a").unwrap();
    let b = dir(&mut volume, a, b"b").unwrap();
    let c = dir(&mut volume, b, b"c").unwrap();
    assert_eq!(dir(&mut volume, ROOT, b"a"), Err(FsError::Exists));
    assert_eq!(volume.rename(ROOT, b"a", c, b"x"), Err(FsError::Invalid));
    assert_eq!(volume.remove(ROOT, b"a"), Err(FsError::NotEmpty));
    volume.rename(a, b"b", ROOT, b"moved").unwrap();
    assert_eq!(volume.parent(b), Ok(ROOT));
    assert_eq!(volume.inode(b).unwrap().links, 3);
    assert_eq!(volume.inode(a).unwrap().links, 2);
    let f = file(&mut volume, ROOT, "f");
    volume.write(f, 0, b"old").unwrap();
    let g = file(&mut volume, ROOT, "g");
    volume.write(g, 0, b"new").unwrap();
    volume.pin(f);
    volume.rename(ROOT, b"g", ROOT, b"f").unwrap();
    assert_eq!(volume.lookup(ROOT, b"f"), Ok(g));
    assert_eq!(contents(&mut volume, f), b"old");
    assert_clean(&mut volume);
    let mut crashed = Volume::mount(volume.into_disk()).unwrap();
    assert_eq!(crashed.inode(f), Err(FsError::NotFound));
    assert_eq!(
        crashed.create(ROOT, b"..", Kind::File, 0, Owner::default()),
        Err(FsError::Invalid)
    );
    assert_clean(&mut crashed);
}

#[test]
fn large_directories_list_every_name_once() {
    let mut volume = fresh(4096);
    for i in 0..3000 {
        file(&mut volume, ROOT, &format!("name-{i}"));
    }
    let names = listing(&mut volume, ROOT);
    assert_eq!(names.len(), 3000);
    assert!(names.windows(2).all(|w| w[0].0 != w[1].0));
    for i in (0..3000).filter(|i| i % 7 != 0) {
        volume.remove(ROOT, format!("name-{i}").as_bytes()).unwrap();
    }
    assert_eq!(listing(&mut volume, ROOT).len(), 429);
    assert_clean(&mut volume);
    let before = volume.usage().free;
    for i in (0..3000).filter(|i| i % 7 == 0) {
        volume.remove(ROOT, format!("name-{i}").as_bytes()).unwrap();
    }
    volume.commit().unwrap();
    assert!(volume.usage().free > before);
    assert_eq!(volume.usage().files, 1);
}

#[test]
fn a_full_volume_refuses_writes_but_still_deletes() {
    for blocks in [256, 700] {
        let mut volume = fresh(blocks);
        let empty = volume.usage().free;
        let mut made = 0;
        let error = 'fill: loop {
            let id = match volume.create(ROOT, format!("f{made}").as_bytes(), Kind::File, 0o600, Owner::default()) {
                Ok(id) => id,
                Err(e) => break e,
            };
            made += 1;
            for i in 0..5 {
                if let Err(e) = volume.write(id, i * 4096, &[made as u8; 4096]) {
                    break 'fill e;
                }
            }
        };
        assert_eq!(error, FsError::NoSpace);
        assert!(made > 5 && !volume.is_failed());
        assert_clean(&mut volume);
        for i in 0..made {
            volume.remove(ROOT, format!("f{i}").as_bytes()).unwrap();
        }
        volume.commit().unwrap();
        assert!(volume.usage().free + 4 >= empty);
        assert_clean(&mut volume);
    }
}

fn step(volume: &mut Volume<Memory>, random: &mut Random) {
    let name = format!("n{}", random.below(12));
    let other = format!("n{}", random.below(12));
    let dirs: Vec<u64> = std::iter::once(ROOT)
        .chain(listing(volume, ROOT).into_iter().map(|(_, id)| id))
        .filter(|&id| volume.inode(id).unwrap().kind == Kind::Directory)
        .collect();
    let mut pick = || dirs[random.below(dirs.len() as u64) as usize];
    let (dir, to) = (pick(), pick());
    let found = volume.lookup(dir, name.as_bytes()).ok();
    let result = match (random.below(12), found) {
        (0, _) if dir == ROOT => volume
            .create(dir, name.as_bytes(), Kind::Directory, 0o755, Owner::default())
            .map(drop),
        (1, _) => volume.remove(dir, name.as_bytes()),
        (2, _) if dir == to => volume.rename(dir, name.as_bytes(), to, other.as_bytes()),
        (3, Some(id)) => volume.truncate(id, random.below(40_000)),
        (4, Some(id)) => volume.hard_link(to, other.as_bytes(), id),
        (_, Some(id)) => {
            let data: Vec<u8> = (0..random.below(9000)).map(|i| (i ^ random.0) as u8).collect();
            volume.write(id, random.below(60_000), &data).map(drop)
        }
        (_, None) => volume
            .create(dir, name.as_bytes(), Kind::File, 0o644, Owner::default())
            .map(drop),
    };
    assert!(
        !matches!(result, Err(FsError::Corrupt | FsError::Disk(_) | FsError::ReadOnly)),
        "{result:?}"
    );
}

#[test]
fn random_operations_match_after_remounting() {
    for seed in 1..=12u64 {
        let mut random = Random(seed * 0x9e37_79b9);
        let mut volume = fresh(1500);
        for round in 0..12 {
            (0..60).for_each(|_| step(&mut volume, &mut random));
            let before = snapshot(&mut volume);
            assert_clean(&mut volume);
            volume = Volume::mount(volume.into_disk()).unwrap();
            assert_eq!(snapshot(&mut volume), before, "seed {seed} round {round}");
        }
    }
}

#[test]
fn a_crash_at_any_point_leaves_a_committed_state() {
    for seed in 1..=6u64 {
        let mut random = Random(seed * 0x51_7cc1);
        let mut disk = fresh(1500).into_disk();
        disk.recording = true;
        let base = disk.clone();
        let mut volume = Volume::mount(disk).unwrap();
        let mut states = BTreeMap::from([(volume.generation(), snapshot(&mut volume))]);
        for _ in 0..14 {
            (0..25).for_each(|_| step(&mut volume, &mut random));
            let state = snapshot(&mut volume);
            volume.commit().unwrap();
            states.insert(volume.generation(), state);
        }
        let flushes = volume.into_disk().flushes;
        for crash in 0..flushes.len() {
            let mut disk = base.clone();
            disk.recording = false;
            flushes[..crash]
                .iter()
                .flatten()
                .for_each(|(at, data)| disk.put(*at, data));
            for (at, data) in &flushes[crash] {
                match random.below(3) {
                    0 => disk.put(*at, data),
                    1 => disk.put(*at, &data[..512 * random.below(8) as usize]),
                    _ => {}
                }
            }
            let mut survivor = Volume::mount(disk).unwrap();
            let state = snapshot(&mut survivor);
            if let Some(expected) = states.get(&survivor.generation()) {
                assert_eq!(&state, expected, "seed {seed} crash {crash}");
            }
            assert_clean(&mut survivor);
            (0..10).for_each(|_| step(&mut survivor, &mut random));
            assert_clean(&mut survivor);
        }
    }
}

#[test]
fn metadata_heals_from_its_twin_and_bad_data_is_an_error() {
    let mut volume = fresh(1500);
    let id = file(&mut volume, ROOT, "f");
    volume.write(id, 0, &[0x5a; 20_000]).unwrap();
    for i in 0..200 {
        file(&mut volume, ROOT, &format!("g{i}"));
    }
    volume.commit().unwrap();
    let pristine = volume.into_disk();
    let mut healed = 0;
    let mut refused = 0;
    for block in 13..1500 {
        if pristine.bytes[block * BLOCK..][..BLOCK].iter().all(|&b| b == 0) {
            continue;
        }
        let mut disk = pristine.clone();
        disk.bytes[block * BLOCK + 100] ^= 0x10;
        let mut volume = Volume::mount(disk).unwrap();
        let report = volume.check().unwrap();
        healed += report.healed;
        assert_eq!(listing(&mut volume, ROOT).len(), 201);
        if !report.broken_blocks.is_empty() {
            assert_eq!(report.broken_blocks, [block as u64]);
            let mut out = vec![0; 20_000];
            assert_eq!(volume.read(id, 0, &mut out), Err(FsError::Disk(DiskError::Io)));
            refused += 1;
        }
    }
    assert!(healed > 4, "{healed}");
    assert_eq!(refused, 5);
}

#[test]
fn a_check_reads_whole_extents() {
    const DATA_BLOCKS: usize = 1024;
    let mut volume = fresh(3000);
    let id = file(&mut volume, ROOT, "f");
    volume.write(id, 0, &vec![0x5a; DATA_BLOCKS * BLOCK]).unwrap();
    volume.commit().unwrap();
    let mut volume = Volume::mount(volume.into_disk()).unwrap();
    let report = volume.check().unwrap();
    assert!(report.is_clean(), "{report:?}");
    assert_eq!(report.data_blocks, DATA_BLOCKS as u64);
    let reads = volume.into_disk().reads;
    assert!(reads < DATA_BLOCKS / 8, "{reads}");
}

#[test]
fn damaged_images_never_panic() {
    let mut volume = fresh(600);
    let mut random = Random(77);
    (0..300).for_each(|_| step(&mut volume, &mut random));
    volume.commit().unwrap();
    let pristine = volume.into_disk();
    for _ in 0..1500 {
        let mut disk = pristine.clone();
        for _ in 0..1 + random.below(40) {
            let at = random.below(disk.bytes.len() as u64) as usize;
            disk.bytes[at] = random.next() as u8;
        }
        if let Ok(mut volume) = Volume::mount(disk) {
            let _ = volume.check();
            let _ = volume.create(ROOT, b"new", Kind::File, 0o644, Owner::default());
            let _ = volume.commit();
        }
    }
}

#[test]
fn an_older_superblock_takes_over_when_the_newest_is_torn() {
    let mut volume = fresh(600);
    let id = file(&mut volume, ROOT, "kept");
    volume.write(id, 0, b"kept").unwrap();
    volume.commit().unwrap();
    let kept = volume.generation();
    volume.write(id, 0, b"lost").unwrap();
    volume.commit().unwrap();
    let mut disk = volume.into_disk();
    let slot = 1 + (kept + 1) as usize % 8;
    disk.bytes[slot * BLOCK..][..BLOCK].fill(0);
    let mut volume = Volume::mount(disk).unwrap();
    assert_eq!(volume.generation(), kept);
    assert_eq!(contents(&mut volume, id), b"kept");
    assert_clean(&mut volume);
}

#[test]
fn unknown_disks_are_refused() {
    assert_eq!(probe(&mut Memory::new(64)), Err(FsError::NotVolume));
    assert_eq!(probe(&mut Memory::new(2)), Err(FsError::NotVolume));
    assert!(matches!(
        Volume::format(Memory::new(64), identity(), NOW),
        Err(FsError::TooSmall)
    ));
    assert_eq!(partition::partitions(&mut Memory::new(64)), Ok(Vec::new()));
}

fn classic_table(entries: &[(u8, u32, u32)]) -> Memory {
    let mut disk = Memory::new(256);
    for (slot, &(kind, start, sectors)) in entries.iter().enumerate() {
        let at = 446 + slot * 16;
        disk.bytes[at + 4] = kind;
        disk.bytes[at + 8..at + 12].copy_from_slice(&start.to_le_bytes());
        disk.bytes[at + 12..at + 16].copy_from_slice(&sectors.to_le_bytes());
    }
    disk.bytes[510..512].copy_from_slice(&[0x55, 0xaa]);
    disk
}

#[test]
fn reads_a_classic_partition_table() {
    let mut disk = classic_table(&[(0xef, 64, 512), (0x7f, 576, 1024)]);
    let found = partition::partitions(&mut disk).unwrap();
    assert_eq!(
        found,
        [
            partition::Range { first: 8, blocks: 64 },
            partition::Range { first: 72, blocks: 128 }
        ]
    );
}

#[test]
fn ignores_classic_partitions_that_make_no_sense() {
    let mut disk = classic_table(&[
        (0, 64, 64),
        (0x7f, 65, 64),
        (0x7f, 64, 1 << 20),
        (0x7f, u32::MAX - 7, u32::MAX),
    ]);
    assert_eq!(partition::partitions(&mut disk), Ok(Vec::new()));
    let mut unsigned = classic_table(&[(0x7f, 64, 64)]);
    unsigned.bytes[510] = 0;
    assert_eq!(partition::partitions(&mut unsigned), Ok(Vec::new()));
}
