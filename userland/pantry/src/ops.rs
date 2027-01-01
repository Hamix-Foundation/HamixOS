use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use hxpantry::tar::{self, Kind, TarError};
use hxpantry::{Package, compare_versions};

use crate::fetch;
use crate::http::HttpError;
use crate::repo::{self, Loaded};
use crate::store::{self, Installed, StoreError};

const ROOT: &str = "/";
const ARCHIVE_LIMIT: u64 = 1024 * 1024 * 1024;
const NEW_SUFFIX: &str = ".pantry-new";

#[derive(Debug)]
pub enum OpError {
    Unknown(String),
    NotInstalled(String),
    Needed(String, String),
    Download(String, HttpError),
    Size(String, u64, u64),
    Digest(String),
    Archive(String, TarError),
    Outside(String, String),
    Conflict(String, String, Option<String>),
    Io(PathBuf, io::Error),
    Store(StoreError),
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(name) => write!(f, "no package named {name}"),
            Self::NotInstalled(name) => write!(f, "{name} is not installed"),
            Self::Needed(name, by) => write!(f, "{name} is needed by {by}"),
            Self::Download(name, e) => write!(f, "{name}: {e}"),
            Self::Size(name, want, got) => write!(f, "{name}: expected {want} bytes, got {got}"),
            Self::Digest(name) => write!(f, "{name}: the archive does not match the signed index"),
            Self::Archive(name, e) => write!(f, "{name}: damaged archive ({e:?})"),
            Self::Outside(name, path) => write!(f, "{name}: refuses to install {path:?} outside /usr/local"),
            Self::Conflict(name, path, Some(owner)) => write!(f, "{name}: /{path} already belongs to {owner}"),
            Self::Conflict(name, path, None) => write!(f, "{name}: /{path} already exists"),
            Self::Io(path, e) => write!(f, "{}: {e}", path.display()),
            Self::Store(e) => write!(f, "{e}"),
        }
    }
}

impl From<StoreError> for OpError {
    fn from(e: StoreError) -> Self {
        Self::Store(e)
    }
}

fn target(path: &str) -> PathBuf {
    Path::new(ROOT).join(path)
}

pub fn plan<'a>(
    loaded: &'a [Loaded],
    wanted: &[String],
    installed: &[Installed],
) -> Result<Vec<(&'a Loaded, &'a Package)>, OpError> {
    let mut order: Vec<(&Loaded, &Package)> = Vec::new();
    let mut visiting = BTreeSet::new();
    fn visit<'a>(
        loaded: &'a [Loaded],
        name: &str,
        installed: &[Installed],
        visiting: &mut BTreeSet<String>,
        order: &mut Vec<(&'a Loaded, &'a Package)>,
    ) -> Result<(), OpError> {
        if order.iter().any(|(_, p)| p.name == name) || !visiting.insert(name.to_string()) {
            return Ok(());
        }
        let current = installed.iter().find(|i| i.name == name);
        let origin = current.map(|i| i.repository.as_str());
        let Some((repository, package)) = repo::find(loaded, name, origin) else {
            return match current {
                Some(_) => Ok(()),
                None => Err(OpError::Unknown(name.to_string())),
            };
        };
        for dependency in &package.depends {
            visit(loaded, dependency, installed, visiting, order)?;
        }
        let stale = current.is_none_or(|i| compare_versions(&package.version, &i.version).is_gt());
        if stale {
            order.push((repository, package));
        }
        Ok(())
    }
    for name in wanted {
        visit(loaded, name, installed, &mut visiting, &mut order)?;
    }
    Ok(order)
}

pub fn download(loaded: &Loaded, package: &Package) -> Result<Vec<u8>, OpError> {
    let url = loaded.repository.archive_url(package);
    let limit = package.size.min(ARCHIVE_LIMIT);
    let data = fetch::get(&url, limit).map_err(|e| OpError::Download(package.name.clone(), e))?;
    if data.len() as u64 != package.size {
        return Err(OpError::Size(package.name.clone(), package.size, data.len() as u64));
    }
    match hxsign::equal_in_constant_time(&hxsign::sha256(&data), &package.sha256) {
        true => Ok(data),
        false => Err(OpError::Digest(package.name.clone())),
    }
}

struct Contents<'a> {
    files: Vec<(String, u32, &'a [u8])>,
    directories: Vec<String>,
}

fn contents<'a>(name: &str, archive: &'a [u8]) -> Result<Contents<'a>, OpError> {
    let mut contents = Contents {
        files: Vec::new(),
        directories: Vec::new(),
    };
    for entry in tar::entries(archive) {
        let entry = entry.map_err(|e| OpError::Archive(name.to_string(), e))?;
        let path = hxpantry::install_path(&entry.path)
            .ok_or_else(|| OpError::Outside(name.to_string(), entry.path.clone()))?
            .to_string();
        match entry.kind {
            Kind::Directory => contents.directories.push(path),
            Kind::File => contents.files.push((path, entry.mode, entry.data)),
        }
    }
    Ok(contents)
}

fn check_conflicts(name: &str, contents: &Contents, installed: &[Installed]) -> Result<(), OpError> {
    for (path, _, _) in &contents.files {
        let owner = installed.iter().find(|i| i.files.contains(path));
        match owner {
            Some(o) if o.name == name => {}
            Some(o) => return Err(OpError::Conflict(name.to_string(), path.clone(), Some(o.name.clone()))),
            None if target(path).symlink_metadata().is_ok() => {
                return Err(OpError::Conflict(name.to_string(), path.clone(), None));
            }
            None => {}
        }
    }
    Ok(())
}

fn ensure_directory(path: &str, created: &mut Vec<String>) -> Result<(), OpError> {
    let mut partial = String::new();
    for part in path.split('/') {
        if !partial.is_empty() {
            partial.push('/');
        }
        partial.push_str(part);
        let full = target(&partial);
        if full.is_dir() {
            continue;
        }
        fs::create_dir(&full).map_err(|e| OpError::Io(full.clone(), e))?;
        created.push(partial.clone());
    }
    Ok(())
}

fn write_file(path: &str, mode: u32, data: &[u8]) -> Result<(), OpError> {
    let full = target(path);
    let temporary = PathBuf::from(format!("{}{NEW_SUFFIX}", full.display()));
    fs::write(&temporary, data)
        .and_then(|()| fs::set_permissions(&temporary, fs::Permissions::from_mode(mode & 0o755)))
        .and_then(|()| fs::rename(&temporary, &full))
        .map_err(|e| {
            let _ = fs::remove_file(&temporary);
            OpError::Io(full, e)
        })
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

pub fn install(
    loaded: &Loaded,
    package: &Package,
    explicit: bool,
    installed: &[Installed],
) -> Result<Installed, OpError> {
    let archive = download(loaded, package)?;
    let contents = contents(&package.name, &archive)?;
    check_conflicts(&package.name, &contents, installed)?;
    let previous = installed.iter().find(|i| i.name == package.name);
    let mut created = previous.map(|p| p.directories.clone()).unwrap_or_default();
    for directory in &contents.directories {
        ensure_directory(directory, &mut created)?;
    }
    for (path, mode, data) in &contents.files {
        ensure_directory(parent(path), &mut created)?;
        write_file(path, *mode, data)?;
    }
    let files: Vec<String> = contents.files.iter().map(|(p, _, _)| p.clone()).collect();
    if let Some(old) = previous {
        for stale in old.files.iter().filter(|f| !files.contains(f)) {
            let _ = fs::remove_file(target(stale));
        }
    }
    let record = Installed {
        name: package.name.clone(),
        version: package.version.clone(),
        repository: loaded.repository.name.clone(),
        explicit: explicit || previous.is_some_and(|p| p.explicit),
        depends: package.depends.clone(),
        files,
        directories: created,
    };
    store::save(&record)?;
    Ok(record)
}

pub fn dependents<'a>(name: &str, installed: &'a [Installed]) -> Option<&'a Installed> {
    installed
        .iter()
        .find(|i| i.name != name && i.depends.iter().any(|d| d == name))
}

pub fn uninstall(record: &Installed) -> Result<(), OpError> {
    for file in &record.files {
        match fs::remove_file(target(file)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(OpError::Io(target(file), e)),
            _ => {}
        }
    }
    let mut directories = record.directories.clone();
    directories.sort_by_key(|d| std::cmp::Reverse(d.len()));
    for directory in directories {
        let _ = fs::remove_dir(target(&directory));
    }
    store::forget(&record.name)?;
    Ok(())
}

pub fn orphans(installed: &[Installed]) -> Vec<Installed> {
    let mut remaining: Vec<Installed> = installed.to_vec();
    let mut gone = Vec::new();
    loop {
        let Some(at) = remaining
            .iter()
            .position(|r| !r.explicit && dependents(&r.name, &remaining).is_none())
        else {
            return gone;
        };
        gone.push(remaining.remove(at));
    }
}
