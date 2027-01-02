use alloc::sync::Arc;

use hxfs_volume::{BLOCK, FsError, Kind, Owner, ROOT, Time, Volume};
use hxproto::fs::{Error, Server};
use hxproto::transport::Bulk;
use hxproto::vfs::{self, DirEntry, FsStat, NAME_BYTES, PATH_BYTES, PERMISSION_BITS, Status};
use hxproto::{Bytes, Caller, Cap, time};
use hxrt::println;
use hxrt::sync::Mutex;

use crate::storage::Storage;

type Name = Bytes<NAME_BYTES>;
pub type Mounted = Arc<Mutex<Option<Volume<Storage>>>>;

const SECTORS_PER_BLOCK: u64 = BLOCK as u64 / vfs::BLOCK_BYTES;

pub struct Files {
    pub volume: Mounted,
    pub window: Bulk,
}

fn failure(e: FsError) -> Error {
    match e {
        FsError::NotFound => Error::NotFound,
        FsError::Exists => Error::Exists,
        FsError::NotDirectory => Error::NotDirectory,
        FsError::IsDirectory => Error::IsDirectory,
        FsError::NotEmpty => Error::NotEmpty,
        FsError::NoSpace => Error::NoSpace,
        FsError::NameTooLong => Error::NameTooLong,
        FsError::TooLarge => Error::TooLarge,
        FsError::Invalid => Error::Invalid,
        FsError::NotPermitted => Error::NotPermitted,
        FsError::ReadOnly => Error::ReadOnly,
        FsError::Corrupt | FsError::NotVolume | FsError::TooSmall | FsError::Disk(_) => Error::Io,
    }
}

pub fn now() -> Time {
    stored(time::now())
}

fn stored(t: vfs::Time) -> Time {
    Time {
        seconds: t.seconds,
        nanos: t.nanos,
    }
}

fn wire(t: Time) -> vfs::Time {
    vfs::Time {
        seconds: t.seconds,
        nanos: t.nanos,
    }
}

impl Files {
    fn with<R>(&self, action: impl FnOnce(&mut Volume<Storage>) -> Result<R, FsError>) -> Result<R, Error> {
        let mut guard = self.volume.lock();
        let volume = guard.as_mut().ok_or(Error::Absent)?;
        volume.set_time(now());
        let healthy = !volume.is_failed();
        let result = action(volume);
        if healthy && volume.is_failed() {
            println!("hxfs: a write failed, the volume is read-only now");
        }
        result.map_err(failure)
    }
}

impl Server for Files {
    fn root(&mut self, _: &Caller) -> Result<u64, Error> {
        self.with(|_| Ok(ROOT))
    }

    fn usage(&mut self, _: &Caller) -> Result<FsStat, Error> {
        self.with(|v| {
            let usage = v.usage();
            Ok(FsStat {
                block_size: BLOCK as u32,
                blocks: usage.blocks,
                free: usage.free,
                files: usage.files + usage.free,
                free_files: usage.free,
                read_only: v.is_failed(),
            })
        })
    }

    fn attributes(&mut self, _: &Caller, node: u64) -> Result<Status, Error> {
        self.with(|v| {
            let inode = v.inode(node)?;
            Ok(Status {
                device: 0,
                inode: node,
                kind: inode.kind as u8,
                mode: inode.mode,
                links: inode.links,
                size: inode.size,
                blocks: inode.blocks.saturating_mul(SECTORS_PER_BLOCK),
                uid: inode.owner.uid,
                gid: inode.owner.gid,
                accessed: wire(inode.accessed),
                modified: wire(inode.modified),
                changed: wire(inode.changed),
                version: inode.version,
            })
        })
    }

    fn lookup(&mut self, _: &Caller, dir: u64, name: Name) -> Result<u64, Error> {
        self.with(|v| v.lookup(dir, name.as_slice()))
    }

    fn parent(&mut self, _: &Caller, dir: u64) -> Result<u64, Error> {
        self.with(|v| v.parent(dir))
    }

    fn entry(&mut self, _: &Caller, dir: u64, cookie: u64) -> Result<Option<DirEntry>, Error> {
        self.with(|v| {
            let Some(entry) = v.entry(dir, cookie)? else {
                return Ok(None);
            };
            Ok(Some(DirEntry {
                inode: entry.node,
                kind: entry.kind as u8,
                name: Bytes::from_slice(&entry.name).ok_or(FsError::Corrupt)?,
                next: entry.next,
            }))
        })
    }

    fn window_page(&mut self, _: &Caller, index: u8) -> Result<Cap, Error> {
        self.window.page(index).map(Cap::Slot).ok_or(Error::Invalid)
    }

    fn read(&mut self, _: &Caller, node: u64, offset: u64, count: u32) -> Result<u32, Error> {
        let mut guard = self.volume.lock();
        let volume = guard.as_mut().ok_or(Error::Absent)?;
        let window = self.window.bytes_mut();
        let count = window.len().min(count as usize);
        volume
            .read(node, offset, &mut window[..count])
            .map(|n| n as u32)
            .map_err(failure)
    }

    fn write(&mut self, _: &Caller, node: u64, offset: u64, count: u32) -> Result<u32, Error> {
        let data = self.window.bytes().get(..count as usize).ok_or(Error::Invalid)?;
        self.with(|v| v.write(node, offset, data).map(|n| n as u32))
    }

    fn truncate(&mut self, _: &Caller, node: u64, length: u64) -> Result<(), Error> {
        self.with(|v| v.truncate(node, length))
    }

    fn create(
        &mut self,
        _: &Caller,
        dir: u64,
        name: Name,
        kind: u8,
        mode: u16,
        uid: u32,
        gid: u32,
    ) -> Result<u64, Error> {
        let kind = Kind::from_wire(kind).ok_or(Error::Invalid)?;
        self.with(|v| v.create(dir, name.as_slice(), kind, mode & PERMISSION_BITS, Owner { uid, gid }))
    }

    fn symlink(
        &mut self,
        _: &Caller,
        dir: u64,
        name: Name,
        target: Bytes<PATH_BYTES>,
        uid: u32,
        gid: u32,
    ) -> Result<u64, Error> {
        self.with(|v| v.symlink(dir, name.as_slice(), target.as_slice(), Owner { uid, gid }))
    }

    fn link(&mut self, _: &Caller, dir: u64, name: Name, node: u64) -> Result<(), Error> {
        self.with(|v| v.hard_link(dir, name.as_slice(), node))
    }

    fn set_times(
        &mut self,
        _: &Caller,
        node: u64,
        accessed: Option<vfs::Time>,
        modified: Option<vfs::Time>,
    ) -> Result<(), Error> {
        self.with(|v| v.set_times(node, accessed.map(stored), modified.map(stored)))
    }

    fn set_mode(&mut self, _: &Caller, node: u64, mode: u16) -> Result<(), Error> {
        self.with(|v| v.set_mode(node, mode & PERMISSION_BITS))
    }

    fn set_owner(&mut self, _: &Caller, node: u64, uid: u32, gid: u32, mode: u16) -> Result<(), Error> {
        self.with(|v| v.set_owner(node, Owner { uid, gid }, mode & PERMISSION_BITS))
    }

    fn remove(&mut self, _: &Caller, dir: u64, name: Name) -> Result<(), Error> {
        self.with(|v| v.remove(dir, name.as_slice()))
    }

    fn rename(&mut self, _: &Caller, from_dir: u64, from: Name, to_dir: u64, to: Name) -> Result<(), Error> {
        self.with(|v| v.rename(from_dir, from.as_slice(), to_dir, to.as_slice()))
    }

    fn sync(&mut self, _: &Caller) -> Result<(), Error> {
        self.with(Volume::commit)
    }

    fn release(&mut self, _: &Caller) -> Result<(), Error> {
        self.with(Volume::commit)?;
        *self.volume.lock() = None;
        println!("hxfs: the volume is released");
        Ok(())
    }

    fn pin(&mut self, _: &Caller, node: u64) -> Result<(), Error> {
        self.with(|v| {
            v.pin(node);
            Ok(())
        })
    }

    fn unpin(&mut self, _: &Caller, node: u64) -> Result<(), Error> {
        self.with(|v| v.unpin(node))
    }
}
