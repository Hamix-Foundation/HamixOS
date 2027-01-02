use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hxfs_volume::{BLOCK, Disk, DiskError, FsError, Identity, Kind, LABEL_BYTES, Owner, ROOT, Time, Volume};
use hxparts::{Kind as PartKind, Range, SECTOR, Scheme, Table};
use hxvault::{Keyhole, Lock, Locked, TYPICAL_COST};

use crate::cpio::{self, Record};
use crate::root;

const MIB: u64 = 1 << 20;
const PERMISSIONS: u32 = 0o7777;
const RUN_MIB: u64 = 1024;
const TEST_MIB: u64 = 64;
const RUN_LABEL: &str = "hamixos";
const TEST_LABEL: &str = "system-test";
const HOST_FILE: (&str, &[u8]) = ("from-host", b"written by the host\n");
const GUEST_FILES: [(&str, &[u8]); 2] = [
    ("from-guest", b"written by hamixos\n"),
    ("tree/renamed", b"written by the host\nand by hamixos\n"),
];
const LARGE_FILE: &str = "tree/large";

struct Image {
    file: File,
    start: u64,
    blocks: u64,
}

impl Image {
    fn open(path: &Path) -> Result<Self, String> {
        let named = |e| format!("{}: {e}", path.display());
        let file = OpenOptions::new().read(true).write(true).open(path).map_err(named)?;
        let blocks = file.metadata().map_err(named)?.len() / BLOCK as u64;
        Ok(Self { file, start: 0, blocks })
    }

    fn place(&self, first: u64, bytes: usize) -> Result<u64, DiskError> {
        first
            .checked_add((bytes / BLOCK) as u64)
            .filter(|&end| end <= self.blocks)
            .map(|_| self.start + first * BLOCK as u64)
            .ok_or(DiskError::OutOfRange)
    }

    fn create(path: &Path, bytes: u64) -> Result<Self, String> {
        let named = |e| format!("{}: {e}", path.display());
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(named)?;
        }
        File::create(path).and_then(|f| f.set_len(bytes)).map_err(named)?;
        Self::open(path)
    }
}

const NEIGHBOUR_START: u64 = 2048;
const NEIGHBOUR_SECTORS: u64 = 1 << 20;
const NEIGHBOUR_STEP: u64 = 512;

fn neighbour_sector(at: u64) -> Vec<u8> {
    at.to_le_bytes().repeat(SECTOR / size_of::<u64>())
}

pub fn with_neighbour(path: &Path, bytes: u64) -> Result<(), String> {
    let named = |e| format!("{}: {e:?}", path.display());
    let mut image = Image::create(path, bytes)?;
    let mut table = Table::empty(Scheme::Guid, &image, [7; 16]).map_err(named)?;
    let range = Range {
        start: NEIGHBOUR_START,
        sectors: NEIGHBOUR_SECTORS,
    };
    table.add(PartKind::Volume, range, [8; 16]).map_err(named)?;
    table.write(&mut image).map_err(named)?;
    for at in (range.start..range.end()).step_by(NEIGHBOUR_STEP as usize) {
        hxparts::write_sectors(&mut image, at, &neighbour_sector(at)).map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}

pub fn check_neighbour(path: &Path) -> Result<(), String> {
    let mut image = Image::open(path)?;
    let table = Table::read(&mut image).map_err(|e| format!("{e:?}"))?;
    let parts = table.ok_or("the partition table is gone")?.parts();
    let kinds: Vec<PartKind> = parts.iter().map(|part| part.kind).collect();
    if kinds != [PartKind::Volume, PartKind::Boot, PartKind::Swap, PartKind::Volume]
        || parts[0].range.start != NEIGHBOUR_START
    {
        return Err(format!("the disk holds {parts:?}"));
    }
    for at in (NEIGHBOUR_START..parts[0].range.end()).step_by(NEIGHBOUR_STEP as usize) {
        let mut sector = [0; SECTOR];
        hxparts::read_sectors(&mut image, at, &mut sector).map_err(|e| format!("{e:?}"))?;
        if sector[..] != neighbour_sector(at) {
            return Err(format!("sector {at} of the other partition has changed"));
        }
    }
    Ok(())
}

impl Disk for Image {
    fn blocks(&self) -> u64 {
        self.blocks
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        let at = self.place(first, out.len())?;
        self.file.read_exact_at(out, at).map_err(|_| DiskError::Io)
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        let at = self.place(first, data.len())?;
        self.file.write_all_at(data, at).map_err(|_| DiskError::Io)
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        self.file.sync_data().map_err(|_| DiskError::Io)
    }
}

fn failure(e: FsError) -> String {
    format!("hxfs volume: {e:?}")
}

fn now() -> Time {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    Time {
        seconds: since.as_secs() as i64,
        nanos: since.subsec_nanos(),
    }
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut out = [0; N];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut out))
        .map_err(|e| format!("/dev/urandom: {e}"))?;
    Ok(out)
}

pub type Uuid = [u8; 16];

pub fn new_uuid() -> Result<Uuid, String> {
    random()
}

pub struct System<'a> {
    pub uuid: Uuid,
    pub disk_password: Option<&'a str>,
    pub records: &'a [Record<'a>],
}

pub fn install(file: File, start: u64, bytes: u64, system: &System) -> Result<(), String> {
    let mut image = Image {
        file,
        start,
        blocks: bytes / BLOCK as u64,
    };
    let Some(password) = system.disk_password else {
        return fill(image, system);
    };
    let master = random()?;
    let lock = Lock::create(system.uuid, &master, password.as_bytes(), &random()?, TYPICAL_COST)
        .map_err(|e| format!("cannot lock the disk: {e:?}"))?;
    hxvault::write_lock(&mut image, Keyhole::Password, &lock)
        .map_err(|e| format!("cannot write the disk lock: {e:?}"))?;
    fill(Locked::new(image, &master), system)
}

fn fill(image: impl Disk, system: &System) -> Result<(), String> {
    let identity = identity(system.uuid, RUN_LABEL)?;
    let mut volume = Volume::format(image, identity, now()).map_err(failure)?;
    let mut placed = BTreeMap::new();
    for record in system.records {
        place(&mut volume, record, &mut placed).map_err(|e| format!("{}: {}", record.name, failure(e)))?;
    }
    volume.commit().map_err(failure)?;
    match volume.check().map_err(failure)?.is_clean() {
        true => Ok(()),
        false => Err("the new system volume is damaged".into()),
    }
}

fn place(volume: &mut Volume<impl Disk>, record: &Record, placed: &mut BTreeMap<u32, u64>) -> Result<(), FsError> {
    let (parents, name) = record.name.rsplit_once('/').unwrap_or(("", record.name));
    let dir = parents
        .split('/')
        .filter(|part| !part.is_empty())
        .try_fold(ROOT, |dir, part| volume.lookup(dir, part.as_bytes()))?;
    let name = name.as_bytes();
    let owner = Owner {
        uid: record.uid,
        gid: record.gid,
    };
    let mode = (record.mode & PERMISSIONS) as u16;
    match record.mode & !PERMISSIONS {
        cpio::DIRECTORY => volume.create(dir, name, Kind::Directory, mode, owner).map(drop),
        cpio::SYMLINK => volume.symlink(dir, name, record.data, owner).map(drop),
        _ => {
            let node = match placed.get(&record.inode) {
                Some(&node) => {
                    volume.hard_link(dir, name, node)?;
                    node
                }
                None => volume.create(dir, name, Kind::File, mode, owner)?,
            };
            placed.insert(record.inode, node);
            let mut written = 0;
            while written < record.data.len() {
                written += volume.write(node, written as u64, &record.data[written..])?;
            }
            Ok(())
        }
    }
}

fn identity(uuid: Uuid, name: &str) -> Result<Identity, String> {
    let mut label = [0; LABEL_BYTES];
    label
        .get_mut(..name.len())
        .ok_or("the label is longer than 32 bytes")?
        .copy_from_slice(name.as_bytes());
    Ok(Identity {
        uuid,
        hash_key: random()?,
        label,
    })
}

fn format(path: &Path, mebibytes: u64, name: &str) -> Result<Volume<Image>, String> {
    let identity = identity(random()?, name)?;
    let bytes = mebibytes.checked_mul(MIB).ok_or("the volume is too large")?;
    Volume::format(Image::create(path, bytes)?, identity, now()).map_err(failure)
}

fn check(path: &Path) -> Result<Volume<Image>, String> {
    let mut volume = Volume::mount(Image::open(path)?).map_err(failure)?;
    let report = volume.check().map_err(failure)?;
    println!(
        "{}: {:?}, generation {}, {} files, {} nodes, {} data blocks, {} healed",
        path.display(),
        volume.identity().label_text(),
        volume.generation(),
        report.files,
        report.nodes,
        report.data_blocks,
        report.healed
    );
    match report.is_clean() {
        true => Ok(volume),
        false => Err(format!("{} is damaged: {report:#?}", path.display())),
    }
}

pub fn for_run() -> Result<PathBuf, String> {
    let path = root().join("target/system/hxfs.img");
    if !path.exists() {
        format(&path, RUN_MIB, RUN_LABEL)?;
    }
    Ok(path)
}

pub fn for_test(path: &Path) -> Result<(), String> {
    let mut volume = format(path, TEST_MIB, TEST_LABEL)?;
    let (name, data) = HOST_FILE;
    volume
        .create(ROOT, name.as_bytes(), Kind::File, 0o644, Owner::default())
        .and_then(|id| volume.write(id, 0, data))
        .and_then(|_| volume.commit())
        .map_err(failure)
}

fn read(volume: &mut Volume<Image>, path: &str) -> Result<Vec<u8>, String> {
    let node = path
        .split('/')
        .try_fold(ROOT, |dir, name| volume.lookup(dir, name.as_bytes()));
    let named = |e| format!("{path} on the volume: {e:?}");
    let node = node.map_err(named)?;
    let mut data = vec![0; volume.inode(node).map_err(named)?.size as usize];
    volume.read(node, 0, &mut data).map_err(named)?;
    Ok(data)
}

pub fn verify_test(path: &Path, large: &[u8]) -> Result<(), String> {
    let mut volume = check(path)?;
    let expected = GUEST_FILES.into_iter().chain([(LARGE_FILE, large)]);
    for (name, data) in expected {
        if read(&mut volume, name)? != data {
            return Err(format!("{name} on the volume differs from what the guest wrote"));
        }
    }
    Ok(())
}

pub fn command(args: &[String]) -> Result<(), String> {
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["create", path, mebibytes, label @ ..] if label.len() <= 1 => {
            if Path::new(path).exists() {
                return Err(format!("{path} already exists"));
            }
            let mebibytes = mebibytes.parse().map_err(|_| "the size must be a number of MiB")?;
            format(Path::new(path), mebibytes, label.first().unwrap_or(&RUN_LABEL)).map(drop)
        }
        ["check", path] => check(Path::new(path)).map(drop),
        _ => Err("volume: -- create <file> <MiB> [label] | -- check <file>".into()),
    }
}
