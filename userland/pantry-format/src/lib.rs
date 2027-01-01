#![no_std]

extern crate alloc;

pub mod cpio;
pub mod index;
mod notice;
pub mod release;
mod signature;
pub mod tar;
pub mod version;

pub use index::{Index, IndexError, Package};
pub use notice::{KeyNotice, NoticeError};
pub use signature::{PublicKey, SecretKey, Signature, SignatureFiles};
pub use version::compare_versions;

pub const SYSTEM_REPOSITORY: &str = "main";
pub const INSTALL_PREFIX: &str = "usr/local/";
pub const PACKAGE_LIST: ListFiles = ListFiles {
    index: "INDEX",
    signature: "INDEX.sig",
    lasting_signature: "INDEX.slh",
};
pub const SYSTEM_LIST: ListFiles = ListFiles {
    index: "SYSTEM",
    signature: "SYSTEM.sig",
    lasting_signature: "SYSTEM.slh",
};
pub const KEY_NOTICE: ListFiles = ListFiles {
    index: "KEY",
    signature: "KEY.sig",
    lasting_signature: "KEY.slh",
};
const SYSTEM_PACKAGE: &str = "hamixos";
const PATH_MAX: usize = 256;

#[derive(Clone, Copy, Debug)]
pub struct ListFiles {
    pub index: &'static str,
    pub signature: &'static str,
    pub lasting_signature: &'static str,
}

impl ListFiles {
    pub const fn all(self) -> [&'static str; 3] {
        [self.index, self.signature, self.lasting_signature]
    }
}

pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '+' | '.' | '_' | '-'))
        && name.len() <= 64
}

pub fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 32
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric()))
}

pub fn archive_name(name: &str, version: &str, arch: &str) -> alloc::string::String {
    let kind = if is_system(name) { "cpio" } else { "tar" };
    alloc::format!("{name}-{version}-{arch}.{kind}")
}

pub fn may_sign(key: &str, repository: &str) -> bool {
    valid_name(key) && key == repository
}

pub fn may_offer_system(repository: &str) -> bool {
    repository == SYSTEM_REPOSITORY
}

pub fn is_system(name: &str) -> bool {
    valid_name(name)
        && name
            .strip_prefix(SYSTEM_PACKAGE)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

pub(crate) fn is_clean(path: &str) -> bool {
    path.len() < PATH_MAX
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != ".." && part.bytes().all(|b| b >= 0x20 && b != 0x7f))
}

pub fn install_path(path: &str) -> Option<&str> {
    let path = path.strip_prefix("./").unwrap_or(path);
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    let inside = trimmed.starts_with(INSTALL_PREFIX) || trimmed == INSTALL_PREFIX.trim_end_matches('/');
    (inside && is_clean(trimmed)).then_some(trimmed)
}

#[cfg(test)]
mod tests;
