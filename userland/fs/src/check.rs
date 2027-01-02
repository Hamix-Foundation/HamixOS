use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use crate::FsError;
use crate::disk::Disk;
use crate::inode::{Inode, Kind};
use crate::store::{Key, Pointer};
use crate::volume::{ENTRY, EXTENT, Extent, INODE, ORPHANS, ROOT, Volume, bucket};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub nodes: u64,
    pub files: u64,
    pub data_blocks: u64,
    pub healed: u64,
    pub broken_blocks: Vec<u64>,
    pub wrong_links: Vec<u64>,
    pub wrong_sizes: Vec<u64>,
    pub lost_objects: Vec<u64>,
    pub shared_blocks: Vec<u64>,
    pub leaked_blocks: Vec<u64>,
    pub unmarked_blocks: Vec<u64>,
}

impl Report {
    pub fn is_clean(&self) -> bool {
        [
            &self.broken_blocks,
            &self.wrong_links,
            &self.wrong_sizes,
            &self.lost_objects,
            &self.shared_blocks,
            &self.leaked_blocks,
            &self.unmarked_blocks,
        ]
        .into_iter()
        .all(Vec::is_empty)
    }
}

#[derive(Default)]
struct Walk {
    owned: BTreeSet<u64>,
    inodes: BTreeMap<u64, Inode>,
    named: BTreeMap<u64, u32>,
    children: BTreeMap<u64, u32>,
    stored: BTreeMap<u64, u64>,
    orphans: BTreeSet<u64>,
}

impl Walk {
    fn own(&mut self, block: u64, report: &mut Report) {
        if !self.owned.insert(block) {
            report.shared_blocks.push(block);
        }
    }
}

impl<D: Disk> Volume<D> {
    pub fn check(&mut self) -> Result<Report, FsError> {
        self.commit()?;
        self.store.forget_clean();
        let mut report = Report::default();
        let mut walk = Walk::default();
        if let Some((root, level)) = self.store.root() {
            self.check_nodes(root, level, &mut walk, &mut report)?;
        }
        self.check_items(&mut walk, &mut report)?;
        for (&id, inode) in &walk.inodes {
            let expected = match inode.kind {
                Kind::Directory => 2 + walk.children.get(&id).copied().unwrap_or(0),
                _ => walk.named.get(&id).copied().unwrap_or(0),
            };
            let named = id == ROOT || walk.named.contains_key(&id) || walk.orphans.contains(&id);
            if !named {
                report.lost_objects.push(id);
            }
            if !walk.orphans.contains(&id) && inode.links != expected {
                report.wrong_links.push(id);
            }
            if inode.blocks != walk.stored.get(&id).copied().unwrap_or(0) {
                report.wrong_sizes.push(id);
            }
        }
        report
            .lost_objects
            .extend(walk.named.keys().filter(|id| !walk.inodes.contains_key(id)));
        let store = &mut self.store;
        for block in store.space.data_start()..store.space.blocks() {
            match (
                store.space.is_used(&mut store.disk, block)?,
                walk.owned.contains(&block),
            ) {
                (true, false) => report.leaked_blocks.push(block),
                (false, true) => report.unmarked_blocks.push(block),
                _ => {}
            }
        }
        report.files = walk.inodes.len() as u64;
        report.healed = store.healed;
        Ok(report)
    }

    fn check_nodes(&mut self, at: Pointer, level: u8, walk: &mut Walk, report: &mut Report) -> Result<(), FsError> {
        report.nodes += 1;
        walk.own(at.first, report);
        walk.own(at.twin, report);
        self.store.heal_twin(at)?;
        for child in self.store.children(at, level)? {
            self.check_nodes(child, level - 1, walk, report)?;
        }
        Ok(())
    }

    fn find_broken(&mut self, extent: &Extent, report: &mut Report) {
        for (block, sum) in (extent.first..).zip(&extent.sums) {
            if self.read_verified(block, core::slice::from_ref(sum)).is_err() {
                report.broken_blocks.push(block);
            }
        }
    }

    fn check_items(&mut self, walk: &mut Walk, report: &mut Report) -> Result<(), FsError> {
        let mut from = Some(Key::FIRST);
        while let Some(start) = from
            && let Some((key, value)) = self.store.next(start)?
        {
            match (key.object, key.kind) {
                (ORPHANS, _) => {
                    walk.orphans.insert(key.offset);
                }
                (id, INODE) => {
                    walk.inodes.insert(id, Inode::decode(&value)?);
                }
                (id, EXTENT) => {
                    let extent = Extent::at(key, &value)?;
                    let count = extent.sums.len() as u64;
                    *walk.stored.entry(id).or_default() += count;
                    report.data_blocks += count;
                    (extent.first..extent.first + count).for_each(|block| walk.own(block, report));
                    if self.read_verified(extent.first, &extent.sums).is_err() {
                        self.find_broken(&extent, report);
                    }
                }
                (id, ENTRY) => {
                    for entry in bucket::decode(&value)? {
                        *walk.named.entry(entry.node).or_default() += 1;
                        if entry.kind == Kind::Directory {
                            *walk.children.entry(id).or_default() += 1;
                        }
                    }
                }
                _ => {}
            }
            from = key
                .after()
                .or_else(|| key.kind.checked_add(1).map(|k| Key::new(key.object, k, 0)));
        }
        Ok(())
    }
}
