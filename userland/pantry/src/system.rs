use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, chown, lchown, symlink};
use std::path::{Path, PathBuf};

use hxpantry::cpio::{self, CpioError, Entry, Kind};
use hxpantry::release::{self, Release};
use hxpantry::{Package, compare_versions};
use hxposix::Errno;
use hxposix::bootslot::{self, Part};

use crate::etc;
use crate::ops::{self, OpError};
use crate::repo::Loaded;

const RELEASE: &str = "/usr/release";
const VERSIONS: &str = "/system";
const UNFINISHED: &str = ".new";
const BOOT: &str = "boot";
const MENU: &str = "boot/menu";
const KERNEL: &str = "boot/microhx";
const INITRD: &str = "boot/initrd";
const ARCHIVED_RELEASE: &str = "usr/release";

#[derive(Debug)]
pub enum SystemError {
    NotInstalled,
    Chosen,
    RestartFirst(String),
    Nothing,
    Damaged(CpioError),
    Incomplete(&'static str),
    TooLarge(&'static str),
    Menu,
    Boot(Errno),
    Io(PathBuf, io::Error),
    Operation(OpError),
}

impl fmt::Display for SystemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotInstalled => write!(
                f,
                "only an installed system can update itself, this one was started live"
            ),
            Self::Chosen => write!(
                f,
                "this system was built with chosen software and the update brings all of it; \
                 run `pantry system upgrade --all-software` to agree"
            ),
            Self::RestartFirst(version) => write!(f, "HamixOS {version} waits for a restart, restart first"),
            Self::Nothing => write!(f, "there is no other system to return to"),
            Self::Damaged(e) => write!(f, "damaged system archive ({e:?})"),
            Self::Incomplete(what) => write!(f, "the system archive has no {what}"),
            Self::TooLarge(what) => write!(
                f,
                "{what} of the new system does not fit into the boot partition, write a new image instead"
            ),
            Self::Menu => write!(f, "the boot menu of this system cannot be read"),
            Self::Boot(e) => write!(f, "boot slots: {e}"),
            Self::Io(path, e) => write!(f, "{}: {e}", path.display()),
            Self::Operation(e) => write!(f, "{e}"),
        }
    }
}

impl From<Errno> for SystemError {
    fn from(e: Errno) -> Self {
        Self::Boot(e)
    }
}

impl From<OpError> for SystemError {
    fn from(e: OpError) -> Self {
        Self::Operation(e)
    }
}

type Result<T> = std::result::Result<T, SystemError>;

fn at(path: &Path) -> impl FnOnce(io::Error) -> SystemError + '_ {
    move |e| SystemError::Io(path.to_path_buf(), e)
}

pub fn running() -> Result<Release> {
    let text = fs::read_to_string(RELEASE).map_err(|_| SystemError::NotInstalled)?;
    Release::parse(&text).ok_or(SystemError::NotInstalled)
}

pub fn offered<'a>(loaded: &'a [Loaded], running: &Release) -> Option<(&'a Loaded, &'a Package)> {
    loaded
        .iter()
        .find_map(|l| Some((l, l.system.as_ref()?.find(&running.package)?)))
        .filter(|(_, p)| compare_versions(&p.version, &running.version).is_gt())
}

fn active_menu() -> Result<String> {
    let capacity = usize::try_from(bootslot::capacity(Part::Menu)?).map_err(|_| SystemError::Menu)?;
    let mut menu = vec![0; capacity];
    bootslot::read_active(Part::Menu, &mut menu)?;
    String::from_utf8(menu).map_err(|_| SystemError::Menu)
}

pub fn next_version() -> Result<String> {
    let menu = active_menu()?;
    release::version_of(&menu).map(str::to_string).ok_or(SystemError::Menu)
}

struct Archive<'a> {
    entries: Vec<Entry<'a>>,
}

impl<'a> Archive<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self> {
        let entries: std::result::Result<Vec<Entry>, CpioError> = cpio::entries(bytes).collect();
        let entries = entries.map_err(SystemError::Damaged)?;
        let mut directories = BTreeSet::new();
        let mut paths = BTreeSet::new();
        for entry in &entries {
            let parent = entry.path.rsplit_once('/').map(|(parent, _)| parent);
            if !paths.insert(entry.path) || parent.is_some_and(|parent| !directories.contains(parent)) {
                return Err(SystemError::Damaged(CpioError::Name));
            }
            if entry.kind == Kind::Directory {
                directories.insert(entry.path);
            }
        }
        Ok(Self { entries })
    }

    fn file(&self, path: &'static str) -> Result<&'a [u8]> {
        self.entries
            .iter()
            .find(|entry| entry.path == path && entry.kind == Kind::File)
            .map(|entry| entry.data)
            .ok_or(SystemError::Incomplete(path))
    }

    fn base(&self) -> impl Iterator<Item = &Entry<'a>> {
        self.entries
            .iter()
            .filter(|entry| entry.path.split('/').next() != Some(BOOT))
    }
}

fn place(root: &Path, entry: &Entry, links: &mut BTreeMap<u32, PathBuf>) -> io::Result<()> {
    let path = root.join(entry.path);
    let owner = (Some(entry.uid), Some(entry.gid));
    match entry.kind {
        Kind::Symlink => {
            let target = std::str::from_utf8(entry.data).map_err(|_| io::ErrorKind::InvalidData)?;
            symlink(target, &path)?;
            return lchown(&path, owner.0, owner.1);
        }
        Kind::Directory => fs::create_dir(&path)?,
        Kind::File => match links.get(&entry.inode) {
            Some(first) => {
                fs::hard_link(first, &path)?;
                if entry.data.is_empty() {
                    return Ok(());
                }
                fs::write(&path, entry.data)?;
            }
            None => {
                fs::write(&path, entry.data)?;
                links.insert(entry.inode, path.clone());
            }
        },
    }
    chown(&path, owner.0, owner.1)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(entry.mode))
}

fn unpack(archive: &Archive, version: &str) -> Result<PathBuf> {
    let finished = Path::new(VERSIONS).join(version);
    let unfinished = Path::new(VERSIONS).join(format!("{version}{UNFINISHED}"));
    fs::create_dir(&unfinished).map_err(at(&unfinished))?;
    let mut links = BTreeMap::new();
    for entry in archive.base() {
        place(&unfinished, entry, &mut links).map_err(at(&unfinished.join(entry.path)))?;
    }
    fs::rename(&unfinished, &finished).map_err(at(&finished))?;
    Ok(finished)
}

fn forget_other_versions(kept: &str) -> Result<()> {
    let versions = Path::new(VERSIONS);
    for entry in fs::read_dir(versions).map_err(at(versions))? {
        let entry = entry.map_err(at(versions))?;
        if entry.file_name() != kept {
            fs::remove_dir_all(entry.path()).map_err(at(&entry.path()))?;
        }
    }
    Ok(())
}

fn check_fits(archive: &Archive) -> Result<()> {
    for (part, path) in [(Part::Kernel, KERNEL), (Part::Initrd, INITRD)] {
        if archive.file(path)?.len() as u64 > bootslot::capacity(part)? {
            return Err(SystemError::TooLarge(path));
        }
    }
    Ok(())
}

pub fn upgrade(loaded: &Loaded, package: &Package, running: &Release, accepts_all: bool) -> Result<Vec<PathBuf>> {
    if !running.is_whole && !accepts_all {
        return Err(SystemError::Chosen);
    }
    let menu = active_menu()?;
    let next = release::version_of(&menu).ok_or(SystemError::Menu)?;
    if next != running.version {
        return Err(SystemError::RestartFirst(next.to_string()));
    }
    let bytes = ops::download(loaded, package)?;
    let archive = Archive::parse(&bytes)?;
    let text = std::str::from_utf8(archive.file(ARCHIVED_RELEASE)?).ok();
    let described = text.and_then(Release::parse).filter(|release| {
        release.version == package.version && release.package == running.package && release.arch == running.arch
    });
    described.ok_or(SystemError::Incomplete("matching description"))?;
    check_fits(&archive)?;
    let spare = match bootslot::active()? {
        'a' => 'b',
        _ => 'a',
    };
    let template = std::str::from_utf8(archive.file(MENU)?).map_err(|_| SystemError::Menu)?;
    let new_menu = release::next_menu(template, &menu, spare).ok_or(SystemError::Menu)?;

    bootslot::write_spare(Part::Menu, &[])?;
    forget_other_versions(&running.version)?;
    let new = unpack(&archive, &package.version)?;
    bootslot::write_spare(Part::Kernel, archive.file(KERNEL)?)?;
    bootslot::write_spare(Part::Initrd, archive.file(INITRD)?)?;
    bootslot::write_spare(Part::Menu, new_menu.as_bytes())?;
    let old = Path::new(VERSIONS).join(&running.version);
    let kept = etc::merge(&old.join("etc"), &new.join("etc")).map_err(at(Path::new("/etc")))?;
    hxposix::system::sync();
    bootslot::switch()?;
    Ok(kept)
}

pub fn rollback() -> Result<String> {
    running()?;
    bootslot::switch().map_err(|e| match e {
        hxposix::EINVAL => SystemError::Nothing,
        e => SystemError::Boot(e),
    })?;
    next_version()
}
