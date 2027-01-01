use std::path::Path;
use std::ptr::null;

use crate::{Result, c_string, check, ffi};

const NETWORK_FILES: [&str; 6] = [
    "/dev/urandom",
    "/etc/hosts",
    "/etc/networks",
    "/etc/protocols",
    "/etc/resolv.conf",
    "/etc/services",
];

pub fn pledge(promises: &str) -> Result<()> {
    let promises = c_string(promises)?;
    check(unsafe { ffi::pledge(promises.as_ptr(), null()) }).map(drop)
}

pub fn unveil(path: &str, permissions: &str) -> Result<()> {
    let (path, permissions) = (c_string(path)?, c_string(permissions)?);
    check(unsafe { ffi::unveil(path.as_ptr(), permissions.as_ptr()) }).map(drop)
}

pub fn seal_view() -> Result<()> {
    check(unsafe { ffi::unveil(null(), null()) }).map(drop)
}

pub fn see_only_network_files() -> Result<()> {
    let present = NETWORK_FILES.map(|file| Path::new(file).exists().then_some(file));
    for file in present.into_iter().flatten() {
        unveil(file, "r")?;
    }
    seal_view()
}
