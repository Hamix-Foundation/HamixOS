use core::ops::Range;
use core::sync::atomic::{AtomicUsize, Ordering};

use hxabi::start::StartInfo;
use microhx_sys::abi::bootinfo::{MAX_UNTYPEDS, SLOT_CNODE, SLOT_TCB, SLOT_VSPACE, SlotRegion};
use microhx_sys::abi::message::receive_window;
use microhx_sys::abi::object::{MAX_SLOT_RANGE, SLOT_BITS};
use microhx_sys::abi::{BootInfo, CPtr, CapKind, Error, MessageInfo, ObjectType, Rights};
use microhx_sys::invoke::{
    SlotRange, cnode_delete, cnode_delete_range, cnode_describe, cnode_map_frames, cnode_mint, cnode_mutate,
    cnode_revoke, cnode_unmap_frames, frame_map, page_table_map, tcb_set_space, untyped_retype,
};

use crate::sync::Mutex;

pub const PAGE_SIZE: usize = 4096;
pub const LARGE_PAGE_SIZE: usize = 2 << 20;
const CPTR_DEPTH: usize = usize::BITS as usize;
const MAX_PAGING_LEVELS: usize = 8;
const HEAP_SHARE: usize = 8;
const WORD_BITS: usize = u64::BITS as usize;
const MAX_ROOT_BITS: usize = 16;
const TOP_BITS: usize = 5;
const LEAF_BITS: usize = 12;
const MAX_CNODES: usize = 1 << TOP_BITS;
const LEAF_SLOTS: usize = 1 << LEAF_BITS;
const MAX_SLOTS: usize = (1 << MAX_ROOT_BITS) + (MAX_CNODES - 1) * LEAF_SLOTS;
const SLOT_WORDS: usize = MAX_SLOTS / WORD_BITS;
const GROW_RESERVE: usize = 2;
const SMALLEST_GROWTH_BITS: u8 = 20;
const LARGEST_GROWTH_BITS: u8 = 23;
const GROWTH_SHARE_BITS: u8 = 2;
const LARGE_PAGE_BITS: u8 = LARGE_PAGE_SIZE.trailing_zeros() as u8;
const MAP_SHIFT_SHARE: usize = 16;

pub fn runs(slots: &[CPtr]) -> impl Iterator<Item = Range<usize>> {
    let mut start = 0;
    core::iter::from_fn(move || {
        let first = *slots.get(start)?;
        let follows = slots[start..]
            .iter()
            .take(MAX_SLOT_RANGE)
            .enumerate()
            .take_while(|&(i, &slot)| slot == first + i);
        let run = start..start + follows.count();
        start = run.end;
        Some(run)
    })
}

fn object_bits(ty: ObjectType, bits: usize) -> u8 {
    let size = match ty {
        ObjectType::CNode => bits + SLOT_BITS,
        _ => ty.fixed_size_bits().unwrap_or(bits),
    };
    size as u8
}

fn random_steps(span: usize, step: usize) -> usize {
    crate::random::below((span / step) as u64) as usize
}

const fn guard_data(guard_bits: usize) -> usize {
    guard_bits
}

#[derive(Clone, Copy)]
struct Tiers {
    level_bits: usize,
    top: CPtr,
}

impl Tiers {
    const fn top_depth(self) -> usize {
        CPTR_DEPTH - self.level_bits
    }

    const fn cptr(self, cnode: usize, index: usize) -> CPtr {
        cnode << self.level_bits | index
    }

    const fn split(self, cptr: CPtr) -> (usize, usize) {
        (cptr >> self.level_bits, cptr & ((1 << self.level_bits) - 1))
    }
}

struct Slots {
    made: [u64; SLOT_WORDS],
    used: [u64; SLOT_WORDS],
    root_slots: usize,
    first: usize,
    capacity: usize,
    tiers: Option<Tiers>,
    hint: usize,
    free: usize,
}

impl Slots {
    const EMPTY: Self = Self {
        made: [0; SLOT_WORDS],
        used: [!0; SLOT_WORDS],
        root_slots: 0,
        first: 0,
        capacity: 0,
        tiers: None,
        hint: 0,
        free: 0,
    };

    fn init(&mut self, region: SlotRegion, root_bits: usize) {
        self.root_slots = 1 << root_bits.min(MAX_ROOT_BITS);
        self.first = region.start;
        self.capacity = self.root_slots;
        (region.start..region.end.min(self.root_slots)).for_each(|s| self.mark_free(s));
    }

    fn cnodes(&self) -> usize {
        1 + (self.capacity - self.root_slots) / LEAF_SLOTS
    }

    fn add_cnode(&mut self) {
        let first = self.capacity;
        self.capacity += LEAF_SLOTS;
        (first..self.capacity).for_each(|s| self.mark_free(s));
    }

    fn mark_free(&mut self, linear: usize) {
        self.used[linear / WORD_BITS] &= !(1 << (linear % WORD_BITS));
        self.made[linear / WORD_BITS] &= !(1 << (linear % WORD_BITS));
        self.free += 1;
    }

    fn mark_made(&mut self, slot: CPtr) {
        if let Some(linear) = self.linear(slot) {
            self.made[linear / WORD_BITS] |= 1 << (linear % WORD_BITS);
        }
    }

    fn is_made(&self, linear: usize) -> bool {
        self.made[linear / WORD_BITS] & (1 << (linear % WORD_BITS)) != 0
    }

    fn is_used(&self, linear: usize) -> bool {
        self.used[linear / WORD_BITS] & (1 << (linear % WORD_BITS)) != 0
    }

    fn cptr(&self, linear: usize) -> CPtr {
        match (linear.checked_sub(self.root_slots), self.tiers) {
            (Some(leaf), Some(t)) => t.cptr(1 + leaf / LEAF_SLOTS, leaf % LEAF_SLOTS),
            _ => linear,
        }
    }

    fn linear(&self, cptr: CPtr) -> Option<usize> {
        let (cnode, index) = self.tiers.map_or((0, cptr), |t| t.split(cptr));
        let linear = match cnode {
            0 => Some(index).filter(|&i| i < self.root_slots),
            c => Some(index)
                .filter(|&i| i < LEAF_SLOTS)
                .map(|i| self.root_slots + (c - 1) * LEAF_SLOTS + i),
        }?;
        (linear < self.capacity).then_some(linear)
    }

    fn alloc(&mut self) -> Option<CPtr> {
        let words = self.capacity.div_ceil(WORD_BITS);
        let i = (0..words)
            .map(|k| (self.hint + k) % words)
            .find(|&i| self.used[i] != !0)?;
        let bit = self.used[i].trailing_ones() as usize;
        self.used[i] |= 1 << bit;
        self.hint = i;
        self.free -= 1;
        Some(self.cptr(i * WORD_BITS + bit))
    }

    fn alloc_run(&mut self, count: usize) -> Option<CPtr> {
        if count == 0 || count > WORD_BITS {
            return None;
        }
        let words = self.capacity.div_ceil(WORD_BITS);
        let run = u64::MAX >> (WORD_BITS - count);
        for k in 0..words {
            let i = (self.hint + k) % words;
            let free = !self.used[i];
            let starts = (1..count).fold(free, |s, shift| s & free >> shift);
            if starts != 0 {
                let bit = starts.trailing_zeros() as usize;
                self.used[i] |= run << bit;
                self.hint = i;
                self.free -= count;
                return Some(self.cptr(i * WORD_BITS + bit));
            }
        }
        None
    }

    fn release(&mut self, slot: CPtr) {
        let Some(linear) = self.linear(slot).filter(|&linear| linear >= self.first) else {
            return;
        };
        let (word, bit) = (linear / WORD_BITS, linear % WORD_BITS);
        if self.used[word] & (1 << bit) != 0 {
            self.mark_free(linear);
        }
    }
}

type Extent = (usize, usize);

const INLINE_RANGES: usize = 64;
const RANGES_PER_PAGE: usize = PAGE_SIZE / size_of::<Extent>();
const RANGE_TABLE_PAGES: usize = 64;

struct Released {
    inline: [Extent; INLINE_RANGES],
    table: Option<usize>,
    table_pages: usize,
    count: usize,
}

impl Released {
    const EMPTY: Self = Self {
        inline: [(0, 0); INLINE_RANGES],
        table: None,
        table_pages: 0,
        count: 0,
    };

    const fn capacity(&self) -> usize {
        match self.table_pages {
            0 => INLINE_RANGES,
            pages => pages * RANGES_PER_PAGE,
        }
    }

    const fn is_full(&self) -> bool {
        self.count == self.capacity()
    }

    fn ranges(&mut self) -> &mut [Extent] {
        match self.table.filter(|_| self.table_pages != 0) {
            Some(table) => unsafe { core::slice::from_raw_parts_mut(table as *mut Extent, self.capacity()) },
            None => &mut self.inline,
        }
    }

    fn live(&mut self) -> &mut [Extent] {
        let count = self.count;
        &mut self.ranges()[..count]
    }

    fn adopt_page(&mut self) {
        let first = self.table_pages == 0;
        let inline = self.inline;
        self.table_pages += 1;
        if first {
            self.ranges()[..INLINE_RANGES].copy_from_slice(&inline);
        }
    }

    fn remove(&mut self, i: usize) -> Extent {
        let last = self.count - 1;
        self.live().swap(i, last);
        self.count = last;
        self.ranges()[last]
    }

    fn take(&mut self, bytes: usize) -> Option<usize> {
        let needed = bytes.checked_add(PAGE_SIZE)?;
        let (i, &mut (start, end)) = self
            .live()
            .iter_mut()
            .enumerate()
            .filter(|(_, (start, end))| *end - *start >= needed)
            .min_by_key(|(_, (start, end))| *end - *start)?;
        if end - start == needed {
            self.remove(i);
        } else {
            self.live()[i].0 = start + needed;
        }
        Some(start + PAGE_SIZE)
    }

    fn put(&mut self, mut start: usize, mut end: usize, next: &mut usize) {
        while let Some(i) = self.live().iter().position(|&(s, e)| e == start || s == end) {
            let (s, e) = self.remove(i);
            start = start.min(s);
            end = end.max(e);
        }
        if end == *next {
            *next = start;
            return;
        }
        if !self.is_full() {
            self.count += 1;
            if let Some(slot) = self.live().last_mut() {
                *slot = (start, end);
            }
            return;
        }
        let smallest = self
            .live()
            .iter_mut()
            .min_by_key(|(s, e)| *e - *s)
            .filter(|(s, e)| *e - *s < end - start);
        if let Some(range) = smallest {
            *range = (start, end);
        }
    }
}

struct Memory {
    untyped: [CPtr; MAX_UNTYPEDS],
    fits_large: [bool; MAX_UNTYPEDS],
    count: usize,
    current: usize,
    granted: usize,
}

impl Memory {
    const EMPTY: Self = Self {
        untyped: [0; MAX_UNTYPEDS],
        fits_large: [false; MAX_UNTYPEDS],
        count: 0,
        current: 0,
        granted: 0,
    };

    fn load_root(&mut self, bi: &BootInfo) {
        let list = &bi.untyped_list[..bi.untyped.len().min(MAX_UNTYPEDS)];
        let home = if bi.clusters < 2 { 0 } else { bi.cpu_cluster[0] };
        self.load(
            list.iter()
                .enumerate()
                .filter(|(_, u)| u.is_device == 0 && (bi.clusters < 2 || u.cluster == home))
                .map(|(i, u)| (u.size_bits, bi.untyped.start + i)),
        );
    }

    fn load_child(&mut self, si: &StartInfo) {
        let count = si.untyped.len().min(si.untyped_bits.len());
        self.load((0..count).map(|i| (si.untyped_bits[i], si.untyped.start + i)));
    }

    fn load(&mut self, untyped: impl Iterator<Item = (u8, CPtr)>) {
        let mut usable: [(u8, CPtr); MAX_UNTYPEDS] = [(0, 0); MAX_UNTYPEDS];
        let mut count = 0;
        for (slot, u) in usable.iter_mut().zip(untyped) {
            *slot = u;
            count += 1;
        }
        usable[..count].sort_unstable_by_key(|&(bits, _)| bits);
        self.count = 0;
        self.current = 0;
        for &(bits, cptr) in &usable[..count] {
            self.add(cptr, bits >= LARGE_PAGE_BITS);
        }
        self.granted = usable[..count].iter().map(|&(bits, _)| 1usize << bits).sum();
    }

    fn is_full(&self) -> bool {
        self.count >= MAX_UNTYPEDS
    }

    fn is_crowded(&self) -> bool {
        self.count >= MAX_UNTYPEDS / 2
    }

    fn yield_to_small(&mut self) -> bool {
        let held = &mut self.fits_large[self.current..self.count];
        held.iter_mut()
            .find(|fits_large| **fits_large)
            .is_some_and(|fits_large| core::mem::replace(fits_large, false))
    }

    fn add(&mut self, untyped: CPtr, fits_large: bool) {
        self.untyped[self.count] = untyped;
        self.fits_large[self.count] = fits_large;
        self.count += 1;
    }

    fn growth_bits(&self) -> u8 {
        (self.granted.max(1).ilog2() as u8)
            .saturating_sub(GROWTH_SHARE_BITS)
            .clamp(SMALLEST_GROWTH_BITS, LARGEST_GROWTH_BITS)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemorySource {
    pub endpoint: CPtr,
    pub ordinal: usize,
    pub reply: usize,
}

pub struct Space {
    slots: Slots,
    memory: Memory,
    source: Option<MemorySource>,
    cnode: CPtr,
    vspace: CPtr,
    next: usize,
    end: usize,
    released: Released,
    heap: (usize, usize),
    sched_control: SlotRegion,
    cpus: usize,
    priority: usize,
    fault_endpoint: CPtr,
}

static CNODE: AtomicUsize = AtomicUsize::new(0);
static SPACE: Mutex<Space> = Mutex::unattached(Space {
    slots: Slots::EMPTY,
    memory: Memory::EMPTY,
    source: None,
    cnode: 0,
    vspace: 0,
    next: 0,
    end: 0,
    released: Released::EMPTY,
    heap: (0, 0),
    sched_control: SlotRegion { start: 0, end: 0 },
    cpus: 0,
    priority: 0,
    fault_endpoint: 0,
});

fn home_cpus(bi: &BootInfo) -> usize {
    let home = bi.cpu_cluster[0];
    (0..bi.num_nodes.min(bi.cpu_cluster.len()))
        .take_while(|&c| bi.clusters < 2 || bi.cpu_cluster[c] == home)
        .count()
        .max(1)
}

struct Layout {
    empty: SlotRegion,
    tcb: CPtr,
    cnode: CPtr,
    cnode_bits: usize,
    vspace: CPtr,
    user_top: usize,
    sched_control: SlotRegion,
    cpus: usize,
    priority: usize,
    fault_endpoint: CPtr,
}

fn init(layout: Layout, load: impl FnOnce(&mut Memory)) -> Result<(), Error> {
    let wakeup = {
        let mut s = SPACE.lock();
        s.slots.init(layout.empty, layout.cnode_bits);
        load(&mut s.memory);
        s.use_cnode(layout.cnode);
        s.vspace = layout.vspace;
        let heap_bytes = (layout.user_top / HEAP_SHARE) / LARGE_PAGE_SIZE * LARGE_PAGE_SIZE;
        let heap_start = (layout.user_top / 2).next_multiple_of(LARGE_PAGE_SIZE)
            + random_steps(heap_bytes, LARGE_PAGE_SIZE) * LARGE_PAGE_SIZE;
        let heap_end = heap_start + heap_bytes;
        s.heap = (heap_start, heap_end);
        s.next = heap_end + LARGE_PAGE_SIZE + random_steps(layout.user_top / MAP_SHIFT_SHARE, PAGE_SIZE) * PAGE_SIZE;
        s.end = layout.user_top - LARGE_PAGE_SIZE;
        s.sched_control = layout.sched_control;
        s.cpus = layout.cpus;
        s.priority = layout.priority;
        s.fault_endpoint = layout.fault_endpoint;
        s.tier(layout.tcb, layout.cnode_bits)?;
        s.create(ObjectType::Notification, 0)?
    };
    SPACE.attach(wakeup);
    Ok(())
}

pub(crate) fn init_root(bi: &BootInfo) -> Result<(), Error> {
    let layout = Layout {
        empty: bi.empty,
        tcb: SLOT_TCB,
        cnode: SLOT_CNODE,
        cnode_bits: bi.cnode_bits,
        vspace: SLOT_VSPACE,
        user_top: bi.user_top,
        sched_control: bi.sched_control,
        cpus: home_cpus(bi),
        priority: bi.max_priority,
        fault_endpoint: 0,
    };
    init(layout, |m| m.load_root(bi))
}

pub(crate) fn init_child(si: &StartInfo) -> Result<(), Error> {
    let layout = Layout {
        empty: si.empty,
        tcb: si.tcb,
        cnode: si.cnode,
        cnode_bits: si.cnode_bits,
        vspace: si.vspace,
        user_top: si.user_top,
        sched_control: si.sched_control,
        cpus: si.sched_control.len(),
        priority: si.priority,
        fault_endpoint: si.exit,
    };
    init(layout, |m| m.load_child(si))
}

impl Space {
    fn use_cnode(&mut self, cnode: CPtr) {
        self.cnode = cnode;
        CNODE.store(cnode, Ordering::Release);
    }

    fn tier(&mut self, tcb: CPtr, root_bits: usize) -> Result<(), Error> {
        if root_bits == 0 || root_bits > MAX_ROOT_BITS {
            return Err(Error::RangeError);
        }
        let level_bits = root_bits.max(LEAF_BITS) + 1;
        let tiers = Tiers {
            level_bits,
            top: self.slots.alloc().ok_or(Error::NotEnoughMemory)?,
        };
        let plain = self.create(ObjectType::CNode, TOP_BITS)?;
        let top_guard = tiers.top_depth() - TOP_BITS;
        let guarded = cnode_mutate(
            self.cnode,
            tiers.top,
            CPTR_DEPTH,
            self.cnode,
            plain,
            CPTR_DEPTH,
            guard_data(top_guard),
        );
        if let Err(e) = guarded {
            let _ = self.destroy(plain);
            self.slots.release(tiers.top);
            return Err(e);
        }
        self.slots.release(plain);
        let installed = cnode_mint(
            tiers.top,
            0,
            tiers.top_depth(),
            self.cnode,
            self.cnode,
            CPTR_DEPTH,
            Rights::ALL,
            guard_data(level_bits - root_bits),
        )
        .and_then(|()| tcb_set_space(tcb, self.fault_endpoint, tiers.top, self.vspace));
        if let Err(e) = installed {
            let _ = self.destroy(tiers.top);
            return Err(e);
        }
        self.use_cnode(tiers.top);
        self.slots.tiers = Some(tiers);
        Ok(())
    }

    fn grow(&mut self) -> Result<(), Error> {
        crate::ipc::keeping_message(|| self.add_leaf())
    }

    fn add_leaf(&mut self) -> Result<(), Error> {
        let Some(tiers) = self.slots.tiers else {
            return Err(Error::IllegalOperation);
        };
        let index = self.slots.cnodes();
        if index >= MAX_CNODES {
            return Err(Error::NotEnoughMemory);
        }
        let leaf = self.slots.alloc().ok_or(Error::NotEnoughMemory)?;
        self.create_at(leaf, ObjectType::CNode, LEAF_BITS)?;
        let minted = cnode_mint(
            tiers.top,
            index,
            tiers.top_depth(),
            self.cnode,
            leaf,
            CPTR_DEPTH,
            Rights::ALL,
            guard_data(tiers.level_bits - LEAF_BITS),
        );
        if let Err(e) = minted {
            let _ = self.destroy(leaf);
            return Err(e);
        }
        self.slots.add_cnode();
        Ok(())
    }

    fn alloc_slot(&mut self) -> Result<CPtr, Error> {
        if self.slots.free <= GROW_RESERVE {
            let _ = self.grow();
        }
        self.slots.alloc().ok_or(Error::NotEnoughMemory)
    }

    fn alloc_slots(&mut self, count: usize) -> Result<CPtr, Error> {
        if self.slots.free <= GROW_RESERVE + count {
            let _ = self.grow();
        }
        if let Some(first) = self.slots.alloc_run(count) {
            return Ok(first);
        }
        self.grow()?;
        self.slots.alloc_run(count).ok_or(Error::NotEnoughMemory)
    }

    fn retype(&self, untyped: CPtr, ty: ObjectType, bits: usize, slot: CPtr) -> Result<(), Error> {
        self.retype_run(untyped, ty, bits, slot, 1)
    }

    fn range(&self, first: CPtr, count: usize) -> SlotRange {
        SlotRange {
            root: self.cnode,
            first,
            depth: CPTR_DEPTH,
            count,
        }
    }

    fn retype_run(&self, untyped: CPtr, ty: ObjectType, bits: usize, first: CPtr, count: usize) -> Result<(), Error> {
        match self.slots.tiers {
            Some(t) => {
                let (cnode, index) = t.split(first);
                untyped_retype(untyped, ty, bits, t.top, cnode, t.top_depth(), index, count)
            }
            None => untyped_retype(untyped, ty, bits, self.cnode, 0, 0, first, count),
        }
    }

    fn map_run(&mut self, first: CPtr, count: usize, va: usize, rights: Rights) -> Result<(), Error> {
        let mut done = 0;
        while done < count {
            let at = va + done * PAGE_SIZE;
            match cnode_map_frames(self.range(first + done, count - done), self.vspace, at, rights, 0) {
                Ok(mapped) => done += mapped,
                Err(Error::FailedLookup) => self.add_table(at)?,
                Err(e) => {
                    self.unmap_run(first, done);
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    fn unmap_run(&self, first: CPtr, count: usize) {
        if count != 0 {
            let _ = cnode_unmap_frames(self.range(first, count));
        }
    }

    fn create(&mut self, ty: ObjectType, bits: usize) -> Result<CPtr, Error> {
        let slot = self.alloc_slot()?;
        self.create_at(slot, ty, bits).map(|()| slot)
    }

    fn create_at(&mut self, slot: CPtr, ty: ObjectType, bits: usize) -> Result<(), Error> {
        self.create_unmarked(slot, ty, bits)
            .inspect(|()| self.slots.mark_made(slot))
    }

    fn create_unmarked(&mut self, slot: CPtr, ty: ObjectType, bits: usize) -> Result<(), Error> {
        let made = match self.create_from_held(slot, ty, bits) {
            Err(Error::NotEnoughMemory) => self
                .request_memory(ty, bits)
                .and_then(|()| self.create_from_held(slot, ty, bits)),
            done => done,
        };
        made.inspect_err(|_| self.slots.release(slot))
    }

    fn create_from_held(&mut self, slot: CPtr, ty: ObjectType, bits: usize) -> Result<(), Error> {
        if object_bits(ty, bits) >= LARGE_PAGE_BITS {
            return self.create_large(slot, ty, bits);
        }
        match self.create_small(slot, ty, bits) {
            Err(Error::NotEnoughMemory) if self.set_aside_for_small() => self.create_small(slot, ty, bits),
            Err(Error::NotEnoughMemory) => self.create_anywhere(slot, ty, bits),
            done => done,
        }
    }

    fn create_large(&mut self, slot: CPtr, ty: ObjectType, bits: usize) -> Result<(), Error> {
        for could_fit in [true, false] {
            for i in self.memory.current..self.memory.count {
                if self.memory.fits_large[i] != could_fit {
                    continue;
                }
                match self.retype(self.memory.untyped[i], ty, bits, slot) {
                    Ok(()) => {
                        self.memory.fits_large[i] = true;
                        return Ok(());
                    }
                    Err(Error::NotEnoughMemory) if object_bits(ty, bits) == LARGE_PAGE_BITS => {
                        self.memory.fits_large[i] = false;
                    }
                    Err(Error::NotEnoughMemory) => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Err(Error::NotEnoughMemory)
    }

    fn create_small(&mut self, slot: CPtr, ty: ObjectType, bits: usize) -> Result<(), Error> {
        for i in self.memory.current..self.memory.count {
            if self.memory.fits_large[i] {
                continue;
            }
            match self.retype(self.memory.untyped[i], ty, bits, slot) {
                Err(Error::NotEnoughMemory) if i == self.memory.current && ty == ObjectType::SmallFrame => {
                    self.memory.current += 1;
                }
                Err(Error::NotEnoughMemory) => {}
                done => return done,
            }
        }
        Err(Error::NotEnoughMemory)
    }

    fn create_anywhere(&mut self, slot: CPtr, ty: ObjectType, bits: usize) -> Result<(), Error> {
        for i in self.memory.current..self.memory.count {
            match self.retype(self.memory.untyped[i], ty, bits, slot) {
                Err(Error::NotEnoughMemory) => {}
                done => return done,
            }
        }
        Err(Error::NotEnoughMemory)
    }

    fn set_aside_for_small(&mut self) -> bool {
        if self.memory.is_crowded() {
            return self.memory.yield_to_small();
        }
        let Some(slot) = self.slots.alloc() else {
            return false;
        };
        let is_set_aside = self
            .create_large(slot, ObjectType::Untyped, usize::from(LARGE_PAGE_BITS))
            .is_ok();
        match is_set_aside {
            true => self.memory.add(slot, false),
            false => self.slots.release(slot),
        }
        is_set_aside
    }

    fn request_memory(&mut self, ty: ObjectType, bits: usize) -> Result<(), Error> {
        let source = self.source.ok_or(Error::NotEnoughMemory)?;
        let growth = self.memory.growth_bits();
        let needed = object_bits(ty, bits);
        if ty == ObjectType::LargeFrame && needed > growth {
            return Err(Error::NotEnoughMemory);
        }
        if self.memory.is_full() {
            return Err(Error::NotEnoughMemory);
        }
        let slot = self.slots.alloc().ok_or(Error::NotEnoughMemory)?;
        let sizes = [growth.max(needed), needed.max(SMALLEST_GROWTH_BITS)];
        let received = sizes
            .into_iter()
            .find(|&bits| receive_memory(source, self.cnode, slot, bits).is_ok());
        let Some(bits) = received else {
            self.slots.release(slot);
            return Err(Error::NotEnoughMemory);
        };
        self.memory.add(slot, bits >= LARGE_PAGE_BITS);
        self.memory.granted += 1 << bits;
        Ok(())
    }

    fn destroy(&mut self, cap: CPtr) -> Result<(), Error> {
        cnode_delete(self.cnode, cap, CPTR_DEPTH)?;
        self.slots.release(cap);
        Ok(())
    }

    fn map(&mut self, frame: CPtr, va: usize, rights: Rights, attrs: usize) -> Result<(), Error> {
        for _ in 0..MAX_PAGING_LEVELS {
            match frame_map(frame, self.vspace, va, rights, attrs) {
                Err(Error::FailedLookup) => self.add_table(va)?,
                done => return done,
            }
        }
        Err(Error::FailedLookup)
    }

    fn add_table(&mut self, va: usize) -> Result<(), Error> {
        let table = self.create(ObjectType::PageTable, 0)?;
        page_table_map(table, self.vspace, va).inspect_err(|_| {
            let _ = self.destroy(table);
        })
    }

    fn map_all(&mut self, frames: &[CPtr], va: usize, rights: Rights) -> Result<(), Error> {
        for run in runs(frames) {
            if let Err(e) = self.map_run(frames[run.start], run.len(), va + run.start * PAGE_SIZE, rights) {
                self.unmap_all(&frames[..run.start]);
                return Err(e);
            }
        }
        Ok(())
    }

    fn unmap_all(&self, frames: &[CPtr]) {
        runs(frames).for_each(|run| self.unmap_run(frames[run.start], run.len()));
    }

    fn destroy_all(&mut self, slots: &[CPtr]) -> Result<(), Error> {
        let mut result = Ok(());
        for run in runs(slots) {
            match cnode_delete_range(self.range(slots[run.start], run.len())) {
                Ok(()) => slots[run].iter().for_each(|&slot| self.slots.release(slot)),
                Err(e) => result = Err(e),
            }
        }
        result
    }

    fn map_new(&mut self, ty: ObjectType, va: usize) -> Result<CPtr, Error> {
        let frame = self.create(ty, 0)?;
        match self.map(frame, va, Rights::RW, 0) {
            Ok(()) => Ok(frame),
            Err(e) => {
                let _ = self.destroy(frame);
                Err(e)
            }
        }
    }

    fn give_back(&mut self, start: usize, end: usize) {
        if self.released.is_full() {
            let _ = crate::ipc::keeping_message(|| self.extend_released());
        }
        self.released.put(start, end, &mut self.next);
    }

    fn extend_released(&mut self) -> Result<(), Error> {
        if self.released.table_pages == RANGE_TABLE_PAGES {
            return Err(Error::NotEnoughMemory);
        }
        let table = match self.released.table {
            Some(table) => table,
            None => self.reserve(RANGE_TABLE_PAGES * PAGE_SIZE)?,
        };
        self.released.table = Some(table);
        self.map_new(ObjectType::SmallFrame, table + self.released.table_pages * PAGE_SIZE)?;
        self.released.adopt_page();
        Ok(())
    }

    fn reserve(&mut self, bytes: usize) -> Result<usize, Error> {
        let bytes = bytes.checked_next_multiple_of(PAGE_SIZE).ok_or(Error::RangeError)?;
        if let Some(va) = self.released.take(bytes) {
            return Ok(va);
        }
        let start = self.next.checked_add(PAGE_SIZE).ok_or(Error::NotEnoughMemory)?;
        let end = start.checked_add(bytes).ok_or(Error::NotEnoughMemory)?;
        if end > self.end {
            return Err(Error::NotEnoughMemory);
        }
        self.next = end;
        Ok(start)
    }
}

pub fn create(ty: ObjectType, bits: usize) -> Result<CPtr, Error> {
    SPACE.lock().create(ty, bits)
}

pub fn destroy(cap: CPtr) -> Result<(), Error> {
    SPACE.lock().destroy(cap)
}

pub fn revoke(cap: CPtr) -> Result<(), Error> {
    let space = SPACE.lock();
    cnode_revoke(space.cnode, cap, CPTR_DEPTH)
}

pub fn is_present(cap: CPtr) -> bool {
    let cnode = SPACE.lock().cnode;
    cnode_describe(cnode, cap, CPTR_DEPTH).is_ok_and(|found| found.kind != CapKind::Empty)
}

pub fn is_lent(cap: CPtr) -> bool {
    let cnode = SPACE.lock().cnode;
    cnode_describe(cnode, cap, CPTR_DEPTH).is_ok_and(|found| found.lent)
}

pub fn mint(cap: CPtr, rights: Rights, badge: usize) -> Result<CPtr, Error> {
    let mut space = SPACE.lock();
    let slot = space.alloc_slot()?;
    let cnode = space.cnode;
    if let Err(e) = cnode_mint(cnode, slot, CPTR_DEPTH, cnode, cap, CPTR_DEPTH, rights, badge) {
        space.slots.release(slot);
        return Err(e);
    }
    Ok(slot)
}

pub fn revoke_and_destroy(cap: CPtr) -> Result<(), Error> {
    let mut space = SPACE.lock();
    cnode_revoke(space.cnode, cap, CPTR_DEPTH)?;
    space.destroy(cap)
}

pub fn alloc_slot() -> Result<CPtr, Error> {
    SPACE.lock().alloc_slot()
}

pub fn alloc_slots(count: usize) -> Result<CPtr, Error> {
    SPACE.lock().alloc_slots(count)
}

pub fn retype(untyped: CPtr, ty: ObjectType, bits: usize, slot: CPtr) -> Result<(), Error> {
    SPACE.lock().retype(untyped, ty, bits, slot)
}

fn receive_memory(source: MemorySource, cnode: CPtr, slot: CPtr, bits: u8) -> Result<(), Error> {
    let granted = crate::ipc::keeping_message(|| {
        let buffer = microhx_sys::ipc_buffer();
        buffer.receive_cnode = cnode;
        buffer.receive_index = slot;
        buffer.receive_depth = receive_window(CPTR_DEPTH, 1);
        let request = microhx_sys::Msg {
            info: MessageInfo::new(source.ordinal, 0, 0, 1),
            badge: 0,
            mr: [usize::from(bits), 0, 0, 0],
        };
        let reply = microhx_sys::call(source.endpoint, &request);
        reply.label() == source.reply && reply.info.extra_caps() == 1 && reply.info.caps_unwrapped() == 0
    });
    granted.then_some(()).ok_or(Error::NotEnoughMemory)
}

pub fn set_memory_source(source: MemorySource) {
    SPACE.lock().source = Some(source);
}

pub fn cnodes() -> usize {
    SPACE.lock().slots.cnodes()
}

pub fn free_slot(slot: CPtr) {
    SPACE.lock().slots.release(slot)
}

pub fn free_slots() -> usize {
    SPACE.lock().slots.free
}

pub fn cnode() -> CPtr {
    CNODE.load(Ordering::Acquire)
}

pub fn vspace() -> CPtr {
    SPACE.lock().vspace
}

pub fn reserve(bytes: usize) -> Result<usize, Error> {
    SPACE.lock().reserve(bytes)
}

pub fn release(va: usize, bytes: usize) {
    let range = bytes
        .checked_next_multiple_of(PAGE_SIZE)
        .and_then(|b| Some((va.checked_sub(PAGE_SIZE)?, va.checked_add(b)?)));
    if let Some((start, end)) = range {
        SPACE.lock().give_back(start, end);
    }
}

pub fn retype_run(untyped: CPtr, ty: ObjectType, bits: usize, first: CPtr, count: usize) -> Result<(), Error> {
    SPACE.lock().retype_run(untyped, ty, bits, first, count)
}

pub fn map_frames(frames: &[CPtr], va: usize, rights: Rights) -> Result<(), Error> {
    SPACE.lock().map_all(frames, va, rights)
}

pub fn unmap_frames(frames: &[CPtr]) {
    SPACE.lock().unmap_all(frames);
}

pub fn destroy_all(slots: &[CPtr]) -> Result<(), Error> {
    SPACE.lock().destroy_all(slots)
}

pub fn map_frame(frame: CPtr, va: usize, rights: Rights) -> Result<(), Error> {
    SPACE.lock().map(frame, va, rights, 0)
}

pub fn map_frame_with(frame: CPtr, va: usize, rights: Rights, attrs: usize) -> Result<(), Error> {
    SPACE.lock().map(frame, va, rights, attrs)
}

pub fn map_new_page(va: usize) -> Result<CPtr, Error> {
    SPACE.lock().map_new(ObjectType::SmallFrame, va)
}

pub fn map_new_large_page(va: usize) -> Result<CPtr, Error> {
    SPACE.lock().map_new(ObjectType::LargeFrame, va)
}

pub fn map_new_pages(va: usize, bytes: usize) -> Result<(), Error> {
    let mut s = SPACE.lock();
    (va..va + bytes)
        .step_by(PAGE_SIZE)
        .try_for_each(|page| s.map_new(ObjectType::SmallFrame, page).map(|_| ()))
}

pub(crate) fn heap_range() -> (usize, usize) {
    SPACE.lock().heap
}

pub fn cpus() -> usize {
    SPACE.lock().cpus
}

pub fn sched_control(cpu: usize) -> Option<CPtr> {
    let s = SPACE.lock();
    (cpu < s.cpus && cpu < s.sched_control.len()).then(|| s.sched_control.start + cpu)
}

pub fn priority() -> usize {
    SPACE.lock().priority
}

pub fn route_faults(tcb: CPtr, endpoint: CPtr) -> Result<(), Error> {
    let (cnode, vspace) = {
        let s = SPACE.lock();
        (s.cnode, s.vspace)
    };
    tcb_set_space(tcb, endpoint, cnode, vspace)
}

pub fn fault_endpoint() -> CPtr {
    SPACE.lock().fault_endpoint
}

pub fn map_leased_page(untyped: CPtr, frame: CPtr, va: usize) -> Result<(), Error> {
    let mut s = SPACE.lock();
    s.retype(untyped, ObjectType::LargeFrame, 0, frame)?;
    s.slots.mark_made(frame);
    s.map(frame, va, Rights::RW, 0)
}

pub fn receive_lease(endpoint: CPtr, cnode: CPtr, slot: CPtr, ordinal: usize, words: [usize; 3]) -> Option<usize> {
    let mut label = None;
    crate::ipc::keeping_message(|| {
        let buffer = microhx_sys::ipc_buffer();
        buffer.receive_cnode = cnode;
        buffer.receive_index = slot;
        buffer.receive_depth = receive_window(CPTR_DEPTH, 1);
        let request = microhx_sys::Msg {
            info: MessageInfo::new(ordinal, 0, 0, words.len()),
            badge: 0,
            mr: [words[0], words[1], words[2], 0],
        };
        let reply = microhx_sys::call(endpoint, &request);
        buffer.receive_cnode = 0;
        buffer.receive_index = 0;
        buffer.receive_depth = 0;
        if reply.info.extra_caps() == 1 && reply.info.caps_unwrapped() == 0 {
            label = Some(reply.label());
        }
    });
    label
}

#[derive(Clone, Copy)]
pub struct Unlocked {
    pub cnode: CPtr,
    pub vspace: CPtr,
    tiers: Tiers,
}

impl Unlocked {
    pub fn new() -> Option<Self> {
        let s = SPACE.lock();
        Some(Self {
            cnode: s.cnode,
            vspace: s.vspace,
            tiers: s.slots.tiers?,
        })
    }

    pub fn retype_large_frame(&self, untyped: CPtr, frame: CPtr) -> Result<(), Error> {
        let (cnode, index) = self.tiers.split(frame);
        let depth = self.tiers.top_depth();
        untyped_retype(
            untyped,
            ObjectType::LargeFrame,
            0,
            self.tiers.top,
            cnode,
            depth,
            index,
            1,
        )
    }

    pub fn map(&self, frame: CPtr, va: usize) -> Result<(), Error> {
        frame_map(frame, self.vspace, va, Rights::RW, 0)
    }

    pub fn route_faults(&self, tcb: CPtr, endpoint: CPtr) -> Result<(), Error> {
        tcb_set_space(tcb, endpoint, self.cnode, self.vspace)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SlotAddress {
    pub cnode: usize,
    pub index: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct Shape {
    pub top: CPtr,
    pub top_depth: usize,
    pub level_bits: usize,
    pub root_bits: usize,
    pub cnodes: usize,
}

impl Shape {
    pub fn address(&self, slot: CPtr) -> SlotAddress {
        SlotAddress {
            cnode: slot >> self.level_bits,
            index: slot & ((1 << self.level_bits) - 1),
        }
    }
}

pub(crate) const LEAF_CNODE_BITS: usize = LEAF_BITS;
pub(crate) const TOP_CNODE_BITS: usize = TOP_BITS;

pub(crate) fn shape() -> Option<Shape> {
    let s = SPACE.lock();
    let tiers = s.slots.tiers?;
    Some(Shape {
        top: tiers.top,
        top_depth: tiers.top_depth(),
        level_bits: tiers.level_bits,
        root_bits: s.slots.root_slots.trailing_zeros() as usize,
        cnodes: s.slots.cnodes(),
    })
}

pub(crate) fn locks_are_free() -> bool {
    SPACE.is_free()
}

pub(crate) fn each_slot(first: CPtr, mut visit: impl FnMut(CPtr, bool)) {
    let s = SPACE.lock();
    (first..s.slots.capacity)
        .filter(|&linear| s.slots.is_used(linear))
        .for_each(|linear| visit(s.slots.cptr(linear), s.slots.is_made(linear)));
}

pub(crate) fn adopt_memory(untyped: impl Iterator<Item = (u8, CPtr)>) {
    SPACE.lock().memory.load(untyped);
}
