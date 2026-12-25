use alloc::string::String;
use alloc::vec::Vec;

use hxproto::Bytes;
use hxproto::vfs::{self, DIRECTORY, KIND_DIRECTORY, NAME_BYTES, PATH_BYTES, READ};
use hxrt::sys::abi::CPtr;

use crate::errno::{ENAMETOOLONG, ENOENT, Errno};
use crate::state;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    device: u64,
    inode: u64,
}

fn identity_of(stat: vfs::Stat) -> Identity {
    Identity {
        device: stat.device,
        inode: stat.inode,
    }
}

fn wire(name: &[u8]) -> Result<Bytes<PATH_BYTES>, Errno> {
    Bytes::from_slice(name).ok_or(Errno(ENAMETOOLONG))
}

fn parent_of(directory: CPtr) -> Result<CPtr, Errno> {
    let opened = state::file(directory).open(wire(b"..")?, READ | DIRECTORY, 0)?;
    Ok(vfs::handle(opened).map_err(Errno::from)?.endpoint().0)
}

fn name_in(parent: CPtr, child: Identity) -> Result<Bytes<NAME_BYTES>, Errno> {
    let dir = state::file(parent);
    let mut cookie = 0;
    while let Some(entry) = dir.read_dir(cookie)? {
        cookie = entry.next;
        let name = entry.name.as_slice();
        if entry.kind != KIND_DIRECTORY || name == b"." || name == b".." {
            continue;
        }
        if dir.stat_at(wire(name)?).map(identity_of) == Ok(child) {
            return Ok(entry.name);
        }
    }
    Err(Errno(ENOENT))
}

fn climb(root: Identity, start: CPtr) -> Result<Vec<Bytes<NAME_BYTES>>, Errno> {
    let mut names = Vec::new();
    let mut current = start;
    let mut here = identity_of(state::file(current).stat()?);
    while here != root {
        let parent = parent_of(current);
        if current != start {
            state::release(current);
        }
        let parent = parent?;
        let found = name_in(parent, here);
        let parent_identity = state::file(parent).stat().map(identity_of).map_err(Errno::from);
        current = parent;
        let (name, above) = match (found, parent_identity) {
            (Ok(n), Ok(a)) => (n, a),
            (Err(e), _) | (_, Err(e)) => {
                state::release(current);
                return Err(e);
            }
        };
        names.push(name);
        here = above;
    }
    if current != start {
        state::release(current);
    }
    Ok(names)
}

pub fn path_of(root: CPtr, directory: CPtr) -> Result<String, Errno> {
    let root = identity_of(state::file(root).stat()?);
    let names = climb(root, directory)?;
    let mut path = String::new();
    for name in names.iter().rev() {
        path.push('/');
        path.push_str(&String::from_utf8_lossy(name.as_slice()));
    }
    if path.is_empty() {
        path.push('/');
    }
    Ok(path)
}

pub fn current_path() -> Result<String, Errno> {
    let (root, cwd) = {
        let mut s = state::lock()?;
        let files = s.files()?;
        if let Some(known) = &files.cwd_path {
            return Ok(known.clone());
        }
        (files.root, files.cwd)
    };
    let path = path_of(root, cwd)?;
    let mut s = state::lock()?;
    let files = s.files()?;
    if files.cwd == cwd {
        files.cwd_path = Some(path.clone());
    }
    Ok(path)
}
