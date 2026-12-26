use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};

const DIRECTORY_MODE: u32 = 0o700;
const PERMISSIONS: u32 = 0o777;

pub fn trusted_directory(path: &str) -> bool {
    match std::fs::DirBuilder::new().mode(DIRECTORY_MODE).create(path) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => return false,
        _ => {}
    }
    std::fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_dir() && m.uid() == 0 && m.mode() & PERMISSIONS == DIRECTORY_MODE)
}
