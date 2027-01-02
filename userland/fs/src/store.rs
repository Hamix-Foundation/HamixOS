use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::FsError;
use crate::checksum::crc32c;
use crate::codec::{Reader, Writer};
use crate::disk::{BLOCK, Disk};
use crate::space::{Area, Space};

pub const MAX_VALUE: usize = 1280;

const MAGIC: u32 = 0x444e_5848;
const HEADER_BYTES: usize = 24;
const CAPACITY: usize = BLOCK - HEADER_BYTES;
const KEY_BYTES: usize = 20;
const POINTER_BYTES: usize = 20;
const SPARSE: usize = CAPACITY / 4;
const MERGED_LIMIT: usize = CAPACITY * 3 / 4;
pub const MAX_LEVEL: u8 = 12;
const CACHED_NODES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub object: u64,
    pub kind: u8,
    pub offset: u64,
}

impl Key {
    pub const FIRST: Self = Self::new(0, 0, 0);

    pub const fn new(object: u64, kind: u8, offset: u64) -> Self {
        Self { object, kind, offset }
    }

    pub fn after(self) -> Option<Self> {
        self.offset.checked_add(1).map(|offset| Self { offset, ..self })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pointer {
    pub first: u64,
    pub twin: u64,
    pub checksum: u32,
}

impl Pointer {
    pub fn encode(&self, w: &mut Writer) {
        w.u64(self.first).u64(self.twin).u32(self.checksum);
    }

    pub fn decode(r: &mut Reader) -> Result<Self, FsError> {
        Ok(Self {
            first: r.u64()?,
            twin: r.u64()?,
            checksum: r.u32()?,
        })
    }
}

#[derive(Clone, Debug)]
pub enum Node {
    Leaf(Vec<(Key, Vec<u8>)>),
    Branch(Vec<(Key, Pointer)>),
}

fn position<T>(items: &[(Key, T)], key: Key) -> usize {
    items.partition_point(|(k, _)| *k <= key).saturating_sub(1)
}

impl Node {
    fn bytes(&self) -> usize {
        match self {
            Self::Leaf(items) => items.iter().map(|(_, v)| KEY_BYTES + v.len()).sum(),
            Self::Branch(items) => items.len() * (KEY_BYTES + POINTER_BYTES),
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            Self::Leaf(items) => items.is_empty(),
            Self::Branch(items) => items.is_empty(),
        }
    }

    fn first_key(&self) -> Option<Key> {
        match self {
            Self::Leaf(items) => items.first().map(|(k, _)| *k),
            Self::Branch(items) => items.first().map(|(k, _)| *k),
        }
    }

    fn split(&mut self) -> Self {
        let half = self.bytes() / 2;
        match self {
            Self::Leaf(items) => {
                let mut sum = 0;
                let at = items.iter().position(|(_, v)| {
                    sum += KEY_BYTES + v.len();
                    sum > half
                });
                let at = at.unwrap_or(1).clamp(1, items.len() - 1);
                Self::Leaf(items.split_off(at))
            }
            Self::Branch(items) => Self::Branch(items.split_off(items.len() / 2)),
        }
    }

    fn absorb(&mut self, right: Self) {
        match (self, right) {
            (Self::Leaf(left), Self::Leaf(right)) => left.extend(right),
            (Self::Branch(left), Self::Branch(right)) => left.extend(right),
            _ => {}
        }
    }

    fn encode(&self, level: u8, generation: u64, at: u64) -> Vec<u8> {
        let mut w = Writer::default();
        let count = match self {
            Self::Leaf(items) => items.len(),
            Self::Branch(items) => items.len(),
        };
        w.u32(MAGIC).u8(level).u8(0).u16(count as u16).u64(generation).u64(at);
        let key = |w: &mut Writer, k: &Key, length: usize| {
            w.u64(k.object).u64(k.offset).u8(k.kind).u8(0).u16(length as u16);
        };
        match self {
            Self::Leaf(items) => items.iter().for_each(|(k, v)| {
                key(&mut w, k, v.len());
                w.bytes(v);
            }),
            Self::Branch(items) => items.iter().for_each(|(k, p)| {
                key(&mut w, k, POINTER_BYTES);
                p.encode(&mut w);
            }),
        }
        w.0.resize(BLOCK, 0);
        w.0
    }

    fn decode(block: &[u8], level: u8, at: u64) -> Result<Self, FsError> {
        let mut r = Reader(block);
        if r.u32()? != MAGIC || r.u8()? != level {
            return Err(FsError::Corrupt);
        }
        r.u8()?;
        let count = r.u16()?;
        r.u64()?;
        if r.u64()? != at || count == 0 {
            return Err(FsError::Corrupt);
        }
        let mut last = None;
        let mut key = |r: &mut Reader| -> Result<(Key, usize), FsError> {
            let (object, offset, kind) = (r.u64()?, r.u64()?, r.u8()?);
            r.u8()?;
            let key = Key::new(object, kind, offset);
            if last.is_some_and(|l| l >= key) {
                return Err(FsError::Corrupt);
            }
            last = Some(key);
            Ok((key, usize::from(r.u16()?)))
        };
        if level == 0 {
            let mut items = Vec::with_capacity(usize::from(count).min(CAPACITY / KEY_BYTES));
            for _ in 0..count {
                let (k, length) = key(&mut r)?;
                if length > MAX_VALUE {
                    return Err(FsError::Corrupt);
                }
                items.push((k, r.bytes(length)?.into()));
            }
            return Ok(Self::Leaf(items));
        }
        let mut items = Vec::with_capacity(usize::from(count).min(CAPACITY / KEY_BYTES));
        for _ in 0..count {
            let (k, _) = key(&mut r)?;
            items.push((k, Pointer::decode(&mut r)?));
        }
        Ok(Self::Branch(items))
    }
}

type Sibling = Option<(Key, Pointer)>;

pub struct Store<D> {
    pub disk: D,
    pub space: Space,
    root: Option<(Pointer, u8)>,
    generation: u64,
    clean: BTreeMap<u64, Arc<Node>>,
    dirty: BTreeMap<u64, Arc<Node>>,
    pub healed: u64,
}

impl<D: Disk> Store<D> {
    pub fn new(disk: D, space: Space, root: Option<(Pointer, u8)>, generation: u64) -> Self {
        Self {
            disk,
            space,
            root,
            generation,
            clean: BTreeMap::new(),
            dirty: BTreeMap::new(),
            healed: 0,
        }
    }

    pub const fn root(&self) -> Option<(Pointer, u8)> {
        self.root
    }

    pub const fn generation(&self) -> u64 {
        self.generation
    }

    pub fn dirty_nodes(&self) -> usize {
        self.dirty.len()
    }

    fn read_copy(&mut self, at: u64, pointer: Pointer) -> Result<Vec<u8>, FsError> {
        if !self.space.holds(at, 1) {
            return Err(FsError::Corrupt);
        }
        let mut block = alloc::vec![0; BLOCK];
        self.disk.read(at, &mut block)?;
        match crc32c(&block) == pointer.checksum {
            true => Ok(block),
            false => Err(FsError::Corrupt),
        }
    }

    fn read_node(&mut self, pointer: Pointer, level: u8) -> Result<Node, FsError> {
        let (block, broken) = match self.read_copy(pointer.first, pointer) {
            Ok(block) => (block, None),
            Err(_) => (self.read_copy(pointer.twin, pointer)?, Some(pointer.first)),
        };
        let node = Node::decode(&block, level, pointer.first)?;
        if let Some(at) = broken
            && self.space.holds(at, 1)
            && self.disk.write(at, &block).is_ok()
        {
            self.healed += 1;
        }
        Ok(node)
    }

    pub fn heal_twin(&mut self, pointer: Pointer) -> Result<bool, FsError> {
        if self.dirty.contains_key(&pointer.first) || self.read_copy(pointer.twin, pointer).is_ok() {
            return Ok(false);
        }
        let block = self.read_copy(pointer.first, pointer)?;
        if self.space.holds(pointer.twin, 1) {
            self.disk.write(pointer.twin, &block)?;
            self.healed += 1;
        }
        Ok(true)
    }

    pub fn load(&mut self, pointer: Pointer, level: u8) -> Result<Arc<Node>, FsError> {
        if let Some(node) = self
            .dirty
            .get(&pointer.first)
            .or_else(|| self.clean.get(&pointer.first))
        {
            return match (node.as_ref(), level) {
                (Node::Leaf(_), 0) | (Node::Branch(_), 1..) => Ok(node.clone()),
                _ => Err(FsError::Corrupt),
            };
        }
        let node = Arc::new(self.read_node(pointer, level)?);
        if self.clean.len() >= CACHED_NODES {
            self.clean.clear();
        }
        self.clean.insert(pointer.first, node.clone());
        Ok(node)
    }

    pub fn get(&mut self, key: Key) -> Result<Option<Vec<u8>>, FsError> {
        Ok(self.floor(key)?.filter(|(k, _)| *k == key).map(|(_, v)| v))
    }

    pub fn floor(&mut self, key: Key) -> Result<Option<(Key, Vec<u8>)>, FsError> {
        match self.root {
            Some((pointer, level)) => self.floor_under(pointer, level, key),
            None => Ok(None),
        }
    }

    fn floor_under(&mut self, pointer: Pointer, level: u8, key: Key) -> Result<Option<(Key, Vec<u8>)>, FsError> {
        let node = self.load(pointer, level)?;
        match node.as_ref() {
            Node::Leaf(items) => {
                let end = items.partition_point(|(k, _)| *k <= key);
                Ok(end.checked_sub(1).map(|i| items[i].clone()))
            }
            Node::Branch(items) => {
                let at = position(items, key);
                for (_, child) in items.iter().take(at + 1).rev().take(2) {
                    let found = self.floor_under(*child, level - 1, key)?;
                    if found.is_some() {
                        return Ok(found);
                    }
                }
                Ok(None)
            }
        }
    }

    pub fn next(&mut self, key: Key) -> Result<Option<(Key, Vec<u8>)>, FsError> {
        match self.root {
            Some((pointer, level)) => self.next_under(pointer, level, key),
            None => Ok(None),
        }
    }

    fn next_under(&mut self, pointer: Pointer, level: u8, key: Key) -> Result<Option<(Key, Vec<u8>)>, FsError> {
        let node = self.load(pointer, level)?;
        match node.as_ref() {
            Node::Leaf(items) => {
                let at = items.partition_point(|(k, _)| *k < key);
                Ok(items.get(at).cloned())
            }
            Node::Branch(items) => {
                for (_, child) in items.iter().skip(position(items, key)).take(2) {
                    let found = self.next_under(*child, level - 1, key)?;
                    if found.is_some() {
                        return Ok(found);
                    }
                }
                Ok(None)
            }
        }
    }

    fn allocate_node(&mut self) -> Result<Pointer, FsError> {
        let (first, _) = self.space.allocate(&mut self.disk, Area::Node, 1)?;
        let (twin, _) = self.space.allocate(&mut self.disk, Area::Twin, 1)?;
        Ok(Pointer {
            first,
            twin,
            checksum: 0,
        })
    }

    fn release_node(&mut self, pointer: Pointer) -> Result<(), FsError> {
        self.dirty.remove(&pointer.first);
        self.clean.remove(&pointer.first);
        self.space.release(&mut self.disk, pointer.first, 1)?;
        self.space.release(&mut self.disk, pointer.twin, 1)
    }

    fn edit(
        &mut self,
        pointer: Pointer,
        level: u8,
        change: impl FnOnce(&mut Node) -> Result<(), FsError>,
    ) -> Result<(Pointer, Sibling), FsError> {
        let (pointer, mut node) = match self.dirty.remove(&pointer.first) {
            Some(node) => (pointer, node),
            None => {
                let node = self.load(pointer, level)?;
                let fresh = self.allocate_node()?;
                self.release_node(pointer)?;
                (fresh, node)
            }
        };
        let content = Arc::make_mut(&mut node);
        change(content)?;
        let mut sibling = None;
        if content.bytes() > CAPACITY {
            let right = content.split();
            let key = right.first_key().ok_or(FsError::Corrupt)?;
            let at = self.allocate_node()?;
            self.dirty.insert(at.first, Arc::new(right));
            sibling = Some((key, at));
        }
        self.dirty.insert(pointer.first, node);
        Ok((pointer, sibling))
    }

    pub fn insert(&mut self, key: Key, value: Vec<u8>) -> Result<(), FsError> {
        if value.len() > MAX_VALUE {
            return Err(FsError::TooLarge);
        }
        let Some((pointer, level)) = self.root else {
            let at = self.allocate_node()?;
            self.dirty
                .insert(at.first, Arc::new(Node::Leaf(alloc::vec![(key, value)])));
            self.root = Some((at, 0));
            return Ok(());
        };
        let (left, sibling) = self.insert_under(pointer, level, key, value)?;
        self.root = Some((left, level));
        if let Some(right) = sibling {
            if level == MAX_LEVEL {
                return Err(FsError::TooLarge);
            }
            let at = self.allocate_node()?;
            let first = Key::FIRST;
            self.dirty
                .insert(at.first, Arc::new(Node::Branch(alloc::vec![(first, left), right])));
            self.root = Some((at, level + 1));
        }
        Ok(())
    }

    fn insert_under(
        &mut self,
        pointer: Pointer,
        level: u8,
        key: Key,
        value: Vec<u8>,
    ) -> Result<(Pointer, Sibling), FsError> {
        let node = self.load(pointer, level)?;
        let Node::Branch(items) = node.as_ref() else {
            drop(node);
            return self.edit(pointer, level, |node| {
                if let Node::Leaf(items) = node {
                    match items.binary_search_by_key(&key, |(k, _)| *k) {
                        Ok(i) => items[i].1 = value,
                        Err(i) => items.insert(i, (key, value)),
                    }
                }
                Ok(())
            });
        };
        let at = position(items, key);
        let child = items.get(at).ok_or(FsError::Corrupt)?.1;
        drop(node);
        let (moved, sibling) = self.insert_under(child, level - 1, key, value)?;
        if moved == child && sibling.is_none() && self.dirty.contains_key(&pointer.first) {
            return Ok((pointer, None));
        }
        self.edit(pointer, level, |node| {
            if let Node::Branch(items) = node {
                items.get_mut(at).ok_or(FsError::Corrupt)?.1 = moved;
                if let Some(right) = sibling {
                    items.insert(at + 1, right);
                }
            }
            Ok(())
        })
    }

    pub fn delete(&mut self, key: Key) -> Result<(), FsError> {
        let Some((pointer, level)) = self.root else {
            return Ok(());
        };
        if self.get(key)?.is_none() {
            return Ok(());
        }
        self.root = self.delete_under(pointer, level, key)?.map(|p| (p, level));
        while let Some((pointer, level)) = self.root.filter(|(_, level)| *level > 0) {
            let node = self.load(pointer, level)?;
            let Node::Branch(items) = node.as_ref() else {
                return Err(FsError::Corrupt);
            };
            let [(_, only)] = items.as_slice() else {
                break;
            };
            self.root = Some((*only, level - 1));
            self.release_node(pointer)?;
        }
        Ok(())
    }

    fn delete_under(&mut self, pointer: Pointer, level: u8, key: Key) -> Result<Option<Pointer>, FsError> {
        let node = self.load(pointer, level)?;
        let edited = match node.as_ref() {
            Node::Leaf(_) => {
                drop(node);
                let (edited, _) = self.edit(pointer, level, |node| {
                    if let Node::Leaf(items) = node {
                        items.retain(|(k, _)| *k != key);
                    }
                    Ok(())
                })?;
                edited
            }
            Node::Branch(items) => {
                let at = position(items, key);
                let child = items.get(at).ok_or(FsError::Corrupt)?.1;
                drop(node);
                let left = self.delete_under(child, level - 1, key)?;
                let (edited, _) = self.edit(pointer, level, |node| {
                    if let Node::Branch(items) = node {
                        let item = items.get_mut(at).ok_or(FsError::Corrupt)?;
                        match left {
                            Some(p) => item.1 = p,
                            None => {
                                items.remove(at);
                            }
                        }
                    }
                    Ok(())
                })?;
                if left.is_some() {
                    self.merge(edited, level, at)?;
                }
                edited
            }
        };
        if self.load(edited, level)?.is_empty() {
            self.release_node(edited)?;
            return Ok(None);
        }
        Ok(Some(edited))
    }

    fn merge(&mut self, parent: Pointer, level: u8, at: usize) -> Result<(), FsError> {
        let node = self.load(parent, level)?;
        let Node::Branch(items) = node.as_ref() else {
            return Err(FsError::Corrupt);
        };
        let child = items.get(at).ok_or(FsError::Corrupt)?.1;
        if self.load(child, level - 1)?.bytes() >= SPARSE || items.len() < 2 {
            return Ok(());
        }
        let left = if at + 1 < items.len() { at } else { at - 1 };
        let (a, b) = (items[left].1, items[left + 1].1);
        drop(node);
        let right = self.load(b, level - 1)?;
        if self.load(a, level - 1)?.bytes() + right.bytes() > MERGED_LIMIT {
            return Ok(());
        }
        let (joined, _) = self.edit(a, level - 1, |node| {
            node.absorb(right.as_ref().clone());
            Ok(())
        })?;
        self.release_node(b)?;
        self.edit(parent, level, |node| {
            if let Node::Branch(items) = node {
                if left + 1 >= items.len() {
                    return Err(FsError::Corrupt);
                }
                items[left].1 = joined;
                items.remove(left + 1);
            }
            Ok(())
        })?;
        Ok(())
    }

    fn write_under(&mut self, pointer: Pointer, level: u8) -> Result<Pointer, FsError> {
        let Some(mut node) = self.dirty.remove(&pointer.first) else {
            return Ok(pointer);
        };
        if let Node::Branch(items) = Arc::make_mut(&mut node) {
            for (_, child) in items.iter_mut() {
                *child = self.write_under(*child, level - 1)?;
            }
        }
        let block = node.encode(level, self.generation + 1, pointer.first);
        self.disk.write(pointer.first, &block)?;
        self.disk.write(pointer.twin, &block)?;
        self.clean.insert(pointer.first, node);
        Ok(Pointer {
            checksum: crc32c(&block),
            ..pointer
        })
    }

    pub fn write_tree(&mut self) -> Result<(), FsError> {
        if let Some((pointer, level)) = self.root {
            self.root = Some((self.write_under(pointer, level)?, level));
        }
        match self.dirty.is_empty() {
            true => Ok(()),
            false => Err(FsError::Corrupt),
        }
    }

    pub fn forget_clean(&mut self) {
        self.clean.clear();
    }

    pub fn committed(&mut self) {
        self.generation += 1;
    }

    pub fn children(&mut self, pointer: Pointer, level: u8) -> Result<Vec<Pointer>, FsError> {
        match self.load(pointer, level)?.as_ref() {
            Node::Leaf(_) => Ok(Vec::new()),
            Node::Branch(items) => Ok(items.iter().map(|(_, p)| *p).collect()),
        }
    }
}
