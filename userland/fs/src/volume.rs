use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use crate::checksum::crc32c;
use crate::codec::{Reader, Writer};
use crate::disk::{BLOCK, Disk};
use crate::hash::siphash;
use crate::inode::{Inode, Kind, Owner, Time};
use crate::space::{Area, Space};
use crate::store::{Key, MAX_VALUE, Store};
use crate::superblock::{Identity, RING_SLOTS, RING_START, Superblock, candidates};
use crate::{DiskError, FsError};

pub const ROOT: u64 = 1;
pub const NAME_LIMIT: usize = 255;
pub const TARGET_LIMIT: usize = INLINE_LIMIT;

pub const ORPHANS: u64 = 0;
pub const INODE: u8 = 1;
const INLINE: u8 = 2;
pub const EXTENT: u8 = 3;
pub const ENTRY: u8 = 4;
const ORPHAN: u8 = 5;

const INLINE_LIMIT: usize = 1024;
const EXTENT_BLOCKS: usize = 128;
const FILE_LIMIT: u64 = 1 << 50;
const BLOCK_BYTES: u64 = BLOCK as u64;
const PENDING_LIMIT: usize = 256;
const FRESH_LIMIT: usize = 8192;
const DIRTY_NODES_LIMIT: usize = 256;
const CACHED_INODES: usize = 1024;
const RESERVE_PER_INODE: u64 = 4;
const HASH_MASK: u64 = 0x3fff_ffff_ffff_fff0;
const BUCKET_LIMIT: usize = 16;
const SYMLINK_MODE: u16 = 0o777;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: Vec<u8>,
    pub node: u64,
    pub kind: Kind,
    pub next: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Usage {
    pub blocks: u64,
    pub free: u64,
    pub files: u64,
}

pub struct Extent {
    pub first: u64,
    pub sums: Vec<u32>,
}

impl Extent {
    fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.u64(self.first);
        for &sum in &self.sums {
            w.u32(sum);
        }
        w.0
    }

    pub fn at(key: Key, value: &[u8]) -> Result<Self, FsError> {
        let mut r = Reader(value);
        let first = r.u64()?;
        let (sums, rest) = r.0.as_chunks::<4>();
        let endless = first.checked_add(sums.len() as u64).is_none();
        if sums.is_empty() || !rest.is_empty() || sums.len() > EXTENT_BLOCKS || key.offset > FILE_LIMIT || endless {
            return Err(FsError::Corrupt);
        }
        Ok(Self {
            first,
            sums: sums.iter().map(|s| u32::from_le_bytes(*s)).collect(),
        })
    }

    fn blocks(&self) -> u64 {
        self.sums.len() as u64
    }
}

pub mod bucket {
    use super::{Entry, FsError, Kind, Reader, Vec, Writer};

    pub fn decode(value: &[u8]) -> Result<Vec<Entry>, FsError> {
        let mut r = Reader(value);
        let mut entries = Vec::new();
        while !r.0.is_empty() {
            let node = r.u64()?;
            let kind = Kind::from_wire(r.u8()?).ok_or(FsError::Corrupt)?;
            let length = usize::from(r.u8()?);
            entries.push(Entry {
                name: r.bytes(length)?.into(),
                node,
                kind,
                next: 0,
            });
        }
        Ok(entries)
    }

    pub fn encode(entries: &[Entry]) -> Vec<u8> {
        let mut w = Writer::default();
        for e in entries {
            w.u64(e.node).u8(e.kind as u8).u8(e.name.len() as u8).bytes(&e.name);
        }
        w.0
    }
}

struct Cached {
    inode: Inode,
    dirty: bool,
}

pub struct Volume<D> {
    pub(crate) store: Store<D>,
    identity: Identity,
    next_object: u64,
    files: u64,
    inodes: BTreeMap<u64, Cached>,
    pending: BTreeMap<(u64, u64), Box<[u8]>>,
    pins: BTreeMap<u64, u32>,
    now: Time,
    changed: bool,
    failed: bool,
}

fn valid_name(name: &[u8]) -> Result<(), FsError> {
    if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') || name.contains(&0) {
        return Err(FsError::Invalid);
    }
    match name.len() <= NAME_LIMIT {
        true => Ok(()),
        false => Err(FsError::NameTooLong),
    }
}

fn zeroed() -> Box<[u8]> {
    alloc::vec![0; BLOCK].into_boxed_slice()
}

impl<D: Disk> Volume<D> {
    pub fn format(mut disk: D, identity: Identity, now: Time) -> Result<Self, FsError> {
        let space = Space::format(&mut disk)?;
        let empty = zeroed();
        for slot in RING_START..RING_START + RING_SLOTS {
            disk.write(slot, &empty)?;
        }
        let mut volume = Self::over(Store::new(disk, space, None, 0), identity, ROOT + 1, 1);
        volume.now = now;
        let mut root = Inode::new(Kind::Directory, 0o755, Owner::default(), now);
        root.links = 2;
        root.parent = ROOT;
        volume.put(ROOT, root);
        volume.commit()?;
        Ok(volume)
    }

    fn over(store: Store<D>, identity: Identity, next_object: u64, files: u64) -> Self {
        Self {
            store,
            identity,
            next_object,
            files,
            inodes: BTreeMap::new(),
            pending: BTreeMap::new(),
            pins: BTreeMap::new(),
            now: Time::default(),
            changed: false,
            failed: false,
        }
    }

    pub fn mount(mut disk: D) -> Result<Self, FsError> {
        let mut found = candidates(&mut disk)?.into_iter();
        let mut disk = Some(disk);
        let mut last = FsError::NotVolume;
        while let Some(sb) = found.next()
            && let Some(mut device) = disk.take()
        {
            let space = match Space::load(&mut device, sb.blocks, sb.index.clone()) {
                Ok(space) => space,
                Err(e) => {
                    last = e;
                    disk = Some(device);
                    continue;
                }
            };
            let store = Store::new(device, space, Some((sb.root, sb.root_level)), sb.generation);
            let mut volume = Self::over(store, sb.identity, sb.next_object, sb.files);
            match volume.inode(ROOT) {
                Ok(root) if root.kind == Kind::Directory => {
                    volume.drop_orphans()?;
                    return Ok(volume);
                }
                Ok(_) => last = FsError::Corrupt,
                Err(e) => last = e,
            }
            disk = Some(volume.store.disk);
        }
        Err(last)
    }

    pub const fn identity(&self) -> &Identity {
        &self.identity
    }

    pub const fn generation(&self) -> u64 {
        self.store.generation()
    }

    pub const fn healed(&self) -> u64 {
        self.store.healed
    }

    pub const fn is_changed(&self) -> bool {
        self.changed
    }

    pub const fn is_failed(&self) -> bool {
        self.failed
    }

    pub fn set_time(&mut self, now: Time) {
        self.now = now;
    }

    pub fn into_disk(self) -> D {
        self.store.disk
    }

    fn drop_orphans(&mut self) -> Result<(), FsError> {
        let mut from = Some(Key::new(ORPHANS, ORPHAN, 0));
        while let Some(start) = from
            && let Some((key, _)) = self.store.next(start)?
            && (key.object, key.kind) == (ORPHANS, ORPHAN)
        {
            if key.offset == ROOT {
                return Err(FsError::Corrupt);
            }
            self.destroy(key.offset)?;
            from = key.after();
        }
        self.commit()
    }

    fn hard<R>(&mut self, change: impl FnOnce(&mut Self) -> Result<R, FsError>) -> Result<R, FsError> {
        self.changed = true;
        let result = change(self);
        if matches!(result, Err(FsError::Corrupt | FsError::Disk(_) | FsError::NoSpace)) {
            self.failed = true;
        }
        result
    }

    fn writable(&self) -> Result<(), FsError> {
        match self.failed {
            true => Err(FsError::ReadOnly),
            false => Ok(()),
        }
    }

    fn room(&self) -> u64 {
        let taken = self.store.space.reserve() + self.pending.len() as u64;
        self.store.space.free().saturating_sub(taken)
    }

    fn make_room(&mut self, blocks: u64) -> Result<(), FsError> {
        self.writable()?;
        if self.room() < blocks && (self.store.space.has_released() || !self.pending.is_empty()) {
            self.commit()?;
        }
        match self.room() < blocks {
            true => Err(FsError::NoSpace),
            false => Ok(()),
        }
    }

    fn settle(&mut self) -> Result<(), FsError> {
        if self.pending.len() >= PENDING_LIMIT {
            self.hard(Self::flush_pending)?;
        }
        let busy = self.store.dirty_nodes() >= DIRTY_NODES_LIMIT || self.store.space.fresh() >= FRESH_LIMIT;
        let changed = self.inodes.values().filter(|c| c.dirty).count() as u64;
        if busy || changed * RESERVE_PER_INODE >= self.store.space.reserve() {
            self.commit()?;
        }
        Ok(())
    }

    pub fn commit(&mut self) -> Result<(), FsError> {
        self.writable()?;
        if !self.changed {
            return Ok(());
        }
        self.hard(Self::write_out)?;
        self.changed = false;
        Ok(())
    }

    fn write_out(&mut self) -> Result<(), FsError> {
        self.flush_pending()?;
        for (&id, cached) in self.inodes.iter_mut().filter(|(_, c)| c.dirty) {
            self.store.insert(Key::new(id, INODE, 0), cached.inode.encode())?;
            cached.dirty = false;
        }
        if self.inodes.len() > CACHED_INODES {
            self.inodes.clear();
        }
        let store = &mut self.store;
        store.write_tree()?;
        let index = store.space.commit(&mut store.disk)?;
        let (root, root_level) = store.root().ok_or(FsError::Corrupt)?;
        store.disk.flush()?;
        let sb = Superblock {
            generation: store.generation() + 1,
            blocks: store.space.blocks(),
            next_object: self.next_object,
            files: self.files,
            root,
            root_level,
            identity: self.identity,
            index,
        };
        store.disk.write(sb.slot(), &sb.encode())?;
        store.disk.flush()?;
        store.committed();
        Ok(())
    }

    fn put(&mut self, id: u64, inode: Inode) {
        self.changed = true;
        self.inodes.insert(id, Cached { inode, dirty: true });
    }

    pub fn inode(&mut self, id: u64) -> Result<Inode, FsError> {
        if let Some(cached) = self.inodes.get(&id) {
            return Ok(cached.inode);
        }
        let value = self
            .store
            .get(Key::new(id, INODE, 0))?
            .filter(|_| id != ORPHANS)
            .ok_or(FsError::NotFound)?;
        let inode = Inode::decode(&value)?;
        if self.inodes.len() >= CACHED_INODES {
            self.inodes.retain(|_, c| c.dirty);
        }
        self.inodes.insert(id, Cached { inode, dirty: false });
        Ok(inode)
    }

    fn directory(&mut self, id: u64) -> Result<Inode, FsError> {
        self.inode(id)
            .and_then(|i| (i.kind == Kind::Directory).then_some(i).ok_or(FsError::NotDirectory))
    }

    fn file(&mut self, id: u64) -> Result<Inode, FsError> {
        let inode = self.inode(id)?;
        match inode.kind {
            Kind::File => Ok(inode),
            Kind::Directory => Err(FsError::IsDirectory),
            _ => Err(FsError::Invalid),
        }
    }

    pub fn usage(&self) -> Usage {
        Usage {
            blocks: self.store.space.blocks() - self.store.space.data_start(),
            free: self.room(),
            files: self.files,
        }
    }

    pub fn parent(&mut self, dir: u64) -> Result<u64, FsError> {
        self.directory(dir).map(|i| i.parent)
    }

    fn entry_key(&self, dir: u64, name: &[u8]) -> Key {
        Key::new(dir, ENTRY, siphash(&self.identity.hash_key, name) & HASH_MASK)
    }

    fn entries_at(&mut self, key: Key) -> Result<Vec<Entry>, FsError> {
        self.store.get(key)?.map_or(Ok(Vec::new()), |v| bucket::decode(&v))
    }

    fn find(&mut self, dir: u64, name: &[u8]) -> Result<Option<Entry>, FsError> {
        self.directory(dir)?;
        let entries = self.entries_at(self.entry_key(dir, name))?;
        Ok(entries.into_iter().find(|e| e.name == name))
    }

    pub fn lookup(&mut self, dir: u64, name: &[u8]) -> Result<u64, FsError> {
        self.find(dir, name)?.map(|e| e.node).ok_or(FsError::NotFound)
    }

    pub fn entry(&mut self, dir: u64, cookie: u64) -> Result<Option<Entry>, FsError> {
        self.directory(dir)?;
        let (mut hash, mut index) = (cookie & HASH_MASK, (cookie & !HASH_MASK) as usize);
        while let Some((key, value)) = self.store.next(Key::new(dir, ENTRY, hash))?
            && (key.object, key.kind) == (dir, ENTRY)
        {
            if key.offset & !HASH_MASK != 0 {
                return Err(FsError::Corrupt);
            }
            if key.offset != hash {
                index = 0;
            }
            if let Some(mut entry) = bucket::decode(&value)?.into_iter().nth(index) {
                entry.next = key.offset + index as u64 + 1;
                return Ok(Some(entry));
            }
            hash = key.offset + BUCKET_LIMIT as u64;
            index = 0;
        }
        Ok(None)
    }

    fn is_empty(&mut self, dir: u64) -> Result<bool, FsError> {
        self.entry(dir, 0).map(|e| e.is_none())
    }

    fn check_bucket(&mut self, dir: u64, name: &[u8]) -> Result<(), FsError> {
        let entries = self.entries_at(self.entry_key(dir, name))?;
        let fits = bucket::encode(&entries).len() + NAME_LIMIT + 10 <= MAX_VALUE;
        match fits && entries.len() < BUCKET_LIMIT - 1 {
            true => Ok(()),
            false => Err(FsError::NoSpace),
        }
    }

    fn link(&mut self, dir: u64, name: &[u8], id: u64) -> Result<(), FsError> {
        let (now, mut child) = (self.now, self.inode(id)?);
        let key = self.entry_key(dir, name);
        let mut entries = self.entries_at(key)?;
        entries.push(Entry {
            name: name.into(),
            node: id,
            kind: child.kind,
            next: 0,
        });
        self.store.insert(key, bucket::encode(&entries))?;
        let mut parent = self.directory(dir)?;
        if child.kind == Kind::Directory {
            child.links = child.links.max(2);
            child.parent = dir;
            parent.links = parent.links.saturating_add(1);
        } else {
            child.links = child.links.saturating_add(1);
        }
        child.touch_change(now);
        parent.touch_content(now);
        self.put(id, child);
        self.put(dir, parent);
        Ok(())
    }

    fn unlink(&mut self, dir: u64, name: &[u8]) -> Result<u64, FsError> {
        let now = self.now;
        let key = self.entry_key(dir, name);
        let mut entries = self.entries_at(key)?;
        let at = entries.iter().position(|e| e.name == name).ok_or(FsError::NotFound)?;
        let id = entries.remove(at).node;
        match entries.is_empty() {
            true => self.store.delete(key)?,
            false => self.store.insert(key, bucket::encode(&entries))?,
        }
        let (mut parent, mut child) = (self.directory(dir)?, self.inode(id)?);
        let holder = match child.kind {
            Kind::Directory => &mut parent,
            _ => &mut child,
        };
        holder.links = holder.links.saturating_sub(1);
        child.touch_change(now);
        parent.touch_content(now);
        self.put(id, child);
        self.put(dir, parent);
        Ok(id)
    }

    fn discard(&mut self, dir: u64, name: &[u8]) -> Result<(), FsError> {
        let id = self.unlink(dir, name)?;
        let mut inode = self.inode(id)?;
        if inode.kind == Kind::Directory {
            inode.links = 0;
            self.put(id, inode);
        }
        if inode.links != 0 {
            return Ok(());
        }
        match self.pins.contains_key(&id) {
            true => self.store.insert(Key::new(ORPHANS, ORPHAN, id), Vec::new()),
            false => self.destroy(id),
        }
    }

    fn destroy(&mut self, id: u64) -> Result<(), FsError> {
        self.changed = true;
        if self.store.get(Key::new(id, INODE, 0))?.is_some() || self.inodes.contains_key(&id) {
            self.drop_pending(id, 0);
            self.punch(id, 0, u64::MAX)?;
            self.store.delete(Key::new(id, INLINE, 0))?;
            self.store.delete(Key::new(id, INODE, 0))?;
            self.inodes.remove(&id);
            self.files = self.files.saturating_sub(1);
        }
        self.store.delete(Key::new(ORPHANS, ORPHAN, id))
    }

    fn insert_object(&mut self, dir: u64, name: &[u8], inode: Inode, content: Option<&[u8]>) -> Result<u64, FsError> {
        valid_name(name)?;
        self.make_room(1)?;
        if self.directory(dir)?.links == 0 {
            return Err(FsError::NotFound);
        }
        if self.find(dir, name)?.is_some() {
            return Err(FsError::Exists);
        }
        self.check_bucket(dir, name)?;
        let id = self.hard(|v| {
            let id = v.next_object;
            v.next_object += 1;
            v.files += 1;
            v.put(id, inode);
            if let Some(content) = content {
                v.store.insert(Key::new(id, INLINE, 0), content.into())?;
            }
            v.link(dir, name, id)?;
            Ok(id)
        })?;
        self.settle()?;
        Ok(id)
    }

    pub fn create(&mut self, dir: u64, name: &[u8], kind: Kind, mode: u16, owner: Owner) -> Result<u64, FsError> {
        if kind == Kind::Symlink {
            return Err(FsError::Invalid);
        }
        self.insert_object(dir, name, Inode::new(kind, mode, owner, self.now), None)
    }

    pub fn symlink(&mut self, dir: u64, name: &[u8], target: &[u8], owner: Owner) -> Result<u64, FsError> {
        if target.is_empty() || target.contains(&0) {
            return Err(FsError::Invalid);
        }
        if target.len() > TARGET_LIMIT {
            return Err(FsError::NameTooLong);
        }
        let mut inode = Inode::new(Kind::Symlink, SYMLINK_MODE, owner, self.now);
        inode.size = target.len() as u64;
        self.insert_object(dir, name, inode, Some(target))
    }

    pub fn hard_link(&mut self, dir: u64, name: &[u8], id: u64) -> Result<(), FsError> {
        valid_name(name)?;
        self.make_room(1)?;
        let inode = self.inode(id)?;
        if inode.kind == Kind::Directory {
            return Err(FsError::NotPermitted);
        }
        if inode.links == 0 || self.directory(dir)?.links == 0 {
            return Err(FsError::NotFound);
        }
        if self.find(dir, name)?.is_some() {
            return Err(FsError::Exists);
        }
        self.check_bucket(dir, name)?;
        self.hard(|v| v.link(dir, name, id))?;
        self.settle()
    }

    pub fn remove(&mut self, dir: u64, name: &[u8]) -> Result<(), FsError> {
        valid_name(name)?;
        self.writable()?;
        let child = self.lookup(dir, name)?;
        if self.inode(child)?.kind == Kind::Directory && !self.is_empty(child)? {
            return Err(FsError::NotEmpty);
        }
        self.hard(|v| v.discard(dir, name))?;
        self.settle()
    }

    fn check_replace(&mut self, source: u64, target: u64) -> Result<(), FsError> {
        match (self.inode(source)?.kind, self.inode(target)?.kind) {
            (Kind::Directory, Kind::Directory) if !self.is_empty(target)? => Err(FsError::NotEmpty),
            (Kind::Directory, Kind::Directory) => Ok(()),
            (Kind::Directory, _) => Err(FsError::NotDirectory),
            (_, Kind::Directory) => Err(FsError::IsDirectory),
            _ => Ok(()),
        }
    }

    fn is_ancestor(&mut self, ancestor: u64, mut dir: u64) -> Result<bool, FsError> {
        let mut seen = BTreeSet::new();
        while dir != ancestor {
            if dir == ROOT {
                return Ok(false);
            }
            if !seen.insert(dir) {
                return Err(FsError::Corrupt);
            }
            dir = self.parent(dir)?;
        }
        Ok(true)
    }

    pub fn rename(&mut self, from_dir: u64, from: &[u8], to_dir: u64, to: &[u8]) -> Result<(), FsError> {
        valid_name(from)?;
        valid_name(to)?;
        self.make_room(1)?;
        let source = self.lookup(from_dir, from)?;
        if self.directory(to_dir)?.links == 0 {
            return Err(FsError::NotFound);
        }
        let target = self.find(to_dir, to)?.map(|e| e.node);
        if target == Some(source) {
            return Ok(());
        }
        if let Some(t) = target {
            self.check_replace(source, t)?;
        }
        if self.inode(source)?.kind == Kind::Directory && self.is_ancestor(source, to_dir)? {
            return Err(FsError::Invalid);
        }
        self.check_bucket(to_dir, to)?;
        self.hard(|v| {
            if target.is_some() {
                v.discard(to_dir, to)?;
            }
            let moved = v.unlink(from_dir, from)?;
            v.link(to_dir, to, moved)
        })?;
        self.settle()
    }

    fn change(&mut self, id: u64, edit: impl FnOnce(&mut Inode)) -> Result<(), FsError> {
        self.writable()?;
        let (now, mut inode) = (self.now, self.inode(id)?);
        edit(&mut inode);
        inode.touch_change(now);
        self.put(id, inode);
        self.settle()
    }

    pub fn set_mode(&mut self, id: u64, mode: u16) -> Result<(), FsError> {
        self.change(id, |i| i.mode = mode)
    }

    pub fn set_owner(&mut self, id: u64, owner: Owner, mode: u16) -> Result<(), FsError> {
        self.change(id, |i| {
            i.owner = owner;
            i.mode = mode;
        })
    }

    pub fn set_times(&mut self, id: u64, accessed: Option<Time>, modified: Option<Time>) -> Result<(), FsError> {
        self.change(id, |i| {
            i.accessed = accessed.unwrap_or(i.accessed);
            i.modified = modified.unwrap_or(i.modified);
        })
    }

    pub fn pin(&mut self, id: u64) {
        *self.pins.entry(id).or_default() += 1;
    }

    pub fn unpin(&mut self, id: u64) -> Result<(), FsError> {
        let Some(count) = self.pins.get_mut(&id) else {
            return Ok(());
        };
        *count -= 1;
        if *count > 0 {
            return Ok(());
        }
        self.pins.remove(&id);
        if self.failed || self.inode(id)?.links != 0 {
            return Ok(());
        }
        self.hard(|v| v.destroy(id))?;
        self.settle()
    }

    pub(crate) fn read_verified(&mut self, first: u64, sums: &[u32]) -> Result<Vec<u8>, FsError> {
        if !self.store.space.holds(first, sums.len() as u64) {
            return Err(FsError::Corrupt);
        }
        let mut data = alloc::vec![0; sums.len() * BLOCK];
        self.store.disk.read(first, &mut data)?;
        match data
            .as_chunks::<BLOCK>()
            .0
            .iter()
            .zip(sums)
            .all(|(b, &sum)| crc32c(b) == sum)
        {
            true => Ok(data),
            false => Err(FsError::Disk(DiskError::Io)),
        }
    }

    fn extent_over(&mut self, id: u64, block: u64) -> Result<Option<(u64, Extent)>, FsError> {
        let found = self.store.floor(Key::new(id, EXTENT, block))?;
        let Some((key, value)) = found.filter(|(k, _)| (k.object, k.kind) == (id, EXTENT)) else {
            return Ok(None);
        };
        let extent = Extent::at(key, &value)?;
        Ok((block - key.offset < extent.blocks()).then_some((key.offset, extent)))
    }

    fn stored_run(&mut self, id: u64, block: u64, limit: u64) -> Result<(u64, Option<Vec<u8>>), FsError> {
        if block == 0
            && let Some(mut value) = self.store.get(Key::new(id, INLINE, 0))?
        {
            value.resize(BLOCK, 0);
            return Ok((1, Some(value)));
        }
        if let Some((start, extent)) = self.extent_over(id, block)? {
            let skip = (block - start) as usize;
            let count = (extent.sums.len() - skip).min(limit as usize);
            let data = self.read_verified(extent.first + skip as u64, &extent.sums[skip..skip + count])?;
            return Ok((count as u64, Some(data)));
        }
        let next = self.store.next(Key::new(id, EXTENT, block))?;
        let hole = match next.filter(|(k, _)| (k.object, k.kind) == (id, EXTENT)) {
            Some((k, _)) if k.offset <= block => return Err(FsError::Corrupt),
            Some((k, _)) => (k.offset - block).min(limit),
            None => limit,
        };
        Ok((hole, None))
    }

    pub fn read(&mut self, id: u64, offset: u64, out: &mut [u8]) -> Result<usize, FsError> {
        let inode = self.inode(id)?;
        match inode.kind {
            Kind::File | Kind::Symlink => {}
            Kind::Directory => return Err(FsError::IsDirectory),
            Kind::Socket => return Err(FsError::Invalid),
        }
        if offset >= inode.size {
            return Ok(0);
        }
        let total = (out.len() as u64).min(inode.size - offset) as usize;
        let mut done = 0;
        while done < total {
            let at = offset + done as u64;
            let (block, skip) = (at / BLOCK_BYTES, (at % BLOCK_BYTES) as usize);
            let wanted = ((skip + total - done).div_ceil(BLOCK)) as u64;
            let waiting = self
                .pending
                .range((id, block)..(id, block.saturating_add(wanted)))
                .next();
            let take = match waiting {
                Some((&(_, first), data)) if first == block => {
                    let take = (BLOCK - skip).min(total - done);
                    out[done..done + take].copy_from_slice(&data[skip..skip + take]);
                    take
                }
                other => {
                    let limit = other.map_or(wanted, |(&(_, first), _)| first - block);
                    let (count, data) = self.stored_run(id, block, limit)?;
                    let take = (count as usize * BLOCK - skip).min(total - done);
                    match data {
                        Some(data) => out[done..done + take].copy_from_slice(&data[skip..skip + take]),
                        None => out[done..done + take].fill(0),
                    }
                    take
                }
            };
            done += take;
        }
        Ok(total)
    }

    fn fetch(&mut self, id: u64, block: u64) -> Result<Option<Box<[u8]>>, FsError> {
        self.stored_run(id, block, 1)
            .map(|(_, data)| data.map(Vec::into_boxed_slice))
    }

    pub fn write(&mut self, id: u64, offset: u64, data: &[u8]) -> Result<usize, FsError> {
        let size = self.file(id)?.size;
        if data.is_empty() {
            return Ok(0);
        }
        let end = offset
            .checked_add(data.len() as u64)
            .filter(|&e| e <= FILE_LIMIT)
            .ok_or(FsError::TooLarge)?;
        let (first, last) = (offset / BLOCK_BYTES, (end - 1) / BLOCK_BYTES);
        self.make_room(last - first + 2)?;
        for block in [0, first, last] {
            let start = block * BLOCK_BYTES;
            let whole = offset <= start && end >= start + BLOCK_BYTES;
            let touched = block != 0 || first == 0 || size <= INLINE_LIMIT as u64;
            if !whole && touched && !self.pending.contains_key(&(id, block)) {
                let old = self.fetch(id, block)?;
                if old.is_some() || block == first || block == last {
                    self.pending.insert((id, block), old.unwrap_or_else(zeroed));
                }
            }
        }
        let mut done = 0;
        while done < data.len() {
            let at = offset + done as u64;
            let skip = (at % BLOCK_BYTES) as usize;
            let take = (BLOCK - skip).min(data.len() - done);
            let block = self.pending.entry((id, at / BLOCK_BYTES)).or_insert_with(zeroed);
            block[skip..skip + take].copy_from_slice(&data[done..done + take]);
            done += take;
        }
        let (now, mut inode) = (self.now, self.inode(id)?);
        inode.size = inode.size.max(end);
        inode.touch_content(now);
        self.put(id, inode);
        self.settle()?;
        Ok(data.len())
    }

    pub fn truncate(&mut self, id: u64, length: u64) -> Result<(), FsError> {
        let size = self.file(id)?.size;
        if length > FILE_LIMIT {
            return Err(FsError::TooLarge);
        }
        self.make_room(u64::from(length > size))?;
        let edge = length / BLOCK_BYTES;
        for block in [0, edge] {
            let needed = if block == 0 {
                size <= INLINE_LIMIT as u64
            } else {
                length < size
            };
            let partial = block < length.div_ceil(BLOCK_BYTES);
            if (needed || block == edge)
                && partial
                && !self.pending.contains_key(&(id, block))
                && let Some(old) = self.fetch(id, block)?
            {
                self.pending.insert((id, block), old);
            }
        }
        self.drop_pending(id, length.div_ceil(BLOCK_BYTES));
        if length < size
            && let Some(block) = self.pending.get_mut(&(id, edge))
        {
            block[(length % BLOCK_BYTES) as usize..].fill(0);
        }
        self.hard(|v| {
            v.punch(id, length.div_ceil(BLOCK_BYTES), u64::MAX)?;
            if length == 0 {
                v.store.delete(Key::new(id, INLINE, 0))?;
            }
            let (now, mut inode) = (v.now, v.inode(id)?);
            inode.size = length;
            inode.touch_content(now);
            v.put(id, inode);
            Ok(())
        })?;
        self.settle()
    }

    fn drop_pending(&mut self, id: u64, from: u64) {
        let gone: Vec<(u64, u64)> = self
            .pending
            .range((id, from)..=(id, u64::MAX))
            .map(|(&k, _)| k)
            .collect();
        for key in gone {
            self.pending.remove(&key);
        }
    }

    fn put_extent(&mut self, id: u64, start: u64, extent: &Extent) -> Result<(), FsError> {
        self.store.insert(Key::new(id, EXTENT, start), extent.encode())
    }

    fn punch(&mut self, id: u64, start: u64, count: u64) -> Result<(), FsError> {
        let end = start.saturating_add(count);
        let mut freed = 0;
        let mut from = self.extent_over(id, start)?.map_or(start, |(at, _)| at);
        while from < end
            && let Some((key, value)) = self.store.next(Key::new(id, EXTENT, from))?
            && (key.object, key.kind) == (id, EXTENT)
            && key.offset < end
        {
            let extent = Extent::at(key, &value)?;
            let stop = key.offset + extent.blocks();
            let (cut, rest) = (start.max(key.offset), end.min(stop));
            let (head, tail) = ((cut - key.offset) as usize, (rest - key.offset) as usize);
            self.store.delete(key)?;
            let store = &mut self.store;
            store
                .space
                .release(&mut store.disk, extent.first + head as u64, rest - cut)?;
            freed += rest - cut;
            if head > 0 {
                let kept = Extent {
                    first: extent.first,
                    sums: extent.sums[..head].into(),
                };
                self.put_extent(id, key.offset, &kept)?;
            }
            if rest < stop {
                let kept = Extent {
                    first: extent.first + tail as u64,
                    sums: extent.sums[tail..].into(),
                };
                self.put_extent(id, rest, &kept)?;
            }
            from = stop;
        }
        if freed > 0 {
            let mut inode = self.inode(id)?;
            inode.blocks = inode.blocks.saturating_sub(freed);
            self.put(id, inode);
        }
        Ok(())
    }

    fn add_extent(&mut self, id: u64, start: u64, mut extent: Extent) -> Result<(), FsError> {
        let mut inode = self.inode(id)?;
        inode.blocks = inode.blocks.saturating_add(extent.blocks());
        self.put(id, inode);
        if let Some(before) = start.checked_sub(1)
            && let Some((at, previous)) = self.extent_over(id, before)?
            && previous.first + previous.blocks() == extent.first
            && previous.sums.len() + extent.sums.len() <= EXTENT_BLOCKS
        {
            let mut sums = previous.sums;
            sums.append(&mut extent.sums);
            let joined = Extent {
                first: previous.first,
                sums,
            };
            return self.put_extent(id, at, &joined);
        }
        self.put_extent(id, start, &extent)
    }

    fn store_run(&mut self, id: u64, mut start: u64, blocks: &[Box<[u8]>]) -> Result<(), FsError> {
        self.punch(id, start, blocks.len() as u64)?;
        let mut rest = blocks;
        while !rest.is_empty() {
            let store = &mut self.store;
            let wanted = rest.len().min(EXTENT_BLOCKS) as u64;
            let (first, got) = store.space.allocate(&mut store.disk, Area::Data, wanted)?;
            let (now, later) = rest.split_at(got as usize);
            store.disk.write(first, &now.concat())?;
            let sums = now.iter().map(|b| crc32c(b)).collect();
            self.add_extent(id, start, Extent { first, sums })?;
            start += got;
            rest = later;
        }
        Ok(())
    }

    fn flush_pending(&mut self) -> Result<(), FsError> {
        let mut waiting = core::mem::take(&mut self.pending).into_iter().peekable();
        while let Some(((id, start), data)) = waiting.next() {
            let size = self.inode(id)?.size;
            let inline = Key::new(id, INLINE, 0);
            if start == 0 && size <= INLINE_LIMIT as u64 {
                self.punch(id, 0, 1)?;
                match size {
                    0 => self.store.delete(inline)?,
                    _ => self.store.insert(inline, data[..size as usize].into())?,
                }
                continue;
            }
            if start == 0 {
                self.store.delete(inline)?;
            }
            let mut run = alloc::vec![data];
            while let Some((_, data)) = waiting.next_if(|((i, b), _)| (*i, *b) == (id, start + run.len() as u64)) {
                run.push(data);
            }
            self.store_run(id, start, &run)?;
        }
        Ok(())
    }
}
