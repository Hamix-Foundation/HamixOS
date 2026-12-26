use hxproto::Bytes;
use hxproto::fs::{self, Client, Error as FsError};
use hxproto::transport::Bulk;
use hxproto::vfs::{BLOCK_BYTES, Error, FsStat, Time};
use hxrt::ipc::Endpoint;

use crate::clock::Times;
use crate::fs::{Attributes, Entry, FileSystem, Kind, Name, NodeId, Owner};

const KINDS: [Kind; 4] = [Kind::File, Kind::Directory, Kind::Socket, Kind::Symlink];

pub struct Remote {
    client: Client,
    window: Bulk,
    root: NodeId,
}

fn failure(e: FsError) -> Error {
    match e {
        FsError::NotFound => Error::NotFound,
        FsError::Exists => Error::Exists,
        FsError::NotDirectory => Error::NotDirectory,
        FsError::IsDirectory => Error::IsDirectory,
        FsError::NotEmpty => Error::NotEmpty,
        FsError::ReadOnly => Error::ReadOnly,
        FsError::NoSpace | FsError::TooLarge => Error::NoSpace,
        FsError::NameTooLong => Error::NameTooLong,
        FsError::Invalid => Error::Invalid,
        FsError::NotPermitted => Error::NotPermitted,
        _ => Error::Io,
    }
}

fn wire_name(name: &[u8]) -> Result<Name, Error> {
    crate::fs::valid_name(name)?;
    Bytes::from_slice(name).ok_or(Error::NameTooLong)
}

fn kind(wire: u8) -> Result<Kind, Error> {
    KINDS.into_iter().find(|k| k.wire() == wire).ok_or(Error::Io)
}

impl Remote {
    pub fn connect() -> Option<Self> {
        let client = Client::connect(Endpoint(hxrt::lookup(fs::SERVICE)?)).ok()?;
        let root = NodeId(client.root().ok()?);
        let window = Bulk::receive_shared(|index| client.window_page(index)).ok()?;
        Some(Self { client, window, root })
    }

    pub fn connect_at(path: &[&[u8]]) -> Option<Self> {
        let mut volume = Self::connect()?;
        volume.root = path
            .iter()
            .try_fold(volume.root, |dir, name| volume.lookup(dir, name).ok())?;
        volume.pin(volume.root);
        Some(volume)
    }
}

impl FileSystem for Remote {
    fn root(&self) -> NodeId {
        self.root
    }

    fn attributes(&self, node: NodeId) -> Result<Attributes, Error> {
        let status = self.client.attributes(node.0).map_err(failure)?;
        Ok(Attributes {
            kind: kind(status.kind)?,
            mode: status.mode,
            owner: Owner {
                uid: status.uid,
                gid: status.gid,
            },
            links: status.links,
            size: status.size,
            stored: status.blocks.saturating_mul(BLOCK_BYTES),
            times: Times {
                accessed: status.accessed,
                modified: status.modified,
                changed: status.changed,
            },
            version: status.version,
        })
    }

    fn lookup(&self, dir: NodeId, name: &[u8]) -> Result<NodeId, Error> {
        let name = Bytes::from_slice(name).ok_or(Error::NameTooLong)?;
        self.client.lookup(dir.0, name).map(NodeId).map_err(failure)
    }

    fn parent(&self, dir: NodeId) -> Result<NodeId, Error> {
        self.client.parent(dir.0).map(NodeId).map_err(failure)
    }

    fn entry(&self, dir: NodeId, cookie: u64) -> Result<Option<Entry>, Error> {
        let Some(found) = self.client.entry(dir.0, cookie).map_err(failure)? else {
            return Ok(None);
        };
        Ok(Some(Entry {
            name: found.name,
            node: NodeId(found.inode),
            kind: kind(found.kind)?,
            next: found.next,
        }))
    }

    fn read(&self, node: NodeId, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let window = self.window.bytes();
        let wanted = buf.len().min(window.len());
        let got = self.client.read(node.0, offset, wanted as u32).map_err(failure)? as usize;
        let data = window.get(..got).filter(|_| got <= wanted).ok_or(Error::Io)?;
        buf[..got].copy_from_slice(data);
        Ok(got)
    }

    fn kind_name(&self) -> &'static str {
        "hxfs"
    }

    fn usage(&self) -> FsStat {
        self.client.usage().unwrap_or_default()
    }

    fn write(&mut self, node: NodeId, offset: u64, data: &[u8]) -> Result<usize, Error> {
        let window = self.window.bytes_mut();
        let count = data.len().min(window.len());
        window[..count].copy_from_slice(&data[..count]);
        let written = self.client.write(node.0, offset, count as u32).map_err(failure)? as usize;
        (written <= count).then_some(written).ok_or(Error::Io)
    }

    fn truncate(&mut self, node: NodeId, length: u64) -> Result<(), Error> {
        self.client.truncate(node.0, length).map_err(failure)
    }

    fn create(&mut self, dir: NodeId, name: &[u8], kind: Kind, mode: u16, owner: Owner) -> Result<NodeId, Error> {
        self.client
            .create(dir.0, wire_name(name)?, kind.wire(), mode, owner.uid, owner.gid)
            .map(NodeId)
            .map_err(failure)
    }

    fn symlink(&mut self, dir: NodeId, name: &[u8], target: &[u8], owner: Owner) -> Result<NodeId, Error> {
        let target = Bytes::from_slice(target).ok_or(Error::NameTooLong)?;
        self.client
            .symlink(dir.0, wire_name(name)?, target, owner.uid, owner.gid)
            .map(NodeId)
            .map_err(failure)
    }

    fn hard_link(&mut self, dir: NodeId, name: &[u8], node: NodeId) -> Result<(), Error> {
        self.client.link(dir.0, wire_name(name)?, node.0).map_err(failure)
    }

    fn set_times(&mut self, node: NodeId, accessed: Option<Time>, modified: Option<Time>) -> Result<(), Error> {
        self.client.set_times(node.0, accessed, modified).map_err(failure)
    }

    fn set_mode(&mut self, node: NodeId, mode: u16) -> Result<(), Error> {
        self.client.set_mode(node.0, mode).map_err(failure)
    }

    fn set_owner(&mut self, node: NodeId, owner: Owner, mode: u16) -> Result<(), Error> {
        self.client
            .set_owner(node.0, owner.uid, owner.gid, mode)
            .map_err(failure)
    }

    fn remove(&mut self, dir: NodeId, name: &[u8]) -> Result<(), Error> {
        self.client.remove(dir.0, wire_name(name)?).map_err(failure)
    }

    fn rename(&mut self, from_dir: NodeId, from: &[u8], to_dir: NodeId, to: &[u8]) -> Result<(), Error> {
        self.client
            .rename(from_dir.0, wire_name(from)?, to_dir.0, wire_name(to)?)
            .map_err(failure)
    }

    fn sync(&mut self, _: NodeId) -> Result<(), Error> {
        self.client.sync().map_err(failure)
    }

    fn pin(&mut self, node: NodeId) {
        let _ = self.client.pin(node.0);
    }

    fn unpin(&mut self, node: NodeId) {
        let _ = self.client.unpin(node.0);
    }
}
