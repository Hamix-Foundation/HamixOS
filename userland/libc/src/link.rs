use core::ffi::{c_char, c_int};

use alloc::vec::Vec;

use hxproto::Bytes;
use hxproto::vfs::{KIND_DIRECTORY, KIND_SYMLINK, PATH_BYTES};

use crate::errno::{self, EINVAL, ELOOP, ENOTDIR, Errno};
use crate::fcntl::{AT_FDCWD, directory_of};
use crate::path::{self, Place};

fn read_link_at(dirfd: c_int, name: *const c_char) -> Result<Bytes<PATH_BYTES>, Errno> {
    let place = Place::at(dirfd, name)?;
    place.directory().read_link(place.path()).map_err(Errno::from)
}

fn copy_out(target: &[u8], buf: *mut c_char, size: usize) -> Result<isize, Errno> {
    if size == 0 {
        return Err(Errno(EINVAL));
    }
    let length = target.len().min(size);
    unsafe { core::ptr::copy_nonoverlapping(target.as_ptr().cast::<c_char>(), buf, length) };
    Ok(length as isize)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn readlinkat(dirfd: c_int, name: *const c_char, buf: *mut c_char, size: usize) -> isize {
    let read = read_link_at(dirfd, name).and_then(|t| copy_out(t.as_slice(), buf, size));
    read.unwrap_or_else(|e| {
        errno::set(e);
        -1
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn readlink(name: *const c_char, buf: *mut c_char, size: usize) -> isize {
    unsafe { readlinkat(AT_FDCWD, name, buf, size) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn symlinkat(target: *const c_char, dirfd: c_int, name: *const c_char) -> c_int {
    let made = path::wire(target).and_then(|t| {
        let place = Place::at(dirfd, name)?;
        place.directory().symlink(t, place.path()).map_err(Errno::from)
    });
    errno::status(made.map(|()| 0))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn symlink(target: *const c_char, name: *const c_char) -> c_int {
    unsafe { symlinkat(target, AT_FDCWD, name) }
}

const SYMLINK_LIMIT: u32 = 32;

fn next_component(path: &[u8]) -> Option<(&[u8], &[u8])> {
    let start = path.iter().position(|&b| b != b'/')?;
    let rest = &path[start..];
    let end = rest.iter().position(|&b| b == b'/').unwrap_or(rest.len());
    Some((&rest[..end], &rest[end..]))
}

fn drop_last_component(path: &mut Vec<u8>) {
    let keep = path.iter().rposition(|&b| b == b'/').unwrap_or(0);
    path.truncate(keep);
}

pub fn canonical(name: &[u8], cwd: &[u8]) -> Result<Vec<u8>, Errno> {
    let base = directory_of(AT_FDCWD)?;
    let mut resolved: Vec<u8> = match name.first() {
        Some(b'/') => Vec::new(),
        _ => cwd.strip_suffix(b"/").unwrap_or(cwd).to_vec(),
    };
    let mut pending = name.to_vec();
    let mut links = 0;
    while let Some((component, rest)) = next_component(&pending) {
        let rest = rest.to_vec();
        match component {
            b"." => {}
            b".." => drop_last_component(&mut resolved),
            _ => {
                let mut candidate = resolved.clone();
                candidate.push(b'/');
                candidate.extend_from_slice(component);
                let place = Place::within(base, &candidate)?;
                let status = place.directory().status_link(place.path()).map_err(Errno::from)?;
                match status.kind {
                    KIND_SYMLINK => {
                        links += 1;
                        if links > SYMLINK_LIMIT {
                            return Err(Errno(ELOOP));
                        }
                        let target = place.directory().read_link(place.path()).map_err(Errno::from)?;
                        if target.as_slice().first() == Some(&b'/') {
                            resolved.clear();
                        }
                        let mut expanded = target.as_slice().to_vec();
                        expanded.extend_from_slice(&rest);
                        pending = expanded;
                        continue;
                    }
                    KIND_DIRECTORY => resolved = candidate,
                    _ if next_component(&rest).is_some() || rest.ends_with(b"/") => return Err(Errno(ENOTDIR)),
                    _ => resolved = candidate,
                }
            }
        }
        pending = rest;
    }
    if resolved.is_empty() {
        resolved.push(b'/');
    }
    Ok(resolved)
}
