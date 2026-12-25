use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use hxpantry::index::parse_public_key;
use hxpantry::{INDEX_FILE, Index, IndexError, Package, SIGNATURE_FILE, Signature};

use crate::http::{self, HttpError, Url};

pub const REPOSITORIES: &str = "/etc/pantry/repositories";
pub const KEYS: &str = "/etc/pantry/keys";
pub const CACHE: &str = "/var/cache/pantry";
const INDEX_LIMIT: u64 = 16 * 1024 * 1024;
const SIGNATURE_LIMIT: u64 = 4096;

pub const ARCH: &str = std::env::consts::ARCH;

#[derive(Debug)]
pub enum RepoError {
    Config(String),
    Io(PathBuf, io::Error),
    Http(String, HttpError),
    Index(String, IndexError),
    Untrusted(String, String),
    BadSignature(String),
    Mismatch(String),
    Rollback(String, u64, u64),
    NotUpdated(String),
}

impl fmt::Display for RepoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(line) => write!(f, "{REPOSITORIES}: bad line {line:?}"),
            Self::Io(path, e) => write!(f, "{}: {e}", path.display()),
            Self::Http(url, e) => write!(f, "{url}: {e}"),
            Self::Index(repo, e) => write!(f, "{repo}: bad index ({e:?})"),
            Self::Untrusted(repo, key) => write!(f, "{repo}: signed with unknown key {key:?} (no {KEYS}/{key}.pub)"),
            Self::BadSignature(repo) => write!(f, "{repo}: the index signature does not verify"),
            Self::Mismatch(repo) => write!(f, "{repo}: the index belongs to another repository or architecture"),
            Self::Rollback(repo, cached, offered) => {
                write!(
                    f,
                    "{repo}: offered index {offered} is older than the cached {cached}; refusing a rollback"
                )
            }
            Self::NotUpdated(repo) => write!(f, "{repo}: no package list yet, run `pantry update`"),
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

fn verified(repository: &Repository, index: &[u8], signature: &[u8]) -> Result<Index, RepoError> {
    let name = &repository.name;
    let text = std::str::from_utf8(signature).map_err(|_| RepoError::BadSignature(name.clone()))?;
    let signature = Signature::parse(text).map_err(|e| RepoError::Index(name.clone(), e))?;
    let key_path = Path::new(KEYS).join(format!("{}.pub", signature.key));
    let key_text =
        fs::read_to_string(&key_path).map_err(|_| RepoError::Untrusted(name.clone(), signature.key.clone()))?;
    let key = parse_public_key(&key_text).map_err(|e| RepoError::Index(name.clone(), e))?;
    if !signature.verifies(&key, index) {
        return Err(RepoError::BadSignature(name.clone()));
    }
    let text = std::str::from_utf8(index).map_err(|_| RepoError::BadSignature(name.clone()))?;
    let parsed = Index::parse(text).map_err(|e| RepoError::Index(name.clone(), e))?;
    match parsed.repository == *name && parsed.arch == ARCH {
        true => Ok(parsed),
        false => Err(RepoError::Mismatch(name.clone())),
    }
}

fn cached(repository: &Repository) -> Result<Option<Index>, RepoError> {
    let dir = repository.cache_dir();
    let (Ok(index), Ok(signature)) = (fs::read(dir.join(INDEX_FILE)), fs::read(dir.join(SIGNATURE_FILE))) else {
        return Ok(None);
    };
    verified(repository, &index, &signature).map(Some)
}

pub fn update(repository: &Repository) -> Result<Index, RepoError> {
    let fetch = |file: &str, limit| {
        let url = repository.arch_url().join(file);
        http::get(&url, limit).map_err(|e| RepoError::Http(format!("http://{}:{}{}", url.host, url.port, url.path), e))
    };
    let index = fetch(INDEX_FILE, INDEX_LIMIT)?;
    let signature = fetch(SIGNATURE_FILE, SIGNATURE_LIMIT)?;
    let fresh = verified(repository, &index, &signature)?;
    if let Ok(Some(old)) = cached(repository)
        && old.serial > fresh.serial
    {
        return Err(RepoError::Rollback(repository.name.clone(), old.serial, fresh.serial));
    }
    let dir = repository.cache_dir();
    fs::create_dir_all(&dir).map_err(|e| RepoError::Io(dir.clone(), e))?;
    for (file, data) in [(SIGNATURE_FILE, &signature), (INDEX_FILE, &index)] {
        let path = dir.join(file);
        let temporary = dir.join(format!(".{file}.new"));
        fs::write(&temporary, data)
            .and_then(|()| fs::rename(&temporary, &path))
            .map_err(|e| RepoError::Io(path, e))?;
    }
    Ok(fresh)
}

pub fn load() -> Result<Vec<Loaded>, RepoError> {
    repositories()?
        .into_iter()
        .map(|repository| match cached(&repository)? {
            Some(index) => Ok(Loaded { repository, index }),
            None => Err(RepoError::NotUpdated(repository.name.clone())),
        })
        .collect()
}

pub fn find<'a>(loaded: &'a [Loaded], name: &str) -> Option<(&'a Loaded, &'a Package)> {
    loaded.iter().find_map(|l| l.index.find(name).map(|p| (l, p)))
}
