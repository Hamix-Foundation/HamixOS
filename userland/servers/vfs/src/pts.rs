use alloc::format;

use hxproto::vfs::{Error, FsStat};

use crate::clock::{self, Times};
use crate::fs::{Attributes, Entry, FileSystem, Kind, Name, NodeId, Owner};
use crate::pty::{PTY_LIMIT, Registry};

const ROOT: NodeId = NodeId(1);
const FIRST: u64 = 2;
const DIRECTORY_MODE: u16 = 0o755;
const SLAVE_MODE: u16 = 0o620;
const BLOCK_SIZE: u32 = 4096;

pub struct PtsFs {
    registry: Registry,
    mounted: Times,
}

pub fn index_of(node: NodeId) -> Option<usize> {
    node.0.checked_sub(FIRST).map(|i| i as usize).filter(|&i| i < PTY_LIMIT)
}

const fn node_of(index: usize) -> NodeId {
    NodeId(index as u64 + FIRST)
}

fn parse_index(name: &[u8]) -> Option<usize> {
    let text = core::str::from_utf8(name).ok()?;
    if text.len() > 1 && text.starts_with('0') {
        return None;
    }
    text.parse().ok().filter(|&i| i < PTY_LIMIT)
}

impl PtsFs {
    pub fn new(registry: Registry) -> Self {
        Self {
            registry,
            mounted: Times::all(clock::now()),
        }
    }

    fn owner(&self, index: usize) -> Option<Owner> {
        self.registry.borrow().get(index).copied().flatten()
    }

    fn directory(dir: NodeId) -> Result<(), Error> {
        match dir == ROOT {
            true => Ok(()),
            false => Err(Error::NotDirectory),
        }
    }
}

impl FileSystem for PtsFs {
    fn root(&self) -> NodeId {
        ROOT
    }

    fn attributes(&self, node: NodeId) -> Result<Attributes, Error> {
        let (kind, mode, owner, links) = match node {
            ROOT => (Kind::Directory, DIRECTORY_MODE, Owner::ROOT, 2),
            _ => {
                let owner = index_of(node).and_then(|i| self.owner(i)).ok_or(Error::NotFound)?;
                (Kind::Character, SLAVE_MODE, owner, 1)
            }
        };
        Ok(Attributes {
            kind,
            mode,
            owner,
            links,
            size: 0,
            stored: 0,
            times: self.mounted,
            version: 0,
        })
    }

    fn lookup(&self, dir: NodeId, name: &[u8]) -> Result<NodeId, Error> {
        Self::directory(dir)?;
        parse_index(name)
            .filter(|&i| self.owner(i).is_some())
            .map(node_of)
            .ok_or(Error::NotFound)
    }

    fn parent(&self, dir: NodeId) -> Result<NodeId, Error> {
        Self::directory(dir).map(|_| ROOT)
    }

    fn entry(&self, dir: NodeId, cookie: u64) -> Result<Option<Entry>, Error> {
        Self::directory(dir)?;
        let registry = self.registry.borrow();
        let found = (cookie as usize..PTY_LIMIT).find(|&i| registry[i].is_some());
        let Some(index) = found else {
            return Ok(None);
        };
        Ok(Some(Entry {
            name: Name::from_slice(format!("{index}").as_bytes()).ok_or(Error::NameTooLong)?,
            node: node_of(index),
            kind: Kind::Character,
            next: index as u64 + 1,
        }))
    }

    fn read(&self, _: NodeId, _: u64, _: &mut [u8]) -> Result<usize, Error> {
        Err(Error::Invalid)
    }

    fn kind_name(&self) -> &'static str {
        "ptyfs"
    }

    fn usage(&self) -> FsStat {
        FsStat {
            block_size: BLOCK_SIZE,
            blocks: 0,
            free: 0,
            files: PTY_LIMIT as u64 + 1,
            free_files: 0,
            read_only: false,
        }
    }
}
