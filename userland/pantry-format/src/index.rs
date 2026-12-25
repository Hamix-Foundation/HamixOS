use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Write;

use hxsign::{PUBLIC_KEY_BYTES, SIGNATURE_BYTES};

use crate::{archive_name, valid_name, valid_version};

const MAGIC: &str = "pantry-index 1";
const SIGNATURE_SCHEME: &str = "ed25519";
const MAX_SUMMARY: usize = 200;
const MAX_PACKAGES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexError {
    Magic,
    Header,
    Field(usize),
    MissingField(usize),
    Name(usize),
    Version(usize),
    Archive(usize),
    Number(usize),
    Digest(usize),
    Duplicate(usize),
    TooMany,
    Signature,
    Key,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub summary: String,
    pub license: String,
    pub depends: Vec<String>,
    pub archive: String,
    pub size: u64,
    pub installed_size: u64,
    pub sha256: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Index {
    pub repository: String,
    pub arch: String,
    pub serial: u64,
    pub packages: Vec<Package>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub key: String,
    pub bytes: [u8; SIGNATURE_BYTES],
}

#[derive(Default)]
struct Draft {
    name: Option<String>,
    version: Option<String>,
    summary: Option<String>,
    license: Option<String>,
    depends: Option<Vec<String>>,
    archive: Option<String>,
    size: Option<u64>,
    installed_size: Option<u64>,
    sha256: Option<[u8; 32]>,
}

impl Draft {
    fn set(&mut self, key: &str, value: &str, line: usize) -> Result<(), IndexError> {
        let fresh = match key {
            "version" if valid_version(value) => self.version.replace(value.to_string()).is_none(),
            "version" => return Err(IndexError::Version(line)),
            "summary" if value.len() <= MAX_SUMMARY => self.summary.replace(value.to_string()).is_none(),
            "license" if value.len() <= MAX_SUMMARY => self.license.replace(value.to_string()).is_none(),
            "depends" => {
                let names: Vec<String> = value.split_ascii_whitespace().map(ToString::to_string).collect();
                if !names.iter().all(|n| valid_name(n)) {
                    return Err(IndexError::Name(line));
                }
                self.depends.replace(names).is_none()
            }
            "archive" => self.archive.replace(value.to_string()).is_none(),
            "size" => self
                .size
                .replace(value.parse().map_err(|_| IndexError::Number(line))?)
                .is_none(),
            "installed-size" => self
                .installed_size
                .replace(value.parse().map_err(|_| IndexError::Number(line))?)
                .is_none(),
            "sha256" => self
                .sha256
                .replace(hxsign::from_hex(value.as_bytes()).ok_or(IndexError::Digest(line))?)
                .is_none(),
            _ => return Err(IndexError::Field(line)),
        };
        fresh.then_some(()).ok_or(IndexError::Duplicate(line))
    }

    fn finish(self, arch: &str, line: usize) -> Result<Package, IndexError> {
        let missing = IndexError::MissingField(line);
        let package = Package {
            name: self.name.ok_or(missing)?,
            version: self.version.ok_or(missing)?,
            summary: self.summary.ok_or(missing)?,
            license: self.license.ok_or(missing)?,
            depends: self.depends.unwrap_or_default(),
            archive: self.archive.ok_or(missing)?,
            size: self.size.ok_or(missing)?,
            installed_size: self.installed_size.ok_or(missing)?,
            sha256: self.sha256.ok_or(missing)?,
        };
        match package.archive == archive_name(&package.name, &package.version, arch) {
            true => Ok(package),
            false => Err(IndexError::Archive(line)),
        }
    }
}

fn header_value<'a>(line: Option<&'a str>, key: &str) -> Result<&'a str, IndexError> {
    line.and_then(|l| l.strip_prefix(key))
        .and_then(|rest| rest.strip_prefix(' '))
        .filter(|value| valid_name(value))
        .ok_or(IndexError::Header)
}

impl Index {
    pub fn parse(text: &str) -> Result<Self, IndexError> {
        let mut lines = text.lines();
        if lines.next() != Some(MAGIC) {
            return Err(IndexError::Magic);
        }
        let repository = header_value(lines.next(), "repository")?.to_string();
        let arch = header_value(lines.next(), "arch")?.to_string();
        let serial = lines
            .next()
            .and_then(|l| l.strip_prefix("serial "))
            .and_then(|v| v.parse().ok())
            .ok_or(IndexError::Header)?;
        let mut packages: Vec<Package> = Vec::new();
        let mut draft: Option<Draft> = None;
        let mut started = 0;
        for (number, line) in lines.enumerate().map(|(i, l)| (i + 5, l)) {
            if line.is_empty() {
                continue;
            }
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            if key == "package" {
                if let Some(done) = draft.take() {
                    push(&mut packages, done.finish(&arch, started)?, started)?;
                }
                if !valid_name(value) {
                    return Err(IndexError::Name(number));
                }
                draft = Some(Draft {
                    name: Some(value.to_string()),
                    ..Draft::default()
                });
                started = number;
                continue;
            }
            draft
                .as_mut()
                .ok_or(IndexError::Field(number))?
                .set(key, value, number)?;
        }
        if let Some(done) = draft {
            push(&mut packages, done.finish(&arch, started)?, started)?;
        }
        Ok(Self {
            repository,
            arch,
            serial,
            packages,
        })
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{MAGIC}\nrepository {}\narch {}\nserial {}",
            self.repository, self.arch, self.serial
        );
        for p in &self.packages {
            let mut digest = [0u8; 64];
            let digits = hxsign::to_hex(&p.sha256, &mut digest).unwrap_or(0);
            let _ = write!(
                out,
                "\npackage {}\nversion {}\nsummary {}\nlicense {}\ndepends {}\narchive {}\nsize {}\ninstalled-size {}\nsha256 {}\n",
                p.name,
                p.version,
                p.summary,
                p.license,
                p.depends.join(" "),
                p.archive,
                p.size,
                p.installed_size,
                core::str::from_utf8(&digest[..digits]).unwrap_or_default(),
            );
        }
        out
    }

    pub fn find(&self, name: &str) -> Option<&Package> {
        self.packages.iter().find(|p| p.name == name)
    }
}

fn push(packages: &mut Vec<Package>, package: Package, line: usize) -> Result<(), IndexError> {
    if packages.iter().any(|p| p.name == package.name) {
        return Err(IndexError::Duplicate(line));
    }
    if packages.len() >= MAX_PACKAGES {
        return Err(IndexError::TooMany);
    }
    packages.push(package);
    Ok(())
}

impl Signature {
    pub fn parse(text: &str) -> Result<Self, IndexError> {
        let mut words = text.split_ascii_whitespace();
        let (Some(SIGNATURE_SCHEME), Some(key), Some(hex), None) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            return Err(IndexError::Signature);
        };
        if !valid_name(key) {
            return Err(IndexError::Key);
        }
        Ok(Self {
            key: key.to_string(),
            bytes: hxsign::from_hex(hex.as_bytes()).ok_or(IndexError::Signature)?,
        })
    }

    pub fn create(key: &str, secret: &[u8; hxsign::SECRET_KEY_BYTES], index: &[u8]) -> Self {
        Self {
            key: key.to_string(),
            bytes: hxsign::sign(secret, index),
        }
    }

    pub fn render(&self) -> String {
        let mut hex = [0u8; 2 * SIGNATURE_BYTES];
        let digits = hxsign::to_hex(&self.bytes, &mut hex).unwrap_or(0);
        alloc::format!(
            "{SIGNATURE_SCHEME} {} {}\n",
            self.key,
            core::str::from_utf8(&hex[..digits]).unwrap_or_default()
        )
    }

    pub fn verifies(&self, public: &[u8; PUBLIC_KEY_BYTES], index: &[u8]) -> bool {
        hxsign::verify(public, index, &self.bytes)
    }
}

pub fn parse_public_key(text: &str) -> Result<[u8; PUBLIC_KEY_BYTES], IndexError> {
    let mut words = text.split_ascii_whitespace();
    match (words.next(), words.next(), words.next()) {
        (Some(SIGNATURE_SCHEME), Some(hex), None) => hxsign::from_hex(hex.as_bytes()).ok_or(IndexError::Key),
        _ => Err(IndexError::Key),
    }
}

pub fn render_public_key(public: &[u8; PUBLIC_KEY_BYTES]) -> String {
    let mut hex = [0u8; 2 * PUBLIC_KEY_BYTES];
    let digits = hxsign::to_hex(public, &mut hex).unwrap_or(0);
    alloc::format!(
        "{SIGNATURE_SCHEME} {}\n",
        core::str::from_utf8(&hex[..digits]).unwrap_or_default()
    )
}
