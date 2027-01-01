use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use hxpantry::{KeyNotice, PublicKey};

use crate::repo::{RepoError, replace_file};

pub const KEYS: &str = "/etc/pantry/keys";
const ROOTS: &str = "/etc/pantry/roots";
const ACCEPTED: &str = "/var/lib/pantry/keys";

fn read(path: &Path) -> Result<Option<String>, RepoError> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(RepoError::Io(path.to_path_buf(), e)),
    }
}

fn path(dir: &str, name: &str, kind: &str) -> PathBuf {
    Path::new(dir).join(format!("{name}.{kind}"))
}

fn public_key(name: &str, path: &Path) -> Result<Option<PublicKey>, RepoError> {
    let text = read(path)?;
    text.map(|text| PublicKey::parse(&text).map_err(|e| RepoError::Index(name.to_string(), e)))
        .transpose()
}

pub fn root_of(name: &str) -> Result<Option<PublicKey>, RepoError> {
    public_key(name, &path(ROOTS, name, "pub"))
}

pub fn known_notice(name: &str) -> Result<Option<KeyNotice>, RepoError> {
    let mut newest: Option<KeyNotice> = None;
    for dir in [KEYS, ACCEPTED] {
        let Some(text) = read(&path(dir, name, "key"))? else {
            continue;
        };
        let notice = KeyNotice::parse(&text).map_err(|e| RepoError::Index(name.to_string(), e))?;
        if newest.as_ref().is_none_or(|known| known.generation < notice.generation) {
            newest = Some(notice);
        }
    }
    Ok(newest)
}

pub fn signing_key(name: &str) -> Result<PublicKey, RepoError> {
    if let Some(notice) = known_notice(name)? {
        return Ok(notice.key);
    }
    public_key(name, &path(KEYS, name, "pub"))?.ok_or_else(|| RepoError::Untrusted(name.to_string(), name.to_string()))
}

pub fn accept(name: &str, notice: &KeyNotice) -> Result<(), RepoError> {
    fs::create_dir_all(ACCEPTED).map_err(|e| RepoError::Io(PathBuf::from(ACCEPTED), e))?;
    replace_file(&path(ACCEPTED, name, "key"), notice.render().as_bytes())
}
