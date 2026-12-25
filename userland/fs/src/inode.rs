use alloc::vec::Vec;

use crate::FsError;
use crate::codec::{Reader, Writer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File = 1,
    Directory = 2,
    Socket = 5,
    Symlink = 6,
}

impl Kind {
    pub fn from_wire(value: u8) -> Option<Self> {
        [Self::File, Self::Directory, Self::Socket, Self::Symlink]
            .into_iter()
            .find(|&k| k as u8 == value)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Time {
    pub seconds: i64,
    pub nanos: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Owner {
    pub uid: u32,
    pub gid: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inode {
    pub kind: Kind,
    pub mode: u16,
    pub links: u32,
    pub owner: Owner,
    pub size: u64,
    pub blocks: u64,
    pub parent: u64,
    pub version: u64,
    pub accessed: Time,
    pub modified: Time,
    pub changed: Time,
}

impl Inode {
    pub(crate) fn new(kind: Kind, mode: u16, owner: Owner, now: Time) -> Self {
        Self {
            kind,
            mode,
            links: 0,
            owner,
            size: 0,
            blocks: 0,
            parent: 0,
            version: 1,
            accessed: now,
            modified: now,
            changed: now,
        }
    }

    pub(crate) fn touch_change(&mut self, now: Time) {
        self.changed = now;
        self.version = self.version.wrapping_add(1);
    }

    pub(crate) fn touch_content(&mut self, now: Time) {
        self.modified = now;
        self.touch_change(now);
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.u8(self.kind as u8).u8(0).u16(self.mode).u32(self.links);
        w.u32(self.owner.uid).u32(self.owner.gid);
        w.u64(self.size).u64(self.blocks).u64(self.parent).u64(self.version);
        for t in [self.accessed, self.modified, self.changed] {
            w.i64(t.seconds).u32(t.nanos);
        }
        w.0
    }

    pub(crate) fn decode(data: &[u8]) -> Result<Self, FsError> {
        let mut r = Reader(data);
        let kind = Kind::from_wire(r.u8()?).ok_or(FsError::Corrupt)?;
        r.u8()?;
        let (mode, links) = (r.u16()?, r.u32()?);
        let owner = Owner {
            uid: r.u32()?,
            gid: r.u32()?,
        };
        let (size, blocks, parent, version) = (r.u64()?, r.u64()?, r.u64()?, r.u64()?);
        let mut time = || -> Result<Time, FsError> {
            Ok(Time {
                seconds: r.i64()?,
                nanos: r.u32()?,
            })
        };
        Ok(Self {
            kind,
            mode,
            links,
            owner,
            size,
            blocks,
            parent,
            version,
            accessed: time()?,
            modified: time()?,
            changed: time()?,
        })
    }
}
