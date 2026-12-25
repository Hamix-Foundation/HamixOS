use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use hxproto::vfs::{Error, FsStat, PATH_BYTES, Time};
use hxrt::sys::abi::CPtr;

use crate::fs::{Attributes, Entry, FileSystem, Kind, NodeId, Owner};
use crate::tmpfs::TmpFs;

const ROOT: usize = 0;
const LOWER_PHASE: u64 = 1 << 63;
const CHUNK: usize = 4096;

struct Layered {
    upper: Option<NodeId>,
    lower: Option<NodeId>,
    parent: usize,
    name: Vec<u8>,
    pins: u32,
}

#[derive(Default)]
struct Records {
    nodes: Vec<Layered>,
    by_upper: BTreeMap<NodeId, usize>,
    by_lower: BTreeMap<NodeId, usize>,
}

impl Records {
    fn register(&mut self, upper: Option<NodeId>, lower: Option<NodeId>, parent: usize, name: &[u8]) -> usize {
        let known = upper
            .and_then(|u| self.by_upper.get(&u))
            .or_else(|| lower.and_then(|l| self.by_lower.get(&l)))
            .copied();
        if let Some(i) = known {
            let record = &mut self.nodes[i];
            if record.upper.is_none() && upper.is_some() {
                record.upper = upper;
            }
            if record.lower.is_none() && lower.is_some() {
                record.lower = lower;
            }
            upper.map(|u| self.by_upper.insert(u, i));
            lower.map(|l| self.by_lower.insert(l, i));
            return i;
        }
        let i = self.nodes.len();
        self.nodes.push(Layered {
            upper,
            lower,
            parent,
            name: Vec::from(name),
            pins: 0,
        });
        upper.map(|u| self.by_upper.insert(u, i));
        lower.map(|l| self.by_lower.insert(l, i));
        i
    }
}

pub struct UnionFs {
    lower: Box<dyn FileSystem>,
    upper: TmpFs,
    records: RefCell<Records>,
    whiteouts: BTreeSet<(usize, Vec<u8>)>,
}

const fn id(index: usize) -> NodeId {
    NodeId(index as u64)
}

const fn index(node: NodeId) -> usize {
    node.0 as usize
}

impl UnionFs {
    pub fn new(lower: Box<dyn FileSystem>, mut upper: TmpFs) -> Result<Self, Error> {
        let top = lower.attributes(lower.root())?;
        let upper_root = upper.root();
        upper.set_owner(upper_root, top.owner, top.mode)?;
        let mut records = Records::default();
        records.register(Some(upper_root), Some(lower.root()), ROOT, b"");
        Ok(Self {
            lower,
            upper,
            records: RefCell::new(records),
            whiteouts: BTreeSet::new(),
        })
    }

    fn layers(&self, node: NodeId) -> Result<(Option<NodeId>, Option<NodeId>), Error> {
        let records = self.records.borrow();
        let r = records.nodes.get(index(node)).ok_or(Error::BadHandle)?;
        Ok((r.upper, r.lower))
    }

    fn whited(&self, dir: NodeId, name: &[u8]) -> bool {
        self.whiteouts.contains(&(index(dir), Vec::from(name)))
    }

    fn is_directory(&self, layer: &dyn FileSystem, node: NodeId) -> bool {
        layer.attributes(node).is_ok_and(|a| a.kind == Kind::Directory)
    }

    fn lower_child(&self, dir: NodeId, name: &[u8]) -> Result<Option<NodeId>, Error> {
        let (_, lower) = self.layers(dir)?;
        Ok(match (lower, self.whited(dir, name)) {
            (Some(l), false) => self.lower.lookup(l, name).ok(),
            _ => None,
        })
    }

    fn require_directory(&self, dir: NodeId) -> Result<(), Error> {
        match self.attributes(dir)?.kind {
            Kind::Directory => Ok(()),
            _ => Err(Error::NotDirectory),
        }
    }

    fn copy_contents(&mut self, from: NodeId, into: NodeId) -> Result<(), Error> {
        let mut buffer = vec![0u8; CHUNK];
        let mut offset = 0u64;
        loop {
            let n = self.lower.read(from, offset, &mut buffer)?;
            if n == 0 {
                return Ok(());
            }
            let mut written = 0;
            while written < n {
                written += self.upper.write(into, offset + written as u64, &buffer[written..n])?;
            }
            offset += n as u64;
        }
    }

    fn copy_up(&mut self, node: NodeId) -> Result<NodeId, Error> {
        let (upper, lower) = self.layers(node)?;
        if let Some(u) = upper {
            return Ok(u);
        }
        let lower = lower.ok_or(Error::BadHandle)?;
        let (parent, name) = {
            let records = self.records.borrow();
            let r = &records.nodes[index(node)];
            (r.parent, r.name.clone())
        };
        let up_parent = self.copy_up(id(parent))?;
        let a = self.lower.attributes(lower)?;
        if a.kind == Kind::Character {
            return Err(Error::NotPermitted);
        }
        let made = match a.kind {
            Kind::Symlink => {
                let mut target = vec![0u8; PATH_BYTES];
                let length = self.lower.read(lower, 0, &mut target)?;
                self.upper.symlink(up_parent, &name, &target[..length], a.owner)?
            }
            _ => self.upper.create(up_parent, &name, a.kind, a.mode, a.owner)?,
        };
        let filled = self
            .upper
            .set_owner(made, a.owner, a.mode)
            .and_then(|()| match a.kind {
                Kind::File => self.copy_contents(lower, made),
                _ => Ok(()),
            })
            .and_then(|()| {
                self.upper
                    .set_times(made, Some(a.times.accessed), Some(a.times.modified))
            });
        if let Err(e) = filled {
            let _ = self.upper.remove(up_parent, &name);
            return Err(e);
        }
        let pins = {
            let mut records = self.records.borrow_mut();
            records.by_upper.insert(made, index(node));
            let r = &mut records.nodes[index(node)];
            r.upper = Some(made);
            r.pins
        };
        (0..pins).for_each(|_| self.upper.pin(made));
        Ok(made)
    }

    fn active(&self, node: NodeId) -> Result<(&dyn FileSystem, NodeId), Error> {
        match self.layers(node)? {
            (Some(u), _) => Ok((&self.upper, u)),
            (None, Some(l)) => Ok((self.lower.as_ref(), l)),
            (None, None) => Err(Error::BadHandle),
        }
    }

    fn is_empty(&self, dir: NodeId) -> Result<bool, Error> {
        Ok(self.entry(dir, 0)?.is_none())
    }

    fn rename_record(&self, node: NodeId, parent: NodeId, name: &[u8]) {
        let mut records = self.records.borrow_mut();
        if let Some(r) = records.nodes.get_mut(index(node)) {
            r.parent = index(parent);
            r.name = Vec::from(name);
        }
    }
}

impl FileSystem for UnionFs {
    fn root(&self) -> NodeId {
        id(ROOT)
    }

    fn attributes(&self, node: NodeId) -> Result<Attributes, Error> {
        let (layer, n) = self.active(node)?;
        layer.attributes(n)
    }

    fn lookup(&self, dir: NodeId, name: &[u8]) -> Result<NodeId, Error> {
        self.require_directory(dir)?;
        let (upper, _) = self.layers(dir)?;
        let up = upper.and_then(|u| self.upper.lookup(u, name).ok());
        let low = self.lower_child(dir, name)?;
        let (up, low) = match (up, low) {
            (None, None) => return Err(Error::NotFound),
            (Some(u), Some(l)) => {
                let merged = self.is_directory(&self.upper, u) && self.is_directory(self.lower.as_ref(), l);
                let copied = self
                    .records
                    .borrow()
                    .by_lower
                    .get(&l)
                    .is_some_and(|&i| self.records.borrow().nodes[i].upper == Some(u));
                (Some(u), (merged || copied).then_some(l))
            }
            other => other,
        };
        Ok(id(self.records.borrow_mut().register(up, low, index(dir), name)))
    }

    fn parent(&self, dir: NodeId) -> Result<NodeId, Error> {
        self.require_directory(dir)?;
        let records = self.records.borrow();
        records
            .nodes
            .get(index(dir))
            .map(|r| id(r.parent))
            .ok_or(Error::BadHandle)
    }

    fn entry(&self, dir: NodeId, cookie: u64) -> Result<Option<Entry>, Error> {
        self.require_directory(dir)?;
        let (upper, lower) = self.layers(dir)?;
        if cookie & LOWER_PHASE == 0
            && let Some(u) = upper
            && let Some(e) = self.upper.entry(u, cookie)?
        {
            let node = self.lookup(dir, e.name.as_slice())?;
            return Ok(Some(Entry {
                node,
                next: e.next & !LOWER_PHASE,
                ..e
            }));
        }
        let Some(l) = lower else {
            return Ok(None);
        };
        let mut position = match cookie & LOWER_PHASE {
            0 => 0,
            _ => cookie & !LOWER_PHASE,
        };
        while let Some(e) = self.lower.entry(l, position)? {
            position = e.next;
            let name = e.name.as_slice();
            let shadowed = upper.is_some_and(|u| self.upper.lookup(u, name).is_ok());
            if self.whited(dir, name) || shadowed {
                continue;
            }
            let node = self.lookup(dir, name)?;
            return Ok(Some(Entry {
                node,
                next: e.next | LOWER_PHASE,
                ..e
            }));
        }
        Ok(None)
    }

    fn read(&self, node: NodeId, offset: u64, buf: &mut [u8]) -> Result<usize, Error> {
        let (layer, n) = self.active(node)?;
        layer.read(n, offset, buf)
    }

    fn kind_name(&self) -> &'static str {
        "unionfs"
    }

    fn usage(&self) -> FsStat {
        self.upper.usage()
    }

    fn write(&mut self, node: NodeId, offset: u64, data: &[u8]) -> Result<usize, Error> {
        let u = self.copy_up(node)?;
        self.upper.write(u, offset, data)
    }

    fn truncate(&mut self, node: NodeId, length: u64) -> Result<(), Error> {
        let u = self.copy_up(node)?;
        self.upper.truncate(u, length)
    }

    fn create(&mut self, dir: NodeId, name: &[u8], kind: Kind, mode: u16, owner: Owner) -> Result<NodeId, Error> {
        if self.lookup(dir, name).is_ok() {
            return Err(Error::Exists);
        }
        let up = self.copy_up(dir)?;
        let made = self.upper.create(up, name, kind, mode, owner)?;
        Ok(id(self.records.borrow_mut().register(
            Some(made),
            None,
            index(dir),
            name,
        )))
    }

    fn symlink(&mut self, dir: NodeId, name: &[u8], target: &[u8], owner: Owner) -> Result<NodeId, Error> {
        if self.lookup(dir, name).is_ok() {
            return Err(Error::Exists);
        }
        let up = self.copy_up(dir)?;
        let made = self.upper.symlink(up, name, target, owner)?;
        Ok(id(self.records.borrow_mut().register(
            Some(made),
            None,
            index(dir),
            name,
        )))
    }

    fn hard_link(&mut self, dir: NodeId, name: &[u8], node: NodeId) -> Result<(), Error> {
        if self.lookup(dir, name).is_ok() {
            return Err(Error::Exists);
        }
        let target = self.copy_up(node)?;
        let up = self.copy_up(dir)?;
        self.upper.hard_link(up, name, target)
    }

    fn set_times(&mut self, node: NodeId, accessed: Option<Time>, modified: Option<Time>) -> Result<(), Error> {
        let u = self.copy_up(node)?;
        self.upper.set_times(u, accessed, modified)
    }

    fn set_mode(&mut self, node: NodeId, mode: u16) -> Result<(), Error> {
        let u = self.copy_up(node)?;
        self.upper.set_mode(u, mode)
    }

    fn set_owner(&mut self, node: NodeId, owner: Owner, mode: u16) -> Result<(), Error> {
        let u = self.copy_up(node)?;
        self.upper.set_owner(u, owner, mode)
    }

    fn remove(&mut self, dir: NodeId, name: &[u8]) -> Result<(), Error> {
        let child = self.lookup(dir, name)?;
        if self.attributes(child)?.kind == Kind::Directory && !self.is_empty(child)? {
            return Err(Error::NotEmpty);
        }
        let below = self.lower_child(dir, name)?.is_some();
        let up = self.copy_up(dir)?;
        if self.upper.lookup(up, name).is_ok() {
            self.upper.remove(up, name)?;
        }
        if below {
            self.whiteouts.insert((index(dir), Vec::from(name)));
        }
        let mut records = self.records.borrow_mut();
        if let Some(l) = records.nodes[index(child)].lower.take() {
            records.by_lower.remove(&l);
        }
        Ok(())
    }

    fn rename(&mut self, from_dir: NodeId, from: &[u8], to_dir: NodeId, to: &[u8]) -> Result<(), Error> {
        let source = self.lookup(from_dir, from)?;
        let (_, source_lower) = self.layers(source)?;
        let directory = self.attributes(source)?.kind == Kind::Directory;
        if directory && source_lower.is_some() {
            return Err(Error::CrossDevice);
        }
        if let Ok(target) = self.lookup(to_dir, to) {
            if target == source {
                return Ok(());
            }
            let target_is_directory = self.attributes(target)?.kind == Kind::Directory;
            if target_is_directory && self.layers(target)?.1.is_some() {
                return Err(Error::CrossDevice);
            }
        }
        let below = self.lower_child(from_dir, from)?.is_some();
        self.copy_up(source)?;
        let up_from = self.copy_up(from_dir)?;
        let up_to = self.copy_up(to_dir)?;
        self.upper.rename(up_from, from, up_to, to)?;
        if below {
            self.whiteouts.insert((index(from_dir), Vec::from(from)));
        }
        let mut records = self.records.borrow_mut();
        if let Some(l) = records.nodes[index(source)].lower.take() {
            records.by_lower.remove(&l);
        }
        drop(records);
        self.rename_record(source, to_dir, to);
        Ok(())
    }

    fn lend_page(&mut self, node: NodeId, index: u64, writable: bool) -> Result<CPtr, Error> {
        if writable {
            let u = self.copy_up(node)?;
            return self.upper.lend_page(u, index, true);
        }
        match self.layers(node)? {
            (Some(u), _) => self.upper.lend_page(u, index, false),
            (None, Some(l)) => self.lower.lend_page(l, index, false),
            (None, None) => Err(Error::BadHandle),
        }
    }

    fn sync(&mut self, node: NodeId) -> Result<(), Error> {
        match self.layers(node)? {
            (Some(u), _) => self.upper.sync(u),
            (None, Some(l)) => self.lower.sync(l),
            (None, None) => Err(Error::BadHandle),
        }
    }

    fn pin(&mut self, node: NodeId) {
        let Ok(layers) = self.layers(node) else { return };
        if let Some(r) = self.records.get_mut().nodes.get_mut(index(node)) {
            r.pins += 1;
        }
        match layers {
            (Some(u), _) => self.upper.pin(u),
            (None, Some(l)) => self.lower.pin(l),
            (None, None) => {}
        }
    }

    fn unpin(&mut self, node: NodeId) {
        let Ok(layers) = self.layers(node) else { return };
        if let Some(r) = self.records.get_mut().nodes.get_mut(index(node)) {
            r.pins = r.pins.saturating_sub(1);
        }
        match layers {
            (Some(u), _) => self.upper.unpin(u),
            (None, Some(l)) => self.lower.unpin(l),
            (None, None) => {}
        }
    }
}
