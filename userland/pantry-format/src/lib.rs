#![no_std]

extern crate alloc;

pub mod index;
pub mod tar;
pub mod version;

pub use index::{Index, IndexError, Package, Signature};
pub use version::compare_versions;

pub const INSTALL_PREFIX: &str = "usr/local/";
pub const INDEX_FILE: &str = "INDEX";
pub const SIGNATURE_FILE: &str = "INDEX.sig";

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
    alloc::format!("{name}-{version}-{arch}.tar")
}

pub fn install_path(path: &str) -> Option<&str> {
    let path = path.strip_prefix("./").unwrap_or(path);
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    let inside = trimmed.starts_with(INSTALL_PREFIX) || trimmed == INSTALL_PREFIX.trim_end_matches('/');
    let clean = trimmed
        .split('/')
        .all(|part| !part.is_empty() && part != "." && part != ".." && part.bytes().all(|b| b >= 0x20 && b != 0x7f));
    (inside && clean && trimmed.len() < 256).then_some(trimmed)
}

#[cfg(test)]
mod tests;
