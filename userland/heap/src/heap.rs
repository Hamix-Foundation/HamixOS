use crate::PAGE_SIZE;
use crate::class::{CLASSES, MAX_SMALL, slab_pages, slab_slots};
use crate::directory::{BITMAP_WORDS, Directory, MAPS_PER_PAGE, PAGE_RECORD, Tag};
use crate::random::Shuffle;

const NONE: u32 = u32::MAX;
const BINS: usize = 32;
const BIN_SCAN: usize = 16;
const WORD_BITS: usize = u64::BITS as usize;

pub trait Backing {
    fn extend(&mut self, mapped: usize, limit: usize) -> usize;
    fn map_metadata(&mut self, page: usize) -> Option<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub address: usize,
    pub dirty_bytes: usize,
}

pub struct Heap<B> {
    directory: &'static Directory,
    backing: B,
    mapped: usize,
    end: usize,
    records_low: usize,
    records_floor: usize,
    top: usize,
    touched: usize,
    bins: [u32; BINS],
    partial: [u32; CLASSES],
    shuffle: Shuffle,
}

fn bin_of(pages: usize) -> usize {
    (pages.ilog2() as usize).min(BINS - 1)
}

#[derive(Clone, Copy, Debug)]
pub struct Regions {
    pub maps: usize,
    pub records: usize,
    pub start: usize,
    pub end: usize,
}

pub const fn maps_bytes(heap_bytes: usize) -> usize {
    (heap_bytes / PAGE_SIZE).div_ceil(MAPS_PER_PAGE) * PAGE_SIZE
}

pub const fn records_bytes(heap_bytes: usize) -> usize {
    ((heap_bytes / PAGE_SIZE * PAGE_RECORD).div_ceil(PAGE_SIZE) + 1) * PAGE_SIZE
}

impl<B: Backing> Heap<B> {
    pub const fn new(directory: &'static Directory, backing: B) -> Self {
        Self {
            directory,
            backing,
            mapped: 0,
            end: 0,
            records_low: 0,
            records_floor: 0,
            top: 0,
            touched: 0,
            bins: [NONE; BINS],
            partial: [NONE; CLASSES],
            shuffle: Shuffle::new(0),
        }
    }

    pub fn place(&mut self, regions: Regions, seed: u64) {
        self.directory.place(regions.start, regions.maps);
        self.mapped = regions.start;
        self.end = regions.end;
        self.records_low = regions.start - PAGE_SIZE;
        self.records_floor = regions.records;
        self.shuffle = Shuffle::new(seed);
    }

    pub fn seed(&mut self) -> u64 {
        self.shuffle.next()
    }

    pub fn mapped_bytes(&self) -> usize {
        self.mapped - self.directory.address(0)
    }

    pub fn top_bytes(&self) -> usize {
        self.top * PAGE_SIZE
    }

    pub fn idle_bytes(&self) -> usize {
        let run = |&first: &u32| (first != NONE).then(|| self.directory.record(first as usize));
        self.bins
            .iter()
            .flat_map(|first| core::iter::successors(run(first), |&record| run(unsafe { &(*record).next })))
            .map(|record| unsafe { (*record).count } as usize * PAGE_SIZE)
            .sum()
    }

    fn start(&self) -> usize {
        self.directory.address(0)
    }

    fn describe_to(&mut self, pages: usize) -> Option<()> {
        if pages <= self.directory.known_pages() {
            return Some(());
        }
        let needed = pages.checked_mul(PAGE_RECORD)?.checked_add(PAGE_SIZE)?;
        let lowest = self.start().checked_sub(needed)? / PAGE_SIZE * PAGE_SIZE;
        if lowest < self.records_floor {
            return None;
        }
        while self.records_low > lowest {
            self.backing.map_metadata(self.records_low - PAGE_SIZE)?;
            self.records_low -= PAGE_SIZE;
        }
        self.directory.publish(pages);
        Some(())
    }

    fn raise(&mut self, pages: usize) -> Option<usize> {
        let first = self.top;
        let top = first.checked_add(pages).filter(|&top| top < NONE as usize)?;
        let limit = top
            .checked_mul(PAGE_SIZE)?
            .checked_add(self.start())
            .filter(|&limit| limit <= self.end)?;
        self.describe_to(top)?;
        if pages < MAPS_PER_PAGE {
            self.ensure_maps(first)?;
            self.ensure_maps(top - 1)?;
        }
        if limit > self.mapped {
            self.mapped = self.backing.extend(self.mapped, limit);
            if limit > self.mapped {
                return None;
            }
        }
        self.top = top;
        Some(first)
    }

    fn link(&mut self, page: usize, list: impl Fn(&mut Self) -> &mut u32) {
        let next = core::mem::replace(list(self), page as u32);
        unsafe {
            let record = self.directory.record(page);
            (*record).prev = NONE;
            (*record).next = next;
            if next != NONE {
                (*self.directory.record(next as usize)).prev = page as u32;
            }
        }
    }

    fn unlink(&mut self, page: usize, list: impl Fn(&mut Self) -> &mut u32) {
        unsafe {
            let record = self.directory.record(page);
            let (prev, next) = ((*record).prev, (*record).next);
            match prev {
                NONE => *list(self) = next,
                prev => (*self.directory.record(prev as usize)).next = next,
            }
            if next != NONE {
                (*self.directory.record(next as usize)).prev = prev;
            }
        }
    }

    fn insert_run(&mut self, first: usize, pages: usize) {
        for edge in [first, first + pages - 1] {
            unsafe {
                self.directory.set_tag(edge, Tag::FreeEdge);
                (*self.directory.record(edge)).count = pages as u32;
            }
        }
        self.link(first, |heap| &mut heap.bins[bin_of(pages)]);
    }

    fn remove_run(&mut self, first: usize) -> usize {
        let pages = unsafe { (*self.directory.record(first)).count } as usize;
        self.unlink(first, |heap| &mut heap.bins[bin_of(pages)]);
        for edge in [first, first + pages - 1] {
            unsafe { self.directory.set_tag(edge, Tag::Interior) };
        }
        pages
    }

    fn find_run(&self, pages: usize) -> Option<usize> {
        let exact = bin_of(pages);
        let mut run = self.bins[exact];
        for _ in 0..BIN_SCAN {
            if run == NONE {
                break;
            }
            let record = self.directory.record(run as usize);
            if unsafe { (*record).count } as usize >= pages {
                return Some(run as usize);
            }
            run = unsafe { (*record).next };
        }
        self.bins[exact + 1..]
            .iter()
            .find(|&&run| run != NONE)
            .map(|&run| run as usize)
    }

    fn take_pages(&mut self, pages: usize) -> Option<(usize, usize)> {
        if let Some(first) = self.find_run(pages) {
            let found = self.remove_run(first);
            if found > pages {
                self.insert_run(first + pages, found - pages);
            }
            return Some((first, pages * PAGE_SIZE));
        }
        let first = self.raise(pages)?;
        let dirty = self.touched.saturating_sub(first).min(pages);
        self.touched = self.touched.max(self.top);
        Some((first, dirty * PAGE_SIZE))
    }

    fn put_pages(&mut self, mut first: usize, mut pages: usize) {
        if pages == 0 {
            return;
        }
        if first > 0 && unsafe { self.directory.tag(first - 1) } == Tag::FreeEdge {
            let before = unsafe { (*self.directory.record(first - 1)).count } as usize;
            first -= before;
            pages += self.remove_run(first);
        }
        let after = first + pages;
        if after < self.top && unsafe { self.directory.tag(after) } == Tag::FreeEdge {
            pages += self.remove_run(after);
        }
        match first + pages == self.top {
            true => self.top = first,
            false => self.insert_run(first, pages),
        }
    }

    pub fn alloc_large(&mut self, size: usize, align: usize) -> Option<Block> {
        let pages = size.max(1).div_ceil(PAGE_SIZE);
        let align_pages = align.div_ceil(PAGE_SIZE).max(1);
        let (first, dirty_bytes) = self.take_pages(pages.checked_add(align_pages - 1)?)?;
        let address = self.directory.address(first).next_multiple_of(align.max(PAGE_SIZE));
        let lead = (address - self.directory.address(first)) / PAGE_SIZE;
        let head = first + lead;
        unsafe {
            self.directory.set_tag(head, Tag::Large);
            (*self.directory.record(head)).count = pages as u32;
        }
        self.put_pages(head + pages, align_pages - 1 - lead);
        self.put_pages(first, lead);
        Some(Block {
            address,
            dirty_bytes: dirty_bytes.saturating_sub(lead * PAGE_SIZE).min(pages * PAGE_SIZE),
        })
    }

    fn page_index(&self, block: usize) -> usize {
        (block - self.start()) / PAGE_SIZE
    }

    pub fn free_large(&mut self, block: usize) {
        let head = self.page_index(block);
        let pages = unsafe { (*self.directory.record(head)).count } as usize;
        self.put_pages(head, pages);
    }

    pub fn resize_large(&mut self, block: usize, size: usize) -> bool {
        let head = self.page_index(block);
        let wanted = size.div_ceil(PAGE_SIZE);
        if size <= MAX_SMALL || unsafe { self.directory.tag(head) } != Tag::Large {
            return false;
        }
        let pages = unsafe { (*self.directory.record(head)).count } as usize;
        if wanted > pages && !self.absorb(head + pages, wanted - pages) {
            return false;
        }
        if let Ok(count) = u32::try_from(wanted) {
            unsafe { (*self.directory.record(head)).count = count };
        }
        self.put_pages(head + wanted, pages.saturating_sub(wanted));
        true
    }

    fn absorb(&mut self, next: usize, pages: usize) -> bool {
        if next == self.top {
            let raised = self.raise(pages).is_some();
            self.touched = self.touched.max(self.top);
            return raised;
        }
        if unsafe { self.directory.tag(next) } != Tag::FreeEdge {
            return false;
        }
        let available = unsafe { (*self.directory.record(next)).count } as usize;
        if available < pages {
            return false;
        }
        self.remove_run(next);
        if available > pages {
            self.insert_run(next + pages, available - pages);
        }
        true
    }

    fn ensure_maps(&mut self, page: usize) -> Option<()> {
        if unsafe { !self.directory.maps_present(page) } {
            let maps = self.directory.maps(page / MAPS_PER_PAGE * MAPS_PER_PAGE) as usize;
            self.backing.map_metadata(maps)?;
            unsafe { self.directory.note_maps(page) };
        }
        Some(())
    }

    fn add_slab(&mut self, class: usize) -> Option<usize> {
        let (head, _) = self.take_pages(slab_pages(class))?;
        if self.ensure_maps(head).is_none() {
            self.put_pages(head, slab_pages(class));
            return None;
        }
        let slots = slab_slots(class);
        let free: [u64; BITMAP_WORDS] = core::array::from_fn(|word| match slots.saturating_sub(word * WORD_BITS) {
            0 => 0,
            left if left >= WORD_BITS => u64::MAX,
            left => (1 << left) - 1,
        });
        unsafe {
            (*self.directory.maps(head)).free = free;
            (*self.directory.record(head)).count = slots as u32;
            self.directory.clear_live(head);
            self.directory.tag_slab(head, class);
        }
        self.link(head, |heap| &mut heap.partial[class]);
        Some(head)
    }

    fn drop_slab(&mut self, head: usize, class: usize) {
        self.unlink(head, |heap| &mut heap.partial[class]);
        for page in head..head + slab_pages(class) {
            unsafe { self.directory.set_tag(page, Tag::Interior) };
        }
        self.put_pages(head, slab_pages(class));
    }

    fn take_slot(&mut self, head: usize, words: usize) -> usize {
        let from = self.shuffle.below(words);
        let turn = self.shuffle.next() as u32 % u64::BITS;
        let free = unsafe { &mut (*self.directory.maps(head)).free };
        let word = (0..words)
            .map(|step| (from + step) % words)
            .find(|&word| free[word] != 0)
            .unwrap_or(from);
        let bit = (free[word].rotate_right(turn).trailing_zeros() + turn) % u64::BITS;
        free[word] &= !(1 << bit);
        word * WORD_BITS + bit as usize
    }

    pub fn take_small(&mut self, class: usize, out: &mut [usize]) -> usize {
        let words = slab_slots(class).div_ceil(WORD_BITS);
        let mut taken = 0;
        while taken < out.len() {
            let head = match self.partial[class] {
                NONE if taken > 0 => break,
                NONE => match self.add_slab(class) {
                    Some(head) => head,
                    None => break,
                },
                head => head as usize,
            };
            let record = self.directory.record(head);
            let batch = (unsafe { (*record).count } as usize).min(out.len() - taken);
            for block in &mut out[taken..taken + batch] {
                *block = self.directory.address(head) + self.take_slot(head, words) * crate::class_size(class);
            }
            taken += batch;
            unsafe { (*record).count -= batch as u32 };
            if unsafe { (*record).count } == 0 {
                self.unlink(head, |heap| &mut heap.partial[class]);
            }
        }
        taken
    }

    pub fn put_small(&mut self, blocks: &[usize]) {
        for &block in blocks {
            let Ok((class, head, slot)) = self.directory.slab_slot(block) else {
                continue;
            };
            let record = self.directory.record(head);
            let free = unsafe {
                (*self.directory.maps(head)).free[slot / WORD_BITS] |= 1 << (slot % WORD_BITS);
                (*record).count += 1;
                (*record).count as usize
            };
            if free == 1 {
                self.link(head, |heap| &mut heap.partial[class]);
            }
            let alone = unsafe { (*record).prev == NONE && (*record).next == NONE };
            if free == slab_slots(class) && !alone {
                self.drop_slab(head, class);
            }
        }
    }
}
