use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::cmp::Ordering;

use hxproto::vfs::{Error, FsStat, PATH_BYTES, SEAL_GROW, SEAL_SEALS, SEAL_SHRINK, SEAL_WRITE, Time};
use hxrt::sys::abi::CPtr;

use crate::clock::{self, Times};

use crate::frames::{Frame, Frames};
use crate::fs::{Attributes, Entry, FileSystem, Kind, Name, NodeId, Owner, valid_name};

pub const PAGE_BYTES: usize = 4096;
const MAX_FILE_BYTES: u64 = 1 << 40;
const ROOT: NodeId = NodeId(1);
const SYMLINK_MODE: u16 = 0o777;
const SUPERUSER: u32 = 0;

#[derive(Clone, Copy, Default)]
struct Held {
    pages: u64,
    nodes: u64,
}

const fn user_part(limit: u64) -> u64 {
    limit - limit / 4
}

const fn page_of(offset: u64) -> u64 {
    offset / PAGE_BYTES as u64
}

const fn within_page(offset: u64) -> usize {
    (offset % PAGE_BYTES as u64) as usize
}

#[derive(Default)]
struct File {
    size: u64,
    pages: BTreeMap<u64, Frame>,
}

struct Directory {
    parent: NodeId,
    names: BTreeMap<Vec<u8>, usize>,
    slots: Vec<Option<(Name, NodeId)>>,
    free: Vec<usize>,
    subdirectories: u32,
}

impl Directory {
    fn new(parent: NodeId) -> Self {
        Self {
            parent,
            names: BTreeMap::new(),
            slots: Vec::new(),
            free: Vec::new(),
            subdirectories: 0,
        }
    }

    fn get(&self, name: &[u8]) -> Option<NodeId> {
        self.names
            .get(name)
            .and_then(|&s| self.slots[s].as_ref())
            .map(|&(_, node)| node)
    }

    fn insert(&mut self, name: &[u8], node: NodeId) -> Result<(), Error> {
        let stored = Name::from_slice(name).ok_or(Error::NameTooLong)?;
        let slot = match self.free.pop() {
            Some(s) => s,
            None => {
                self.slots.push(None);
                self.slots.len() - 1
            }
        };
        self.slots[slot] = Some((stored, node));
        self.names.insert(name.to_vec(), slot);
        Ok(())
    }

    fn take(&mut self, name: &[u8]) -> Option<NodeId> {
        let slot = self.names.remove(name)?;
        self.free.push(slot);
        self.slots[slot].take().map(|(_, node)| node)
    }

    fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

enum Content {
    File(File),
    Directory(Directory),
    Special(Kind),
    Symlink(Box<[u8]>),
}

struct Node {
    content: Content,
    mode: u16,
    owner: Owner,
    links: u32,
    pins: u32,
    times: Times,
    version: u64,
    seals: u8,
}

impl Node {
    fn new(content: Content, mode: u16, owner: Owner) -> Self {
        Self {
            content,
            mode,
            owner,
            links: 0,
            pins: 0,
            times: Times::all(clock::now()),
            version: clock::next_version(),
            seals: SEAL_SEALS,
        }
    }

    fn touch_change(&mut self, at: Time) {
        self.times.changed = at;
        self.version = clock::next_version();
    }

    fn touch_content(&mut self, at: Time) {
        self.times.modified = at;
        self.touch_change(at);
    }

    fn linked(&self) -> bool {
        self.links > 0
    }

    fn kind(&self) -> Kind {
        match self.content {
            Content::File(_) => Kind::File,
            Content::Directory(_) => Kind::Directory,
            Content::Special(kind) => kind,
            Content::Symlink(_) => Kind::Symlink,
        }
    }
}

pub struct TmpFs {
    nodes: BTreeMap<u64, Node>,
    frames: Frames,
    next: u64,
    limit_pages: u64,
    used_pages: u64,
    limit_nodes: u64,
    held: BTreeMap<u32, Held>,
}

impl TmpFs {
    pub fn new(limit_bytes: u64, limit_nodes: u64, root_mode: u16) -> Result<Self, Error> {
        let limit_pages = limit_bytes / PAGE_BYTES as u64;
        let frames = Frames::new(limit_pages)?;
        let mut nodes = BTreeMap::new();
        let mut root = Node::new(Content::Directory(Directory::new(ROOT)), root_mode, Owner::ROOT);
        root.links = 1;
        nodes.insert(ROOT.0, root);
        Ok(Self {
            nodes,
            frames,
            next: ROOT.0 + 1,
            limit_pages,
            used_pages: 0,
            limit_nodes,
            held: BTreeMap::new(),
        })
    }

    fn held_by(&self, uid: u32) -> Held {
        self.held.get(&uid).copied().unwrap_or_default()
    }

    fn change_held(&mut self, uid: u32, change: impl FnOnce(&mut Held)) {
        if uid == SUPERUSER {
            return;
        }
        let held = self.held.entry(uid).or_default();
        change(held);
        if held.pages == 0 && held.nodes == 0 {
            self.held.remove(&uid);
        }
    }

    fn admit_pages(&self, uid: u32, count: u64) -> Result<(), Error> {
        let has_share = uid == SUPERUSER || self.held_by(uid).pages + count <= user_part(self.limit_pages);
        match has_share && self.used_pages + count <= self.limit_pages {
            true => Ok(()),
            false => Err(Error::NoSpace),
        }
    }

    fn admit_node(&self, uid: u32) -> Result<(), Error> {
        let has_share = uid == SUPERUSER || self.held_by(uid).nodes < user_part(self.limit_nodes);
        match has_share && (self.nodes.len() as u64) < self.limit_nodes {
            true => Ok(()),
            false => Err(Error::NoSpace),
        }
    }

    fn charge_pages(&mut self, uid: u32, count: u64) {
        self.used_pages += count;
        self.change_held(uid, |held| held.pages += count);
    }

    fn give_pages(&mut self, uid: u32, pages: BTreeMap<u64, Frame>) {
        let count = pages.len() as u64;
        self.used_pages -= count;
        self.change_held(uid, |held| held.pages -= count);
        for (_, frame) in pages {
            self.frames.give(frame);
        }
    }

    fn refuse_sealed(&self, id: NodeId, seals: u8) -> Result<(), Error> {
        match self.node(id)?.seals & seals {
            0 => Ok(()),
            _ => Err(Error::NotPermitted),
        }
    }

    fn nameless_file(&mut self, id: NodeId) -> Result<&mut Node, Error> {
        match self.node_mut(id)? {
            node if matches!(node.content, Content::File(_)) && node.links == 0 => Ok(node),
            _ => Err(Error::Invalid),
        }
    }

    fn lend(&mut self, id: NodeId, index: u64, writable: bool) -> Result<CPtr, Error> {
        if writable {
            self.refuse_sealed(id, SEAL_WRITE)?;
        }
        let size = self.file(id)?.size;
        if index >= size.div_ceil(PAGE_BYTES as u64) {
            return Err(Error::BeyondEnd);
        }
        if !self.file(id)?.pages.contains_key(&index) {
            let uid = self.node(id)?.owner.uid;
            self.admit_pages(uid, 1)?;
            let frame = self.frames.take()?;
            self.charge_pages(uid, 1);
            self.file_mut(id)?.pages.insert(index, frame);
        }
        let frame = self.file_mut(id)?.pages.get_mut(&index).ok_or(Error::NotFound)?;
        Frames::lend(frame, writable)
    }

    fn node(&self, id: NodeId) -> Result<&Node, Error> {
        self.nodes.get(&id.0).ok_or(Error::NotFound)
    }

    fn node_mut(&mut self, id: NodeId) -> Result<&mut Node, Error> {
        self.nodes.get_mut(&id.0).ok_or(Error::NotFound)
    }

    fn touch_content(&mut self, id: NodeId) {
        if let Some(n) = self.nodes.get_mut(&id.0) {
            n.touch_content(clock::now());
        }
    }

    fn directory(&self, id: NodeId) -> Result<&Directory, Error> {
        match &self.node(id)?.content {
            Content::Directory(d) => Ok(d),
            Content::File(_) | Content::Special(_) | Content::Symlink(_) => Err(Error::NotDirectory),
        }
    }

    fn directory_mut(&mut self, id: NodeId) -> Result<&mut Directory, Error> {
        match &mut self.nodes.get_mut(&id.0).ok_or(Error::NotFound)?.content {
            Content::Directory(d) => Ok(d),
            Content::File(_) | Content::Special(_) | Content::Symlink(_) => Err(Error::NotDirectory),
        }
    }

    fn linked_directory(&self, id: NodeId) -> Result<&Directory, Error> {
        match self.node(id)?.linked() {
            true => self.directory(id),
            false => Err(Error::NotFound),
        }
    }

    fn file(&self, id: NodeId) -> Result<&File, Error> {
        match &self.node(id)?.content {
            Content::File(f) => Ok(f),
            Content::Directory(_) => Err(Error::IsDirectory),
            Content::Special(_) | Content::Symlink(_) => Err(Error::Invalid),
        }
    }

    fn file_mut(&mut self, id: NodeId) -> Result<&mut File, Error> {
        match &mut self.nodes.get_mut(&id.0).ok_or(Error::NotFound)?.content {
            Content::File(f) => Ok(f),
            Content::Directory(_) => Err(Error::IsDirectory),
            Content::Special(_) | Content::Symlink(_) => Err(Error::Invalid),
        }
    }

    fn release_if_unused(&mut self, id: NodeId) {
        let unused = self.nodes.get(&id.0).is_some_and(|n| !n.linked() && n.pins == 0);
        if !unused {
            return;
        }
        let Some(node) = self.nodes.remove(&id.0) else {
            return;
        };
        self.change_held(node.owner.uid, |held| held.nodes -= 1);
        if let Content::File(f) = node.content {
            self.give_pages(node.owner.uid, f.pages);
        }
    }

    fn is_ancestor(&self, ancestor: NodeId, mut dir: NodeId) -> Result<bool, Error> {
        loop {
            if dir == ancestor {
                return Ok(true);
            }
            if dir == ROOT {
                return Ok(false);
            }
            dir = self.directory(dir)?.parent;
        }
    }

    fn unlink(&mut self, dir: NodeId, name: &[u8]) -> Result<NodeId, Error> {
        let child = self.directory_mut(dir)?.take(name).ok_or(Error::NotFound)?;
        if self.node(child).is_ok_and(|n| n.kind() == Kind::Directory) {
            self.directory_mut(dir)?.subdirectories -= 1;
        }
        if let Some(n) = self.nodes.get_mut(&child.0) {
            n.links = match n.content {
                Content::Directory(_) => 0,
                Content::File(_) | Content::Special(_) | Content::Symlink(_) => n.links.saturating_sub(1),
            };
            n.touch_change(clock::now());
        }
        self.touch_content(dir);
        Ok(child)
    }

    fn link(&mut self, dir: NodeId, name: &[u8], child: NodeId) -> Result<(), Error> {
        let is_directory = self.node(child)?.kind() == Kind::Directory;
        let parent = self.directory_mut(dir)?;
        parent.insert(name, child)?;
        if is_directory {
            parent.subdirectories += 1;
        }
        if let Some(n) = self.nodes.get_mut(&child.0) {
            n.links += 1;
            if let Content::Directory(d) = &mut n.content {
                d.parent = dir;
            }
            n.touch_change(clock::now());
        }
        self.touch_content(dir);
        Ok(())
    }

    fn insert_node(
        &mut self,
        dir: NodeId,
        name: &[u8],
        content: Content,
        mode: u16,
        owner: Owner,
    ) -> Result<NodeId, Error> {
        valid_name(name)?;
        if self.linked_directory(dir)?.get(name).is_some() {
            return Err(Error::Exists);
        }
        self.admit_node(owner.uid)?;
        let id = NodeId(self.next);
        self.next += 1;
        self.nodes.insert(id.0, Node::new(content, mode, owner));
        if let Err(e) = self.link(dir, name, id) {
            self.nodes.remove(&id.0);
            return Err(e);
        }
        self.change_held(owner.uid, |held| held.nodes += 1);
        Ok(id)
    }

    fn check_replace(&self, source: NodeId, target: NodeId) -> Result<(), Error> {
        match (self.node(source)?.kind(), self.node(target)?.kind()) {
            (Kind::Directory, Kind::Directory) if !self.directory(target)?.is_empty() => Err(Error::NotEmpty),
            (Kind::Directory, Kind::Directory) => Ok(()),
            (Kind::Directory, _) => Err(Error::NotDirectory),
            (_, Kind::Directory) => Err(Error::IsDirectory),
            _ => Ok(()),
        }
    }
}

impl FileSystem for TmpFs {
    fn root(&self) -> NodeId {
        ROOT
    }

    fn attributes(&self, id: NodeId) -> Result<Attributes, Error> {
        let n = self.node(id)?;
        let (size, stored, links) = match &n.content {
            Content::File(f) => (f.size, f.pages.len() as u64 * PAGE_BYTES as u64, n.links),
            Content::Directory(d) => (0, 0, if n.linked() { 2 + d.subdirectories } else { 0 }),
            Content::Special(_) => (0, 0, n.links),
            Content::Symlink(target) => (target.len() as u64, 0, n.links),
        };
        Ok(Attributes {
            kind: n.kind(),
            mode: n.mode,
            owner: n.owner,
            links,
            size,
            stored,
            times: n.times,
            version: n.version,
        })
    }

    fn lookup(&self, dir: NodeId, name: &[u8]) -> Result<NodeId, Error> {
        self.directory(dir)?.get(name).ok_or(Error::NotFound)
    }

    fn parent(&self, dir: NodeId) -> Result<NodeId, Error> {
        self.directory(dir).map(|d| d.parent)
    }

    fn entry(&self, dir: NodeId, cookie: u64) -> Result<Option<Entry>, Error> {
        let d = self.directory(dir)?;
        let start = usize::try_from(cookie).unwrap_or(usize::MAX);
        let found = d
            .slots
            .iter()
            .enumerate()
            .skip(start)
            .find_map(|(i, s)| s.as_ref().map(|&(name, node)| (i, name, node)));
        let Some((slot, name, node)) = found else {
            return Ok(None);
        };
        Ok(Some(Entry {
            name,
            node,
            kind: self.node(node)?.kind(),
            next: slot as u64 + 1,
        }))
    }

    fn read(&self, id: NodeId, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        if let Content::Symlink(target) = &self.node(id)?.content {
            let rest = target.get(offset as usize..).unwrap_or_default();
            let length = rest.len().min(buf.len());
            buf[..length].copy_from_slice(&rest[..length]);
            return Ok(length);
        }
        let f = self.file(id)?;
        if offset >= f.size {
            return Ok(0);
        }
        let total = buf.len().min((f.size - offset).min(usize::MAX as u64) as usize);
        let mut done = 0;
        while done < total {
            let at = offset + done as u64;
            let start = within_page(at);
            let take = (PAGE_BYTES - start).min(total - done);
            let out = &mut buf[done..done + take];
            match f.pages.get(&page_of(at)) {
                Some(page) => out.copy_from_slice(&self.frames.bytes(page)[start..start + take]),
                None => out.fill(0),
            }
            done += take;
        }
        Ok(total)
    }

    fn kind_name(&self) -> &'static str {
        "tmpfs"
    }

    fn usage(&self) -> FsStat {
        FsStat {
            block_size: PAGE_BYTES as u32,
            blocks: self.limit_pages,
            free: self.limit_pages - self.used_pages,
            files: self.limit_nodes,
            free_files: self.limit_nodes.saturating_sub(self.nodes.len() as u64),
            read_only: false,
        }
    }

    fn write(&mut self, id: NodeId, offset: u64, data: &[u8]) -> Result<usize, Error> {
        if data.is_empty() {
            self.file(id)?;
            return Ok(0);
        }
        let end = offset
            .checked_add(data.len() as u64)
            .filter(|&e| e <= MAX_FILE_BYTES)
            .ok_or(Error::NoSpace)?;
        self.refuse_sealed(id, SEAL_WRITE)?;
        if end > self.file(id)?.size {
            self.refuse_sealed(id, SEAL_GROW)?;
        }
        let (first, last) = (page_of(offset), page_of(end - 1));
        let missing: Vec<u64> = {
            let f = self.file(id)?;
            (first..=last).filter(|p| !f.pages.contains_key(p)).collect()
        };
        let uid = self.node(id)?.owner.uid;
        self.admit_pages(uid, missing.len() as u64)?;
        let mut fresh = BTreeMap::new();
        for &p in &missing {
            match self.frames.take() {
                Ok(frame) => {
                    fresh.insert(p, frame);
                }
                Err(e) => {
                    fresh.into_values().for_each(|f| self.frames.give(f));
                    return Err(e);
                }
            }
        }
        self.charge_pages(uid, fresh.len() as u64);
        let Self { nodes, frames, .. } = self;
        let Some(Node {
            content: Content::File(f),
            ..
        }) = nodes.get_mut(&id.0)
        else {
            return Err(Error::NotFound);
        };
        f.pages.extend(fresh);
        let mut done = 0;
        while done < data.len() {
            let at = offset + done as u64;
            let start = within_page(at);
            let take = (PAGE_BYTES - start).min(data.len() - done);
            if let Some(page) = f.pages.get(&page_of(at)) {
                frames.bytes_mut(page)[start..start + take].copy_from_slice(&data[done..done + take]);
            }
            done += take;
        }
        f.size = f.size.max(end);
        self.touch_content(id);
        Ok(data.len())
    }

    fn lend_page(&mut self, id: NodeId, index: u64, writable: bool) -> Result<CPtr, Error> {
        self.lend(id, index, writable)
    }

    fn truncate(&mut self, id: NodeId, length: u64) -> Result<(), Error> {
        if length > MAX_FILE_BYTES {
            return Err(Error::NoSpace);
        }
        if let Ok(file) = self.file(id) {
            match length.cmp(&file.size) {
                Ordering::Less => self.refuse_sealed(id, SEAL_SHRINK)?,
                Ordering::Equal => {}
                Ordering::Greater => self.refuse_sealed(id, SEAL_GROW)?,
            }
        }
        let Self { nodes, frames, .. } = self;
        let Some(Node {
            content: Content::File(f),
            owner,
            ..
        }) = nodes.get_mut(&id.0)
        else {
            return Err(Error::IsDirectory);
        };
        let uid = owner.uid;
        let kept = length.div_ceil(PAGE_BYTES as u64);
        let dropped = f.pages.split_off(&kept);
        if let Some(page) = f.pages.get(&page_of(length)) {
            frames.bytes_mut(page)[within_page(length)..].fill(0);
        }
        f.size = length;
        self.give_pages(uid, dropped);
        self.touch_content(id);
        Ok(())
    }

    fn create(&mut self, dir: NodeId, name: &[u8], kind: Kind, mode: u16, owner: Owner) -> Result<NodeId, Error> {
        let content = match kind {
            Kind::File => Content::File(File::default()),
            Kind::Directory => Content::Directory(Directory::new(dir)),
            Kind::Socket | Kind::Fifo => Content::Special(kind),
            Kind::Character | Kind::Symlink => return Err(Error::Invalid),
        };
        self.insert_node(dir, name, content, mode, owner)
    }

    fn symlink(&mut self, dir: NodeId, name: &[u8], target: &[u8], owner: Owner) -> Result<NodeId, Error> {
        if target.is_empty() || target.contains(&0) {
            return Err(Error::Invalid);
        }
        if target.len() >= PATH_BYTES {
            return Err(Error::NameTooLong);
        }
        self.insert_node(dir, name, Content::Symlink(target.into()), SYMLINK_MODE, owner)
    }

    fn remove(&mut self, dir: NodeId, name: &[u8]) -> Result<(), Error> {
        valid_name(name)?;
        let child = self.lookup(dir, name)?;
        if let Content::Directory(d) = &self.node(child)?.content
            && !d.is_empty()
        {
            return Err(Error::NotEmpty);
        }
        let child = self.unlink(dir, name)?;
        self.release_if_unused(child);
        Ok(())
    }

    fn rename(&mut self, from_dir: NodeId, from: &[u8], to_dir: NodeId, to: &[u8]) -> Result<(), Error> {
        valid_name(from)?;
        valid_name(to)?;
        let source = self.lookup(from_dir, from)?;
        self.linked_directory(to_dir)?;
        let target = self.directory(to_dir)?.get(to);
        if target == Some(source) {
            return Ok(());
        }
        if let Some(t) = target {
            self.check_replace(source, t)?;
        }
        if self.node(source)?.kind() == Kind::Directory && self.is_ancestor(source, to_dir)? {
            return Err(Error::Invalid);
        }
        if target.is_some() {
            let replaced = self.unlink(to_dir, to)?;
            self.release_if_unused(replaced);
        }
        let moved = self.unlink(from_dir, from)?;
        self.link(to_dir, to, moved)
    }

    fn hard_link(&mut self, dir: NodeId, name: &[u8], node: NodeId) -> Result<(), Error> {
        valid_name(name)?;
        if self.node(node)?.kind() == Kind::Directory {
            return Err(Error::NotPermitted);
        }
        if !self.node(node)?.linked() {
            return Err(Error::NotFound);
        }
        if self.linked_directory(dir)?.get(name).is_some() {
            return Err(Error::Exists);
        }
        self.link(dir, name, node)
    }

    fn set_mode(&mut self, id: NodeId, mode: u16) -> Result<(), Error> {
        let node = self.node_mut(id)?;
        node.mode = mode;
        node.touch_change(clock::now());
        Ok(())
    }

    fn set_owner(&mut self, id: NodeId, owner: Owner, mode: u16) -> Result<(), Error> {
        let node = self.node_mut(id)?;
        let previous = core::mem::replace(&mut node.owner, owner);
        let pages = match &node.content {
            Content::File(f) => f.pages.len() as u64,
            Content::Directory(_) | Content::Special(_) | Content::Symlink(_) => 0,
        };
        node.mode = mode;
        node.touch_change(clock::now());
        if id != ROOT {
            self.change_held(previous.uid, |held| {
                held.pages -= pages;
                held.nodes -= 1;
            });
            self.change_held(owner.uid, |held| {
                held.pages += pages;
                held.nodes += 1;
            });
        }
        Ok(())
    }

    fn set_times(&mut self, id: NodeId, accessed: Option<Time>, modified: Option<Time>) -> Result<(), Error> {
        let node = self.node_mut(id)?;
        if let Some(at) = accessed {
            node.times.accessed = at;
        }
        if let Some(at) = modified {
            node.times.modified = at;
        }
        node.touch_change(clock::now());
        Ok(())
    }

    fn seals(&self, id: NodeId) -> Result<u8, Error> {
        self.file(id).map_err(|_| Error::Invalid)?;
        Ok(self.node(id)?.seals)
    }

    fn add_seals(&mut self, id: NodeId, seals: u8) -> Result<(), Error> {
        self.refuse_sealed(id, SEAL_SEALS)?;
        let file = self.file(id).map_err(|_| Error::Invalid)?;
        if seals & SEAL_WRITE != 0 && file.pages.values().any(Frames::is_written_elsewhere) {
            return Err(Error::Busy);
        }
        self.node_mut(id)?.seals |= seals;
        Ok(())
    }

    fn permit_seals(&mut self, id: NodeId) -> Result<(), Error> {
        let node = self.nameless_file(id)?;
        if node.seals == SEAL_SEALS {
            node.seals = 0;
        }
        Ok(())
    }

    fn hold_size(&mut self, id: NodeId) -> Result<(), Error> {
        self.nameless_file(id)?.seals |= SEAL_SHRINK;
        Ok(())
    }

    fn pin(&mut self, id: NodeId) {
        if let Some(n) = self.nodes.get_mut(&id.0) {
            n.pins += 1;
        }
    }

    fn unpin(&mut self, id: NodeId) {
        if let Some(n) = self.nodes.get_mut(&id.0) {
            n.pins = n.pins.saturating_sub(1);
        }
        self.release_if_unused(id);
    }
}

impl Drop for TmpFs {
    fn drop(&mut self) {
        for node in core::mem::take(&mut self.nodes).into_values() {
            if let Content::File(f) = node.content {
                self.give_pages(node.owner.uid, f.pages);
            }
        }
    }
}
