use alloc::vec::Vec;
use core::ffi::c_void;
use core::mem::ManuallyDrop;

use hxabi::start::{SEED_BYTES, StartInfo};
use microhx_sys::abi::object::{NOTIFICATION_BITS, SLOT_BITS, TIMER_BITS};
use microhx_sys::abi::{CPtr, CapKind, Error, ObjectType, Rights};
use microhx_sys::invoke::{
    SlotRange, cnode_copy, cnode_copy_range, cnode_delete_range, cnode_describe, cnode_map_frames, cnode_mint,
    cnode_move, cnode_mutate, cnode_unmap_frames, frame_map, frame_unmap, page_table_map, tcb_set_space,
    untyped_retype,
};

use crate::context::{ExitPoint, leave_to, run_catching};
use crate::elf::{Image, PT_GNU_RELRO, PT_LOAD, Segment};
use crate::space::{self, LARGE_PAGE_SIZE, LEAF_CNODE_BITS, PAGE_SIZE, Shape, TOP_CNODE_BITS};
use crate::thread::Held;
use crate::{cputime, heap, io, pages, random, thread, time};

const CPTR_DEPTH: usize = usize::BITS as usize;
const MAX_PAGING_LEVELS: usize = 8;
const BATCH: usize = 32;
const MAX_GRANTS: usize = 24;
const SMALLEST_GRANT_BITS: u8 = 20;
const LARGEST_GRANT_BITS: u8 = 26;
const SPARE_BYTES: usize = 256 * 1024;
const SPARE_TABLES: usize = 24;
const NAMES_AT_MOST: usize = 64;
const SPARE_ITEMS: usize = 256 + NAMES_AT_MOST;
const FREEZE_ATTEMPTS: usize = 100_000;
const STACK_ALIGN: usize = 16;
const CHILD: usize = 1;
const PARENT: usize = 0;

#[cfg(target_arch = "x86_64")]
const ENTRY_STACK_OFFSET: usize = 8;
#[cfg(not(target_arch = "x86_64"))]
const ENTRY_STACK_OFFSET: usize = 0;

pub struct Nursery {
    pub cnode: CPtr,
    pub vspace: CPtr,
}

#[derive(Clone, Copy, Debug)]
pub struct Launch {
    pub entry: usize,
    pub stack: usize,
    pub argument: usize,
    pub thread_pointer: usize,
}

pub trait Host {
    fn quiet(&self) -> bool;
    fn grant(&mut self, size_bits: u8) -> Option<CPtr>;
    fn start(&mut self, launch: &Launch) -> bool;
}

#[derive(Clone, Copy)]
pub struct Replacement {
    pub slot: CPtr,
    pub with: CPtr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Parent,
    Child,
}

#[derive(Clone, Copy)]
struct Grant {
    untyped: CPtr,
    size_bits: u8,
}

struct Will {
    point: ExitPoint,
    top: CPtr,
    grants: [Grant; MAX_GRANTS],
    granted: usize,
    seed: [u8; SEED_BYTES],
}

#[derive(Clone, Copy)]
enum Content {
    Mapped(usize),
    Unmapped(CPtr),
    Shared(CPtr),
}

#[derive(Clone, Copy)]
struct Page {
    content: Content,
    slot: CPtr,
    large: bool,
    at: Option<usize>,
    rights: Rights,
    attrs: usize,
}

#[derive(Clone, Copy)]
enum Item {
    Page(Page),
    Object(CPtr, ObjectType),
    Capability(CPtr),
}

impl Item {
    fn is_large(&self) -> bool {
        matches!(self, Self::Page(Page { large: true, .. }))
    }

    fn small_page(&self) -> Option<&Page> {
        match self {
            Self::Page(page) if !page.large => Some(page),
            _ => None,
        }
    }
}

impl Page {
    fn continues(&self, first: &Self, distance: usize) -> bool {
        let same_origin = matches!(
            (first.content, self.content),
            (Content::Mapped(_), Content::Mapped(_)) | (Content::Shared(_), Content::Shared(_))
        );
        same_origin && self.slot == first.slot + distance
    }

    fn follows(&self, first: &Self, distance: usize) -> bool {
        self.at == first.at.map(|at| at + distance * PAGE_SIZE)
            && self.rights == first.rights
            && self.attrs == first.attrs
    }
}

fn whole(done: Result<usize, Error>, count: usize) -> Result<(), Error> {
    match done? {
        n if n == count => Ok(()),
        _ => Err(Error::RangeError),
    }
}

fn locks_are_free() -> bool {
    space::locks_are_free()
        && heap::locks_are_free()
        && pages::locks_are_free()
        && random::locks_are_free()
        && io::locks_are_free()
        && thread::locks_are_free()
        && time::locks_are_free()
        && cputime::locks_are_free()
}

fn freeze(host: &impl Host) -> Result<Held, Error> {
    for _ in 0..FREEZE_ATTEMPTS {
        let held = thread::hold_others();
        if locks_are_free() && host.quiet() {
            return Ok(held);
        }
        held.release();
        microhx_sys::yield_now();
    }
    Err(Error::IllegalOperation)
}

fn image_pages() -> impl Iterator<Item = usize> {
    unsafe extern "C" {
        static __ehdr_start: u8;
    }
    let image = unsafe { Image::at(&raw const __ehdr_start as usize) };
    let bias = image.bias();
    let start = move |s: Segment| bias.wrapping_add(s.vaddr);
    let sealed = image
        .segment(PT_GNU_RELRO)
        .map_or((0, 0), |s| (start(s), start(s) + s.memsz));
    image
        .segments()
        .filter(|s| s.kind == PT_LOAD && s.writable())
        .flat_map(move |s| {
            let first = start(s) & !(PAGE_SIZE - 1);
            let end = (start(s) + s.memsz).next_multiple_of(PAGE_SIZE);
            (first..end).step_by(PAGE_SIZE)
        })
        .filter(move |&page| page < sealed.0 || page + PAGE_SIZE > sealed.1)
}

fn stack_pages(start: &StartInfo) -> impl Iterator<Item = usize> + use<> {
    crate::start::main_stack(start).step_by(PAGE_SIZE)
}

fn start_pages(start: &StartInfo) -> impl Iterator<Item = (usize, Rights)> + use<> {
    let block = &raw const *start as usize;
    let spill = start.spill().unwrap_or(0..0).step_by(PAGE_SIZE);
    stack_pages(start)
        .chain(image_pages())
        .map(|page| (page, Rights::RW))
        .chain(core::iter::once(block).chain(spill).map(|page| (page, Rights::READ)))
}

fn fresh_object(kind: CapKind) -> Option<ObjectType> {
    match kind {
        CapKind::Endpoint => Some(ObjectType::Endpoint),
        CapKind::Notification => Some(ObjectType::Notification),
        CapKind::Reply => Some(ObjectType::Reply),
        CapKind::Timer => Some(ObjectType::Timer),
        _ => None,
    }
}

fn frame_item(slot: CPtr, made: bool, size_bits: usize, at: Option<usize>) -> Item {
    let (rights, attrs) = at.and_then(pages::access_at).unwrap_or((Rights::RW, 0));
    let content = match (made, at) {
        (false, _) => Content::Shared(slot),
        (true, Some(va)) => Content::Mapped(va),
        (true, None) => Content::Unmapped(slot),
    };
    Item::Page(Page {
        content,
        slot,
        large: 1 << size_bits == LARGE_PAGE_SIZE,
        at,
        rights,
        attrs,
    })
}

fn describe(cnode: CPtr, slot: CPtr, made: bool) -> Option<Item> {
    let found = cnode_describe(cnode, slot, CPTR_DEPTH).ok()?;
    match (found.kind, made) {
        (CapKind::Frame, _) => Some(frame_item(slot, made, found.size_bits, found.mapped_at)),
        (kind, true) => fresh_object(kind).map(|object| Item::Object(slot, object)),
        (CapKind::Endpoint, false) => Some(Item::Capability(slot)),
        _ => None,
    }
}

#[derive(Default)]
struct Needs {
    slots: usize,
    large_bytes: usize,
    bytes: usize,
    tables: usize,
}

struct Plan {
    items: Vec<Item>,
    bare: Vec<CPtr>,
    homes: Vec<usize>,
    stale: Vec<CPtr>,
    tables: Vec<CPtr>,
    leaves: Vec<CPtr>,
    scratch: Vec<CPtr>,
    idle: Vec<CPtr>,
    top: CPtr,
    window: usize,
    large_window: usize,
}

impl Drop for Plan {
    fn drop(&mut self) {
        let singles = [&self.bare, &self.tables, &self.leaves, &self.scratch];
        for &slot in singles.into_iter().flatten().chain([&self.top]) {
            let _ = space::destroy(slot);
        }
        space::release(self.window, BATCH * PAGE_SIZE);
        space::release(self.large_window, 2 * LARGE_PAGE_SIZE);
    }
}

impl Plan {
    fn survey(&mut self, nursery: &Nursery, cnode: CPtr, start: &StartInfo) {
        each_live_slot(start.empty.start, &self.idle, |slot, made| {
            match describe(cnode, slot, made) {
                Some(Item::Page(Page { at: Some(va), .. })) if !made && self.homes.binary_search(&va).is_ok() => {
                    self.stale.push(slot);
                }
                Some(item) if self.items.len() < self.items.capacity() => self.items.push(item),
                _ => {}
            }
        });
        let vacant = |slot: CPtr| {
            cnode_describe(nursery.cnode, slot, CPTR_DEPTH).is_ok_and(|found| found.kind == CapKind::Empty)
        };
        let given = crate::names().map(|(_, slot)| slot).filter(|&slot| vacant(slot));
        self.items.extend(
            given
                .filter_map(|slot| describe(cnode, slot, false))
                .take(NAMES_AT_MOST),
        );
    }

    fn settle_in_child(self, cnode: CPtr) {
        let unused = [&self.tables, &self.leaves, &self.scratch, &self.stale];
        for &slot in unused.into_iter().flatten().chain([&self.top]) {
            if cnode_describe(cnode, slot, CPTR_DEPTH).is_ok_and(|found| found.kind == CapKind::Empty) {
                space::free_slot(slot);
            }
        }
        space::release(self.window, BATCH * PAGE_SIZE);
        space::release(self.large_window, 2 * LARGE_PAGE_SIZE);
        let mut settled = ManuallyDrop::new(self);
        drop(core::mem::take(&mut settled.items));
        drop(core::mem::take(&mut settled.homes));
        drop(core::mem::take(&mut settled.idle));
        pages::forget_idle_frames();
        let plan = &mut *settled;
        for slots in [
            &mut plan.bare,
            &mut plan.stale,
            &mut plan.tables,
            &mut plan.leaves,
            &mut plan.scratch,
        ] {
            drop(core::mem::take(slots));
        }
    }
}

fn slots(count: usize) -> Result<Vec<CPtr>, Error> {
    let mut taken = Vec::new();
    taken.try_reserve_exact(count).map_err(|_| Error::NotEnoughMemory)?;
    for _ in 0..count {
        match space::alloc_slot() {
            Ok(slot) => taken.push(slot),
            Err(e) => {
                taken.into_iter().for_each(space::free_slot);
                return Err(e);
            }
        }
    }
    Ok(taken)
}

struct Forking<'a, H> {
    host: &'a mut H,
    nursery: &'a Nursery,
    replacements: &'a [Replacement],
    start: &'static StartInfo,
    shape: Shape,
    cnode: CPtr,
    plan: Plan,
    tables_used: usize,
    batches: bool,
    will: *mut Will,
    outcome: Result<(), Error>,
}

fn each_live_slot(first: CPtr, idle: &[CPtr], mut visit: impl FnMut(CPtr, bool)) {
    space::each_slot(first, |slot, made| {
        if idle.binary_search(&slot).is_err() {
            visit(slot, made);
        }
    });
}

fn needs(cnode: CPtr, shape: &Shape, start: &StartInfo, idle: &[CPtr]) -> Needs {
    let mut needs = Needs::default();
    each_live_slot(start.empty.start, idle, |slot, made| {
        needs.slots += 1;
        let Ok(found) = cnode_describe(cnode, slot, CPTR_DEPTH) else {
            return;
        };
        match (found.kind, made) {
            (CapKind::Frame, true) if 1 << found.size_bits == LARGE_PAGE_SIZE => needs.large_bytes += LARGE_PAGE_SIZE,
            (CapKind::Frame, true) => needs.bytes += 1 << found.size_bits,
            (CapKind::PageTable, _) => needs.tables += 1,
            (kind, true) if fresh_object(kind).is_some() => needs.bytes += 1 << TIMER_BITS.max(NOTIFICATION_BITS),
            _ => {}
        }
    });
    needs.tables += SPARE_TABLES;
    let leaves = (shape.cnodes - 1) << (LEAF_CNODE_BITS + SLOT_BITS);
    let bare = start_pages(start).count() * PAGE_SIZE;
    needs.bytes += needs.tables * PAGE_SIZE + leaves + bare + PAGE_SIZE + SPARE_BYTES;
    needs
}

fn grant_all(host: &mut impl Host, mut bytes: usize, will: &mut Will) -> Result<(), Error> {
    while bytes > 0 {
        let wanted = (bytes.ilog2() as u8).clamp(SMALLEST_GRANT_BITS, LARGEST_GRANT_BITS);
        let place = will.grants.get_mut(will.granted).ok_or(Error::NotEnoughMemory)?;
        *place = Grant {
            untyped: host.grant(wanted).ok_or(Error::NotEnoughMemory)?,
            size_bits: wanted,
        };
        will.granted += 1;
        bytes = bytes.saturating_sub(1 << wanted);
    }
    Ok(())
}

fn plan(needs: &Needs, shape: &Shape, start: &StartInfo, idle: Vec<CPtr>) -> Result<Plan, Error> {
    let mut items = Vec::new();
    items
        .try_reserve_exact(needs.slots + SPARE_ITEMS)
        .map_err(|_| Error::NotEnoughMemory)?;
    let window = space::reserve(BATCH * PAGE_SIZE)?;
    let large_window = space::reserve(2 * LARGE_PAGE_SIZE)?;
    let mut plan = Plan {
        items,
        bare: Vec::new(),
        homes: Vec::new(),
        stale: Vec::new(),
        tables: Vec::new(),
        leaves: Vec::new(),
        scratch: Vec::new(),
        idle,
        top: space::alloc_slot()?,
        window,
        large_window,
    };
    plan.homes = start_pages(start).map(|(page, _)| page).collect();
    plan.homes.sort_unstable();
    plan.stale
        .try_reserve_exact(plan.homes.len())
        .map_err(|_| Error::NotEnoughMemory)?;
    plan.bare = slots(start_pages(start).count())?;
    plan.tables = slots(needs.tables)?;
    plan.leaves = slots(shape.cnodes - 1)?;
    plan.scratch = slots(BATCH)?;
    Ok(plan)
}

impl<H: Host> Forking<'_, H> {
    fn grants(&self) -> &[Grant] {
        let will = unsafe { &*self.will };
        &will.grants[..will.granted]
    }

    fn retype_at(
        &self,
        object: ObjectType,
        bits: usize,
        root: CPtr,
        node: (usize, usize),
        slots: (usize, usize),
    ) -> Result<(), Error> {
        let grants = self.grants();
        let mut forward = grants.iter();
        let mut backward = grants.iter().rev();
        let next = move || match object {
            ObjectType::LargeFrame => forward.next(),
            _ => backward.next(),
        };
        for grant in core::iter::from_fn(next) {
            match untyped_retype(grant.untyped, object, bits, root, node.0, node.1, slots.0, slots.1) {
                Err(Error::NotEnoughMemory) => {}
                done => return done,
            }
        }
        Err(Error::NotEnoughMemory)
    }

    fn retype_here(&self, object: ObjectType, bits: usize, slot: CPtr) -> Result<(), Error> {
        let at = self.shape.address(slot);
        self.retype_at(
            object,
            bits,
            self.shape.top,
            (at.cnode, self.shape.top_depth),
            (at.index, 1),
        )
    }

    fn child_node(&self, slot: CPtr) -> (CPtr, usize, usize) {
        let at = self.shape.address(slot);
        match at.cnode {
            0 => (self.nursery.cnode, at.index, CPTR_DEPTH),
            leaf => (self.plan.leaves[leaf - 1], at.index, LEAF_CNODE_BITS),
        }
    }

    fn retype_there(&self, object: ObjectType, slot: CPtr) -> Result<(), Error> {
        let (root, index, _) = self.child_node(slot);
        self.retype_at(object, 0, root, (0, 0), (index, 1))
    }

    fn hand_over(&self, from: CPtr, slot: CPtr) -> Result<(), Error> {
        let (root, index, depth) = self.child_node(slot);
        cnode_move(root, index, depth, self.cnode, from, CPTR_DEPTH)
    }

    fn build_cspace(&mut self) -> Result<(), Error> {
        let shape = self.shape;
        let plain = self.plan.scratch[0];
        let top = self.plan.top;
        self.retype_here(ObjectType::CNode, TOP_CNODE_BITS, plain)?;
        let guard = shape.top_depth - TOP_CNODE_BITS;
        cnode_mutate(self.cnode, top, CPTR_DEPTH, self.cnode, plain, CPTR_DEPTH, guard)?;
        let node = |index: usize, from: CPtr, bits: usize| {
            cnode_mint(
                top,
                index,
                shape.top_depth,
                self.cnode,
                from,
                CPTR_DEPTH,
                Rights::ALL,
                shape.level_bits - bits,
            )
        };
        node(0, self.nursery.cnode, shape.root_bits)?;
        for (i, &leaf) in self.plan.leaves.iter().enumerate() {
            self.retype_here(ObjectType::CNode, LEAF_CNODE_BITS, leaf)?;
            node(1 + i, leaf, LEAF_CNODE_BITS)?;
        }
        Ok(())
    }

    fn add_table_there(&mut self, at: usize) -> Result<(), Error> {
        let slot = *self.plan.tables.get(self.tables_used).ok_or(Error::NotEnoughMemory)?;
        self.tables_used += 1;
        self.retype_here(ObjectType::PageTable, 0, slot)?;
        page_table_map(slot, self.nursery.vspace, at)?;
        self.hand_over(slot, slot)
    }

    fn map_there(&mut self, frame: CPtr, page: &Page) -> Result<(), Error> {
        let Some(at) = page.at else {
            return Ok(());
        };
        for _ in 0..MAX_PAGING_LEVELS {
            match frame_map(frame, self.nursery.vspace, at, page.rights, page.attrs) {
                Err(Error::FailedLookup) => self.add_table_there(at)?,
                done => return done,
            }
        }
        Err(Error::FailedLookup)
    }

    fn share(&mut self, page: &Page, frame: CPtr) -> Result<(), Error> {
        let copy = self.plan.scratch[0];
        cnode_copy(self.cnode, copy, CPTR_DEPTH, self.cnode, frame, CPTR_DEPTH, Rights::ALL)?;
        self.map_there(copy, page)?;
        self.hand_over(copy, page.slot)
    }

    fn fill(&self, page: &Page, target: usize, peek: usize) -> Result<(), Error> {
        let bytes = if page.large { LARGE_PAGE_SIZE } else { PAGE_SIZE };
        let copy = |from: usize| unsafe {
            core::ptr::copy_nonoverlapping(from as *const u8, target as *mut u8, bytes);
        };
        match page.content {
            Content::Mapped(from) => copy(from),
            Content::Unmapped(frame) => {
                space::map_frame(frame, peek, Rights::READ)?;
                copy(peek);
                frame_unmap(frame)?;
            }
            Content::Shared(_) => {}
        }
        if page.attrs != 0 {
            crate::cache::sync_instructions(target, bytes);
        }
        Ok(())
    }

    fn duplicate(&mut self, page: &Page, scratch: usize) -> Result<(), Error> {
        let frame = self.plan.scratch[scratch];
        let (object, target, peek) = match page.large {
            true => {
                let window = self.plan.large_window.next_multiple_of(LARGE_PAGE_SIZE);
                (ObjectType::LargeFrame, window, None)
            }
            false => {
                let window = self.plan.window + scratch * PAGE_SIZE;
                (
                    ObjectType::SmallFrame,
                    window,
                    Some(self.plan.window + (BATCH - 1) * PAGE_SIZE),
                )
            }
        };
        self.retype_here(object, 0, frame)?;
        space::map_frame(frame, target, Rights::RW)?;
        match (page.content, peek) {
            (Content::Unmapped(_), None) => return Err(Error::IllegalOperation),
            (_, peek) => self.fill(page, target, peek.unwrap_or(target))?,
        }
        frame_unmap(frame)?;
        self.map_there(frame, page)?;
        self.hand_over(frame, page.slot)
    }

    fn run_length(&self, items: &[Item]) -> usize {
        let Some(first) = items.first().and_then(Item::small_page) else {
            return 1;
        };
        let node = self.shape.address(first.slot).cnode;
        let run = items.iter().take(BATCH).enumerate().take_while(|(i, item)| {
            item.small_page()
                .is_some_and(|page| page.continues(first, *i) && self.shape.address(page.slot).cnode == node)
        });
        run.count().max(1)
    }

    fn slots_there(&self, first: CPtr, count: usize) -> SlotRange {
        let (root, first, depth) = self.child_node(first);
        SlotRange {
            root,
            first,
            depth,
            count,
        }
    }

    fn copy_contents(&self, pages: &[Item], frames: SlotRange) -> Result<(), Error> {
        let scratch = &self.plan.scratch[..pages.len()];
        let here = SlotRange {
            root: self.cnode,
            first: scratch[0],
            depth: CPTR_DEPTH,
            count: pages.len(),
        };
        let copied = cnode_copy_range(here, frames.root, frames.first, frames.depth, Rights::ALL);
        whole(copied, pages.len())?;
        space::map_frames(scratch, self.plan.window, Rights::RW)?;
        for (i, page) in pages.iter().filter_map(Item::small_page).enumerate() {
            let target = self.plan.window + i * PAGE_SIZE;
            self.fill(page, target, target)?;
        }
        cnode_unmap_frames(here)?;
        cnode_delete_range(here)
    }

    fn map_run_there(&mut self, pages: &[Item]) -> Result<(), Error> {
        let mut done = 0;
        while let Some(first) = pages.get(done).and_then(Item::small_page) {
            let Some(at) = first.at else {
                done += 1;
                continue;
            };
            let rest = pages[done..].iter().filter_map(Item::small_page).enumerate();
            let count = rest.take_while(|(i, page)| page.follows(first, *i)).count();
            let frames = self.slots_there(first.slot, count);
            match cnode_map_frames(frames, self.nursery.vspace, at, first.rights, first.attrs) {
                Ok(0) => return Err(Error::RangeError),
                Ok(mapped) => done += mapped,
                Err(Error::FailedLookup) => self.add_table_there(at)?,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn bring_run(&mut self, pages: &[Item]) -> Result<(), Error> {
        let Some(&first) = pages.first().and_then(Item::small_page) else {
            return Err(Error::InvalidArgument);
        };
        let frames = self.slots_there(first.slot, pages.len());
        match first.content {
            Content::Shared(frame) => {
                let copied = cnode_copy_range(frames, self.cnode, frame, CPTR_DEPTH, Rights::ALL);
                whole(copied, pages.len())?;
            }
            _ => {
                let slots = (frames.first, pages.len());
                match self.retype_at(ObjectType::SmallFrame, 0, frames.root, (0, 0), slots) {
                    Err(Error::NotEnoughMemory) => return pages.iter().try_for_each(|item| self.bring(item)),
                    done => done?,
                }
                self.copy_contents(pages, frames)?;
            }
        }
        self.map_run_there(pages)
    }

    fn bring_all(&mut self, items: &[Item]) -> Result<(), Error> {
        let mut left = items;
        while let Some(first) = left.first() {
            let count = match self.batches {
                true => self.run_length(left),
                false => 1,
            };
            let (run, rest) = left.split_at(count);
            match count {
                1 => self.bring(first)?,
                _ => self.bring_run(run)?,
            }
            left = rest;
        }
        Ok(())
    }

    fn bring(&mut self, item: &Item) -> Result<(), Error> {
        match *item {
            Item::Page(page) => match page.content {
                Content::Shared(frame) => self.share(&page, frame),
                _ => self.duplicate(&page, 0),
            },
            Item::Object(slot, object) => self.retype_there(object, slot),
            Item::Capability(slot) => {
                let from = self
                    .replacements
                    .iter()
                    .find(|r| r.slot == slot)
                    .map_or(slot, |r| r.with);
                let (root, index, depth) = self.child_node(slot);
                cnode_copy(root, index, depth, self.cnode, from, CPTR_DEPTH, Rights::ALL)
            }
        }
    }

    fn deliver(&mut self) -> Result<(), Error> {
        self.build_cspace()?;
        let items = core::mem::take(&mut self.plan.items);
        let brought = self.bring_everything(&items);
        self.plan.items = items;
        brought?;
        self.finish()
    }

    fn bring_everything(&mut self, items: &[Item]) -> Result<(), Error> {
        for item in items.iter().filter(|item| item.is_large()) {
            self.bring(item)?;
        }
        for small in items.split(Item::is_large) {
            self.bring_all(small)?;
        }
        let mut first = 0;
        while first < self.plan.bare.len() {
            let mut batch = [Item::Capability(0); BATCH];
            let slots = self.plan.bare[first..].iter();
            let pages = start_pages(self.start).skip(first);
            let count = batch
                .iter_mut()
                .zip(slots.zip(pages))
                .map(|(place, (&slot, (at, rights)))| {
                    *place = Item::Page(Page {
                        content: Content::Mapped(at),
                        slot,
                        large: false,
                        at: Some(at),
                        rights,
                        attrs: 0,
                    });
                })
                .count();
            self.bring_all(&batch[..count])?;
            first += count.max(1);
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<(), Error> {
        for i in 0..self.grants().len() {
            let untyped = self.grants()[i].untyped;
            self.hand_over(untyped, untyped)?;
        }
        let top = self.plan.top;
        self.hand_over(top, self.shape.top)?;
        let will = unsafe { &*self.will };
        let launch = Launch {
            entry: reborn as extern "C" fn(usize) -> ! as usize,
            stack: (will.point.stack() & !(STACK_ALIGN - 1)) - ENTRY_STACK_OFFSET,
            argument: self.will as usize,
            thread_pointer: crate::tls::current_pointer(),
        };
        match self.host.start(&launch) {
            true => Ok(()),
            false => Err(Error::IllegalOperation),
        }
    }
}

extern "C" fn deliver<H: Host>(forking: *mut c_void) -> *mut c_void {
    let forking = unsafe { &mut *forking.cast::<Forking<H>>() };
    forking.outcome = forking.deliver();
    PARENT as *mut c_void
}

#[inline(never)]
fn take_over(will: &Will) {
    let Some(start) = crate::start_info() else {
        crate::trap()
    };
    microhx_sys::set_ipc_buffer(start.ipc_buffer);
    if tcb_set_space(start.tcb, start.exit, will.top, start.vspace).is_err() {
        crate::trap()
    }
    crate::signal::become_only(start.tcb);
    thread::become_only(start.tcb);
    let granted = will.grants[..will.granted].iter().map(|g| (g.size_bits, g.untyped));
    space::adopt_memory(granted.chain([(start.untyped_bits[0], start.untyped.start)]));
    cputime::start_over(start.sched_context);
    time::forget_sleepers();
    random::absorb(&will.seed);
}

extern "C" fn reborn(will: usize) -> ! {
    let will = unsafe { &*(will as *const Will) };
    take_over(will);
    unsafe { leave_to(&raw const will.point, CHILD) }
}

fn fork_frozen<H: Host>(
    nursery: &Nursery,
    host: &mut H,
    replacements: &[Replacement],
    start: &'static StartInfo,
) -> Result<Side, Error> {
    let shape = space::shape().ok_or(Error::IllegalOperation)?;
    let cnode = space::cnode();
    let mut will = Will {
        point: ExitPoint::new(),
        top: shape.top,
        grants: [Grant {
            untyped: 0,
            size_bits: 0,
        }; MAX_GRANTS],
        granted: 0,
        seed: [0; SEED_BYTES],
    };
    random::fill(&mut will.seed);
    let idle = pages::idle_frames();
    let expected = needs(cnode, &shape, start, &idle);
    let planned = plan(&expected, &shape, start, idle).and_then(|plan| {
        let needs = needs(cnode, &shape, start, &plan.idle);
        grant_all(host, needs.large_bytes, &mut will)?;
        grant_all(host, needs.bytes, &mut will)?;
        Ok(plan)
    });
    let divided = planned.and_then(|mut plan| {
        plan.survey(nursery, cnode, start);
        let batches = {
            let first = plan.scratch[0];
            plan.scratch.iter().enumerate().all(|(i, &slot)| slot == first + i)
                && shape.address(first).cnode == shape.address(first + BATCH - 1).cnode
        };
        let mut forking = Forking {
            host,
            nursery,
            replacements,
            start,
            shape,
            cnode,
            plan,
            tables_used: 0,
            batches,
            will: &raw mut will,
            outcome: Err(Error::IllegalOperation),
        };
        let argument = (&raw mut forking).cast::<c_void>();
        let side = unsafe { run_catching(deliver::<H>, argument, &raw mut (*forking.will).point) };
        if side == CHILD {
            forking.plan.settle_in_child(cnode);
            return Ok(Side::Child);
        }
        forking.outcome.map(|()| Side::Parent)
    });
    if divided != Ok(Side::Child) {
        will.grants[..will.granted].iter().for_each(|grant| {
            let _ = space::destroy(grant.untyped);
        });
    }
    divided
}

pub fn fork<H: Host>(nursery: &Nursery, host: &mut H, replacements: &[Replacement]) -> Result<Side, Error> {
    let start = crate::start_info().ok_or(Error::IllegalOperation)?;
    let held = freeze(host)?;
    let divided = fork_frozen(nursery, host, replacements, start);
    match divided {
        Ok(Side::Child) => core::mem::forget(held),
        _ => held.release(),
    }
    divided
}
