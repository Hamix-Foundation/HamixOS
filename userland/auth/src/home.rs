use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};

use crate::database::Account;

const HOMES: &str = "/home";
const MODE: u32 = 0o700;

pub fn path_of(name: &str) -> String {
    format!("{HOMES}/{name}")
}

pub fn create(account: &Account) -> std::io::Result<()> {
    match std::fs::DirBuilder::new().mode(MODE).create(&account.home) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            let found = std::fs::symlink_metadata(&account.home)?;
            if !found.is_dir() || (found.uid() != 0 && found.uid() != account.uid) {
                return Err(e);
            }
        }
        made => made?,
    }
    std::os::unix::fs::lchown(&account.home, Some(account.uid), Some(account.gid))
}
