use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hxpantry::{
    Index, IndexError, KEY_NOTICE, KeyNotice, ListFiles, NoticeError, PACKAGE_LIST, Package, SYSTEM_LIST, Signature,
};

use crate::fetch;
use crate::http::{HttpError, Url};
use crate::keys::{self, KEYS};

pub const REPOSITORIES: &str = "/etc/pantry/repositories";
pub const CACHE: &str = "/var/cache/pantry";
const NOT_FOUND: u16 = 404;
const INDEX_LIMIT: u64 = 16 * 1024 * 1024;
const SIGNATURE_LIMIT: u64 = 32 * 1024;
const SECONDS_PER_DAY: u64 = 86_400;
const STALE_AFTER_DAYS: u64 = 60;

pub const ARCH: &str = std::env::consts::ARCH;

#[derive(Debug)]
pub enum RepoError {
    Config(String),
    Io(PathBuf, io::Error),
    Http(String, HttpError),
    Index(String, IndexError),
    Untrusted(String, String),
    ForeignKey(String, String),
    BadSignature(String),
    Mismatch(String),
    Notice(String, NoticeError),
    Rollback(String, u64, u64),
    NotUpdated(String),
    BadName(String),
    Unknown(String),
}

impl fmt::Display for RepoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(line) => write!(f, "{REPOSITORIES}: bad line {line:?}"),
            Self::Io(path, e) => write!(f, "{}: {e}", path.display()),
            Self::Http(url, e) => write!(f, "{url}: {e}"),
            Self::Index(repo, e) => write!(f, "{repo}: bad index ({e:?})"),
            Self::Untrusted(repo, key) => write!(f, "{repo}: signed with unknown key {key:?} (no {KEYS}/{key}.pub)"),
            Self::ForeignKey(repo, key) => write!(f, "{repo}: signed with the key {key:?}, which is not its own"),
            Self::BadSignature(repo) => write!(f, "{repo}: the index signature does not verify"),
            Self::Mismatch(repo) => write!(f, "{repo}: the index belongs to another repository or architecture"),
            Self::Notice(repo, e) => match e {
                NoticeError::Malformed(e) => write!(f, "{repo}: bad key notice ({e:?})"),
                NoticeError::BadSignature => write!(f, "{repo}: the key notice is not signed by the root key"),
                NoticeError::AnotherRepository => write!(f, "{repo}: the key notice belongs to another repository"),
                NoticeError::Older { known, offered } => {
                    write!(
                        f,
                        "{repo}: offered key {offered} was replaced by key {known}; refusing a revoked key"
                    )
                }
                NoticeError::Conflict(generation) => write!(f, "{repo}: there are two different keys {generation}"),
            },
            Self::Rollback(repo, cached, offered) => {
                write!(
                    f,
                    "{repo}: offered index {offered} is older than the cached {cached}; refusing a rollback"
                )
            }
            Self::NotUpdated(repo) => write!(f, "{repo}: no package list yet, run `pantry update`"),
            Self::BadName(name) => write!(f, "{name:?} is not a repository name"),
            Self::Unknown(name) => write!(f, "no repository named {name}"),
        }
    }
}

pub struct Repository {
    pub name: String,
    pub url: Url,
}

impl Repository {
    fn arch_url(&self) -> Url {
        self.url.join(ARCH)
    }

    pub fn archive_url(&self, package: &Package) -> Url {
        self.arch_url().join(&package.archive)
    }

    fn cache_dir(&self) -> PathBuf {
        Path::new(CACHE).join(&self.name)
    }
}

pub struct Loaded {
    pub repository: Repository,
    pub index: Index,
    pub system: Option<Index>,
}

#[derive(Clone, Copy)]
enum List {
    Packages,
    System,
}

impl List {
    const fn files(self) -> ListFiles {
        match self {
            Self::Packages => PACKAGE_LIST,
            Self::System => SYSTEM_LIST,
        }
    }

    fn holds(self, index: &Index) -> bool {
        let is_system = matches!(self, Self::System);
        index
            .packages
            .iter()
            .all(|package| hxpantry::is_system(&package.name) == is_system)
    }
}

fn read(path: &Path) -> Result<String, RepoError> {
    fs::read_to_string(path).map_err(|e| RepoError::Io(path.to_path_buf(), e))
}

pub fn repositories() -> Result<Vec<Repository>, RepoError> {
    let text = read(Path::new(REPOSITORIES))?;
    let mut found = Vec::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let mut words = line.split_ascii_whitespace();
        let (Some(name), Some(url), None) = (words.next(), words.next(), words.next()) else {
            return Err(RepoError::Config(line.to_string()));
        };
        if !hxpantry::valid_name(name) || found.iter().any(|r: &Repository| r.name == name) {
            return Err(RepoError::Config(line.to_string()));
        }
        let url = Url::parse(url).map_err(|e| RepoError::Http(url.to_string(), e))?;
        found.push(Repository {
            name: name.to_string(),
            url,
        });
    }
    Ok(found)
}

fn names(line: &str, repository: &str) -> bool {
    line.split_ascii_whitespace().next() == Some(repository)
}

pub fn replace_file(path: &Path, data: &[u8]) -> Result<(), RepoError> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    fs::write(&temporary, data)
        .and_then(|()| fs::rename(&temporary, path))
        .map_err(|e| RepoError::Io(path.to_path_buf(), e))
}

fn forget_index(name: &str) -> Result<(), RepoError> {
    let dir = Path::new(CACHE).join(name);
    match fs::remove_dir_all(&dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(RepoError::Io(dir, e)),
        _ => Ok(()),
    }
}

pub fn point(name: &str, url: &str) -> Result<Url, RepoError> {
    if !hxpantry::valid_name(name) {
        return Err(RepoError::BadName(name.to_string()));
    }
    let url = Url::parse(url).map_err(|e| RepoError::Http(url.to_string(), e))?;
    let entry = format!("{name} {url}");
    let old = read(Path::new(REPOSITORIES))?;
    let mut lines: Vec<&str> = old.lines().collect();
    match lines.iter().position(|line| names(line, name)) {
        Some(at) => lines[at] = &entry,
        None => lines.push(&entry),
    }
    forget_index(name)?;
    replace_file(Path::new(REPOSITORIES), (lines.join("\n") + "\n").as_bytes())?;
    Ok(url)
}

pub fn drop_repository(name: &str) -> Result<(), RepoError> {
    if !repositories()?.iter().any(|r| r.name == name) {
        return Err(RepoError::Unknown(name.to_string()));
    }
    let old = read(Path::new(REPOSITORIES))?;
    let kept: String = old
        .lines()
        .filter(|line| !names(line, name))
        .map(|line| format!("{line}\n"))
        .collect();
    forget_index(name)?;
    replace_file(Path::new(REPOSITORIES), kept.as_bytes())
}

struct Signed {
    index: Vec<u8>,
    signature: Vec<u8>,
    lasting_signature: Option<Vec<u8>>,
}

impl Signed {
    fn fetch(repository: &Repository, files: ListFiles) -> Result<Self, RepoError> {
        let fetch = |file: &str, limit| {
            let url = repository.arch_url().join(file);
            fetch::get(&url, limit).map_err(|e| RepoError::Http(url.to_string(), e))
        };
        Ok(Self {
            index: fetch(files.index, INDEX_LIMIT)?,
            signature: fetch(files.signature, SIGNATURE_LIMIT)?,
            lasting_signature: match fetch(files.lasting_signature, SIGNATURE_LIMIT) {
                Err(RepoError::Http(_, HttpError::Status(NOT_FOUND))) => None,
                found => Some(found?),
            },
        })
    }

    fn parts(&self, name: &str) -> Result<(&str, Signature), RepoError> {
        let text = |bytes| std::str::from_utf8(bytes).map_err(|_| RepoError::BadSignature(name.to_string()));
        let lasting = self.lasting_signature.as_deref().map(text).transpose()?;
        let signature =
            Signature::parse(text(&self.signature)?, lasting).map_err(|e| RepoError::Index(name.to_string(), e))?;
        Ok((text(&self.index)?, signature))
    }
}

fn verified(repository: &Repository, list: List, signed: &Signed) -> Result<Index, RepoError> {
    let name = &repository.name;
    let (index, signature) = signed.parts(name)?;
    if !hxpantry::may_sign(&signature.key, name) {
        return Err(RepoError::ForeignKey(name.clone(), signature.key));
    }
    if !signature.verifies(&keys::signing_key(name)?, index.as_bytes()) {
        return Err(RepoError::BadSignature(name.clone()));
    }
    let parsed = Index::parse(index).map_err(|e| RepoError::Index(name.clone(), e))?;
    match parsed.repository == *name && parsed.arch == ARCH && list.holds(&parsed) {
        true => Ok(parsed),
        false => Err(RepoError::Mismatch(name.clone())),
    }
}

fn cached(repository: &Repository, list: List) -> Result<Option<Index>, RepoError> {
    let dir = repository.cache_dir();
    let files = list.files();
    let (Ok(index), Ok(signature)) = (fs::read(dir.join(files.index)), fs::read(dir.join(files.signature))) else {
        return Ok(None);
    };
    let signed = Signed {
        index,
        signature,
        lasting_signature: fs::read(dir.join(files.lasting_signature)).ok(),
    };
    verified(repository, list, &signed).map(Some)
}

pub fn days_since_signed(index: &Index) -> Option<u64> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    now.checked_sub(index.serial)
        .map(|age| age / SECONDS_PER_DAY)
        .filter(|&days| days > STALE_AFTER_DAYS)
}

fn update_key(repository: &Repository) -> Result<(), RepoError> {
    let name = &repository.name;
    let Some(root) = keys::root_of(name)? else {
        return Ok(());
    };
    let signed = Signed::fetch(repository, KEY_NOTICE)?;
    let (text, signature) = signed.parts(name)?;
    let refused = |e| RepoError::Notice(name.clone(), e);
    let offered = KeyNotice::verified(name, text, &signature, &root).map_err(refused)?;
    if offered.replaces(keys::known_notice(name)?.as_ref()).map_err(refused)? {
        forget_index(name)?;
        keys::accept(name, &offered)?;
        println!("{name}: key {} signs this repository from now on", offered.generation);
    }
    Ok(())
}

pub fn update(repository: &Repository) -> Result<Index, RepoError> {
    update_key(repository)?;
    let packages = update_list(repository, List::Packages)?;
    if !hxpantry::may_offer_system(&repository.name) {
        return Ok(packages);
    }
    match update_list(repository, List::System) {
        Err(RepoError::Http(_, HttpError::Status(NOT_FOUND))) if cached(repository, List::System)?.is_none() => {}
        system => drop(system?),
    }
    Ok(packages)
}

fn update_list(repository: &Repository, list: List) -> Result<Index, RepoError> {
    let files = list.files();
    let signed = Signed::fetch(repository, files)?;
    let fresh = verified(repository, list, &signed)?;
    if let Ok(Some(old)) = cached(repository, list)
        && old.serial > fresh.serial
    {
        return Err(RepoError::Rollback(repository.name.clone(), old.serial, fresh.serial));
    }
    let dir = repository.cache_dir();
    fs::create_dir_all(&dir).map_err(|e| RepoError::Io(dir.clone(), e))?;
    let lasting_signature = signed.lasting_signature.unwrap_or_default();
    for (file, data) in files
        .all()
        .into_iter()
        .zip([&signed.index, &signed.signature, &lasting_signature])
        .rev()
    {
        replace_file(&dir.join(file), data)?;
    }
    Ok(fresh)
}

pub fn load() -> Result<Vec<Loaded>, RepoError> {
    repositories()?
        .into_iter()
        .map(|repository| match cached(&repository, List::Packages)? {
            Some(index) => Ok(Loaded {
                system: match hxpantry::may_offer_system(&repository.name) {
                    true => cached(&repository, List::System)?,
                    false => None,
                },
                repository,
                index,
            }),
            None => Err(RepoError::NotUpdated(repository.name.clone())),
        })
        .collect()
}

pub fn find<'a>(loaded: &'a [Loaded], name: &str, origin: Option<&str>) -> Option<(&'a Loaded, &'a Package)> {
    loaded
        .iter()
        .filter(|l| origin.is_none_or(|origin| l.repository.name == origin))
        .find_map(|l| l.index.find(name).map(|p| (l, p)))
}
