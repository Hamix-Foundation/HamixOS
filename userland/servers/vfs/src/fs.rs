use hxproto::Bytes;
use hxproto::vfs::{
    BLOCK_BYTES, Error, FsStat, KIND_CHARACTER, KIND_DIRECTORY, KIND_FIFO, KIND_FILE, KIND_SOCKET, KIND_SYMLINK,
    NAME_BYTES, Time,
};

use hxrt::sys::abi::CPtr;

use crate::clock::Times;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NodeId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
    Character,
    Fifo,
    Socket,
    Symlink,
}

impl Kind {
    pub const fn wire(self) -> u8 {
        match self {
            Self::File => KIND_FILE,
            Self::Directory => KIND_DIRECTORY,
            Self::Character => KIND_CHARACTER,
            Self::Fifo => KIND_FIFO,
            Self::Socket => KIND_SOCKET,
            Self::Symlink => KIND_SYMLINK,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Owner {
    pub uid: u32,
    pub gid: u32,
}

impl Owner {
    pub const ROOT: Self = Self { uid: 0, gid: 0 };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attributes {
    pub kind: Kind,
    pub mode: u16,
    pub owner: Owner,
    pub links: u32,
    pub size: u64,
    pub stored: u64,
    pub times: Times,
    pub version: u64,
}

impl Attributes {
    pub const fn blocks(&self) -> u64 {
        self.stored.div_ceil(BLOCK_BYTES)
    }
}

pub type Name = Bytes<NAME_BYTES>;

#[derive(Clone, Copy, Debug)]
pub struct Entry {
    pub name: Name,
    pub node: NodeId,
    pub kind: Kind,
    pub next: u64,
}

pub trait FileSystem {
    fn root(&self) -> NodeId;
    fn attributes(&self, node: NodeId) -> Result<Attributes, Error>;
    fn lookup(&self, dir: NodeId, name: &[u8]) -> Result<NodeId, Error>;
    fn parent(&self, dir: NodeId) -> Result<NodeId, Error>;
    fn entry(&self, dir: NodeId, cookie: u64) -> Result<Option<Entry>, Error>;
    fn read(&self, node: NodeId, offset: u64, buf: &mut [u8]) -> Result<usize, Error>;
    fn usage(&self) -> FsStat;
    fn kind_name(&self) -> &'static str;

    fn write(&mut self, _node: NodeId, _offset: u64, _data: &[u8]) -> Result<usize, Error> {
        Err(Error::ReadOnly)
    }

    fn truncate(&mut self, _node: NodeId, _length: u64) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }

    fn create(&mut self, _dir: NodeId, _name: &[u8], _kind: Kind, _mode: u16, _owner: Owner) -> Result<NodeId, Error> {
        Err(Error::ReadOnly)
    }

    fn symlink(&mut self, _dir: NodeId, _name: &[u8], _target: &[u8], _owner: Owner) -> Result<NodeId, Error> {
        Err(Error::ReadOnly)
    }

    fn hard_link(&mut self, _dir: NodeId, _name: &[u8], _node: NodeId) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }

    fn set_times(&mut self, _node: NodeId, _accessed: Option<Time>, _modified: Option<Time>) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }

    fn set_mode(&mut self, _node: NodeId, _mode: u16) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }

    fn set_owner(&mut self, _node: NodeId, _owner: Owner, _mode: u16) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }

    fn remove(&mut self, _dir: NodeId, _name: &[u8]) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }

    fn rename(&mut self, _from_dir: NodeId, _from: &[u8], _to_dir: NodeId, _to: &[u8]) -> Result<(), Error> {
        Err(Error::ReadOnly)
    }

    fn lend_page(&mut self, _node: NodeId, _index: u64, _writable: bool) -> Result<CPtr, Error> {
        Err(Error::NotMappable)
    }

    fn seals(&self, _node: NodeId) -> Result<u8, Error> {
        Err(Error::Invalid)
    }

    fn add_seals(&mut self, _node: NodeId, _seals: u8) -> Result<(), Error> {
        Err(Error::Invalid)
    }

    fn permit_seals(&mut self, _node: NodeId) -> Result<(), Error> {
        Err(Error::Invalid)
    }

    fn hold_size(&mut self, _node: NodeId) -> Result<(), Error> {
        Err(Error::Invalid)
    }

    fn sync(&mut self, _node: NodeId) -> Result<(), Error> {
        Ok(())
    }

    fn pin(&mut self, _node: NodeId) {}

    fn unpin(&mut self, _node: NodeId) {}
}

pub fn valid_name(name: &[u8]) -> Result<(), Error> {
    if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') || name.contains(&0) {
        return Err(Error::Invalid);
    }
    if name.len() > NAME_BYTES {
        return Err(Error::NameTooLong);
    }
    Ok(())
}
