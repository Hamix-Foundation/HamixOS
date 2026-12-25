use hxproto::vfs::{Error, FsStat};

use crate::clock::{self, Times};
use crate::fs::{Attributes, Entry, FileSystem, Kind, Name, NodeId, Owner};

const ROOT: NodeId = NodeId(1);
const DIRECTORY_MODE: u16 = 0o555;
const DEVICE_MODE: u16 = 0o666;
const BLOCK_SIZE: u32 = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Device {
    Null,
    Zero,
    Full,
    PtyMaster,
    Random,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Device(Device),
    Directory,
}

const ITEMS: [(&[u8], Item); 8] = [
    (b"null", Item::Device(Device::Null)),
    (b"zero", Item::Device(Device::Zero)),
    (b"ptmx", Item::Device(Device::PtyMaster)),
    (b"pts", Item::Directory),
    (b"shm", Item::Directory),
    (b"random", Item::Device(Device::Random)),
    (b"urandom", Item::Device(Device::Random)),
    (b"full", Item::Device(Device::Full)),
];

pub const PTY_MASTER: NodeId = node_of(2);

const fn node_of(index: usize) -> NodeId {
    NodeId(index as u64 + 2)
}

pub struct DevFs {
    mounted: Times,
}

impl DevFs {
    pub fn new() -> Self {
        Self {
            mounted: Times::all(clock::now()),
        }
    }

    fn item(node: NodeId) -> Result<Item, Error> {
        if node == ROOT {
            return Ok(Item::Directory);
        }
        let index = node.0.checked_sub(2).ok_or(Error::NotFound)?;
        ITEMS.get(index as usize).map(|&(_, item)| item).ok_or(Error::NotFound)
    }

    fn device(node: NodeId) -> Result<Device, Error> {
        match Self::item(node)? {
            Item::Device(d) => Ok(d),
            Item::Directory => Err(Error::IsDirectory),
        }
    }

    fn directory(node: NodeId) -> Result<(), Error> {
        match Self::item(node)? {
            Item::Directory => Ok(()),
            Item::Device(_) => Err(Error::NotDirectory),
        }
    }

    fn kind_of(item: Item) -> Kind {
        match item {
            Item::Device(_) => Kind::Character,
            Item::Directory => Kind::Directory,
        }
    }
}

impl FileSystem for DevFs {
    fn root(&self) -> NodeId {
        ROOT
    }

    fn attributes(&self, node: NodeId) -> Result<Attributes, Error> {
        let (kind, mode, links) = match Self::item(node)? {
            Item::Directory => (Kind::Directory, DIRECTORY_MODE, 2),
            Item::Device(_) => (Kind::Character, DEVICE_MODE, 1),
        };
        Ok(Attributes {
            kind,
            mode,
            owner: Owner::ROOT,
            links,
            size: 0,
            stored: 0,
            times: self.mounted,
            version: 0,
        })
    }

    fn lookup(&self, dir: NodeId, name: &[u8]) -> Result<NodeId, Error> {
        Self::directory(dir)?;
        if dir != ROOT {
            return Err(Error::NotFound);
        }
        ITEMS
            .iter()
            .position(|&(n, _)| n == name)
            .map(node_of)
            .ok_or(Error::NotFound)
    }

    fn parent(&self, dir: NodeId) -> Result<NodeId, Error> {
        Self::directory(dir).map(|_| ROOT)
    }

    fn entry(&self, dir: NodeId, cookie: u64) -> Result<Option<Entry>, Error> {
        Self::directory(dir)?;
        let found = ITEMS.get(cookie as usize).filter(|_| dir == ROOT);
        let Some(&(name, item)) = found else {
            return Ok(None);
        };
        Ok(Some(Entry {
            name: Name::from_slice(name).ok_or(Error::NameTooLong)?,
            node: node_of(cookie as usize),
            kind: Self::kind_of(item),
            next: cookie + 1,
        }))
    }

    fn read(&self, node: NodeId, _: u64, buf: &mut [u8]) -> Result<usize, Error> {
        match Self::device(node)? {
            Device::Null => Ok(0),
            Device::PtyMaster => Err(Error::Invalid),
            Device::Zero | Device::Full => {
                buf.fill(0);
                Ok(buf.len())
            }
            Device::Random => {
                hxrt::random::fill(buf);
                Ok(buf.len())
            }
        }
    }

    fn kind_name(&self) -> &'static str {
        "devfs"
    }

    fn usage(&self) -> FsStat {
        FsStat {
            block_size: BLOCK_SIZE,
            blocks: 0,
            free: 0,
            files: ITEMS.len() as u64 + 1,
            free_files: 0,
            read_only: false,
        }
    }

    fn write(&mut self, node: NodeId, _: u64, data: &[u8]) -> Result<usize, Error> {
        match Self::device(node)? {
            Device::Full => return Err(Error::NoSpace),
            Device::Random => hxrt::random::absorb(data),
            Device::Null | Device::Zero | Device::PtyMaster => {}
        }
        Ok(data.len())
    }

    fn truncate(&mut self, node: NodeId, _: u64) -> Result<(), Error> {
        Self::device(node).map(|_| ())
    }
}
