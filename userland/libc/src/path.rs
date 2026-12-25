use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};

use hxproto::Bytes;
use hxproto::vfs::{Client, PATH_BYTES, Route};
use hxrt::sys::abi::CPtr;

use crate::errno::{EFAULT, ENAMETOOLONG, ENOENT, Errno};
use crate::fcntl::directory_of;
use crate::state;

pub fn c_bytes<'a>(text: *const c_char) -> Result<&'a [u8], Errno> {
    if text.is_null() {
        return Err(Errno(EFAULT));
    }
    Ok(unsafe { CStr::from_ptr(text) }.to_bytes())
}

pub fn wire(path: *const c_char) -> Result<Bytes<PATH_BYTES>, Errno> {
    Bytes::from_slice(present(path)?).ok_or(Errno(ENAMETOOLONG))
}

fn present<'a>(path: *const c_char) -> Result<&'a [u8], Errno> {
    let bytes = c_bytes(path)?;
    if bytes.is_empty() {
        return Err(Errno(ENOENT));
    }
    Ok(bytes)
}

pub struct Place {
    base: CPtr,
    route: Route,
}

impl Place {
    pub fn at(dirfd: c_int, name: *const c_char) -> Result<Self, Errno> {
        let bytes = present(name)?;
        Self::within(directory_of(dirfd)?, bytes)
    }

    pub fn named(base: CPtr, name: *const c_char) -> Result<Self, Errno> {
        Self::within(base, present(name)?)
    }

    pub fn within(base: CPtr, path: &[u8]) -> Result<Self, Errno> {
        let route = Route::find(&state::file(base), path)?;
        Ok(Self { base, route })
    }

    pub fn slot(&self) -> CPtr {
        self.route.passage().unwrap_or(self.base)
    }

    pub fn directory(&self) -> Client {
        state::file(self.slot())
    }

    pub fn path(&self) -> Bytes<PATH_BYTES> {
        self.route.path
    }
}

pub fn normalize(base: &str, path: &[u8]) -> String {
    let path = String::from_utf8_lossy(path);
    let mut parts: Vec<&str> = match path.starts_with('/') {
        true => Vec::new(),
        false => base.split('/').filter(|p| !p.is_empty()).collect(),
    };
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    let mut out = String::new();
    for p in &parts {
        out.push('/');
        out.push_str(p);
    }
    if out.is_empty() {
        out.push('/');
    }
    out
}
