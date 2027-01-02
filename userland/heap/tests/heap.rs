use std::alloc::{Layout, alloc_zeroed};
use std::cell::Cell;
use std::rc::Rc;

use hxheap::{
    Backing, CLASSES, Cache, Directory, Heap, MAX_SMALL, Misuse, PAGE_SIZE, Regions, Retired, class_for, class_size,
    maps_bytes, records_bytes,
};

const REGION: usize = 64 << 20;
const SEED: u64 = 0x9e37_79b9_7f4a_7c15;

struct Arena {
    limit: usize,
    metadata_pages: Rc<Cell<usize>>,
}

impl Backing for Arena {
    fn extend(&mut self, mapped: usize, limit: usize) -> usize {
        assert!(limit > mapped && limit.is_multiple_of(PAGE_SIZE));
        if limit <= self.limit { limit } else { mapped }
    }

    fn map_metadata(&mut self, page: usize) -> Option<()> {
        assert!(page.is_multiple_of(PAGE_SIZE));
        self.metadata_pages.set(self.metadata_pages.get().checked_sub(1)?);
        Some(())
    }
}

struct Fixture {
    directory: &'static Directory,
    heap: Heap<Arena>,
    metadata_pages: Rc<Cell<usize>>,
}

impl Fixture {
    fn new(bytes: usize) -> Self {
        let (maps, records) = (maps_bytes(REGION), records_bytes(REGION));
        let layout = Layout::from_size_align(maps + records + REGION, PAGE_SIZE).unwrap();
        let floor = unsafe { alloc_zeroed(layout) } as usize;
        assert_ne!(floor, 0);
        let start = floor + maps + records;
        let directory: &'static Directory = Box::leak(Box::new(Directory::new()));
        let metadata_pages = Rc::new(Cell::new(usize::MAX));
        let arena = Arena {
            limit: start + bytes,
            metadata_pages: metadata_pages.clone(),
        };
        let mut heap = Heap::new(directory, arena);
        let regions = Regions {
            maps: floor,
            records: floor + maps,
            start,
            end: start + REGION,
        };
        heap.place(regions, SEED);
        Self {
            directory,
            heap,
            metadata_pages,
        }
    }

    fn alloc(&mut self, size: usize, align: usize) -> Option<usize> {
        match class_for(size, align) {
            Some(class) => {
                let mut out = [0];
                (self.heap.take_small(class, &mut out) == 1).then_some(())?;
                self.directory.claim(out[0]).unwrap();
                Some(out[0])
            }
            None => self.heap.alloc_large(size, align).map(|b| b.address),
        }
    }

    fn free(&mut self, block: usize) -> Result<(), Misuse> {
        match self.directory.retire(block)? {
            Retired::Small(_) => self.heap.put_small(&[block]),
            Retired::Large => self.heap.free_large(block),
        }
        Ok(())
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        (self.0 >> 33) as usize % bound
    }
}

struct Held {
    block: usize,
    size: usize,
    mark: u8,
}

impl Held {
    fn bytes(&self) -> &'static mut [u8] {
        unsafe { core::slice::from_raw_parts_mut(self.block as *mut u8, self.size) }
    }

    fn intact(&self) -> bool {
        self.bytes().iter().all(|&b| b == self.mark)
    }
}

#[test]
fn random_workload_keeps_every_block_intact_and_returns_all_pages() {
    let mut f = Fixture::new(REGION);
    let mut random = Random(7);
    let mut held: Vec<Held> = Vec::new();
    for step in 0..200_000 {
        match random.below(5) {
            0..=2 if held.len() < 2000 => {
                let size = match random.below(10) {
                    0 => 1 + random.below(60_000),
                    1..=3 => 1 + random.below(3000),
                    _ => random.below(300),
                };
                let widest = if random.below(20) == 0 { 15 } else { 6 };
                let align = 1 << random.below(widest);
                let block = f.alloc(size, align).unwrap();
                assert!(block.is_multiple_of(align));
                assert!(f.directory.usable_size(block).unwrap() >= size);
                let fresh = Held {
                    block,
                    size,
                    mark: step as u8,
                };
                fresh.bytes().fill(fresh.mark);
                held.push(fresh);
            }
            3 if !held.is_empty() => {
                let at = random.below(held.len());
                let size = 1 + random.below(80_000);
                if held[at].size > MAX_SMALL && f.heap.resize_large(held[at].block, size) {
                    let kept = held[at].size.min(size);
                    held[at].size = kept;
                    assert!(held[at].intact());
                    held[at].size = size;
                    held[at].bytes().fill(held[at].mark);
                }
            }
            _ if !held.is_empty() => {
                let gone = held.swap_remove(random.below(held.len()));
                assert!(gone.intact());
                f.free(gone.block).unwrap();
                assert!(f.free(gone.block).is_err());
            }
            _ => {}
        }
    }
    assert!(held.iter().all(Held::intact));
    held.drain(..).for_each(|h| f.free(h.block).unwrap());
    assert!(f.heap.top_bytes() - f.heap.idle_bytes() <= CLASSES * 4 * PAGE_SIZE);
}

#[test]
fn misuse_is_reported() {
    let mut f = Fixture::new(REGION);
    let small = f.alloc(100, 1).unwrap();
    let large = f.alloc(100_000, 1).unwrap();
    assert_eq!(f.free(small + 16), Err(Misuse::MisalignedPointer));
    assert_eq!(f.free(large + 16), Err(Misuse::MisalignedPointer));
    assert_eq!(f.free(large + PAGE_SIZE), Err(Misuse::AlreadyFree));
    assert_eq!(f.free(16), Err(Misuse::ForeignPointer));
    assert_eq!(f.free(large + REGION), Err(Misuse::ForeignPointer));
    assert_eq!(f.free(small), Ok(()));
    assert_eq!(f.free(small), Err(Misuse::AlreadyFree));
    assert_eq!(f.free(large), Ok(()));
    assert!(f.free(large).is_err());
}

#[test]
fn dirty_bytes_cover_everything_ever_written() {
    let mut f = Fixture::new(REGION);
    let mut random = Random(11);
    let mut held = Vec::new();
    for _ in 0..5000 {
        if held.len() < 40 && random.below(2) == 0 {
            let size = 1 + random.below(50_000);
            let align = 1 << random.below(16);
            let block = f.heap.alloc_large(size, align).unwrap();
            let bytes = unsafe { core::slice::from_raw_parts_mut(block.address as *mut u8, size) };
            assert!(bytes[block.dirty_bytes.min(size)..].iter().all(|&b| b == 0));
            bytes.fill(0xff);
            held.push(block.address);
        } else if !held.is_empty() {
            let gone = held.swap_remove(random.below(held.len()));
            f.free(gone).unwrap();
        }
    }
}

#[test]
fn exhaustion_is_an_error_and_recovers() {
    let mut f = Fixture::new(1 << 20);
    assert!(f.alloc(2 << 20, 1).is_none());
    assert!(f.alloc(usize::MAX / 2, 1).is_none());
    let blocks: Vec<usize> = core::iter::from_fn(|| f.alloc(1024, 1)).collect();
    assert!(blocks.len() >= 1000);
    blocks.into_iter().for_each(|b| f.free(b).unwrap());
    assert!(f.alloc(900 << 10, 1).is_some());
}

#[test]
fn freed_pages_serve_small_blocks_when_the_system_has_no_memory_left() {
    const LARGE: usize = 48 << 10;
    let mut f = Fixture::new(REGION);
    let large: Vec<_> = (0..64).map(|_| f.alloc(LARGE, 16).unwrap()).collect();
    f.metadata_pages.set(0);
    for &block in &large[30..40] {
        f.free(block).unwrap();
    }
    let small: Vec<_> = (0..5 * LARGE / MAX_SMALL).map(|_| f.alloc(MAX_SMALL, 16)).collect();
    assert!(small.iter().all(Option::is_some));
    assert_eq!(f.alloc(REGION / 2, 16), None);
}

#[test]
fn a_huge_block_costs_no_maps_of_small_blocks() {
    const SPENT_ON_RECORDS: usize = 20;
    let mut f = Fixture::new(REGION);
    f.metadata_pages.set(SPENT_ON_RECORDS);
    assert!(f.alloc(REGION / 4, 16).is_some());
}

#[test]
fn growth_resumes_where_the_lack_of_memory_stopped_it() {
    let mut f = Fixture::new(REGION);
    let mut failures = 0;
    f.metadata_pages.set(0);
    while f.alloc(REGION / 4, 16).is_none() {
        failures += 1;
        f.metadata_pages.set(1);
    }
    assert!(failures > 1);
    f.metadata_pages.set(usize::MAX);
    assert!(f.alloc(64, 16).is_some());
}

#[test]
fn small_blocks_are_handed_out_in_random_order() {
    let mut f = Fixture::new(REGION);
    let class = class_for(64, 1).unwrap();
    let mut out = [0; 16];
    assert_eq!(f.heap.take_small(class, &mut out), 16);
    let steps = out.windows(2).filter(|w| w[1] == w[0] + class_size(class)).count();
    assert!(steps < 4);
}

#[test]
fn cache_returns_each_block_once() {
    let mut cache = Cache::new(SEED);
    let class = class_for(64, 1).unwrap();
    assert_eq!(cache.pop(class), None);
    let mut pushed = Vec::new();
    while !cache.is_full(class) {
        pushed.push((pushed.len() + 1) * 64);
        cache.push(class, pushed[pushed.len() - 1]);
    }
    let mut seen = Vec::new();
    cache.spill(class, |blocks| seen.extend_from_slice(blocks));
    assert!(!seen.is_empty() && !cache.is_full(class));
    seen.extend(cache.pop(class));
    cache.drain(|blocks| seen.extend_from_slice(blocks));
    seen.sort_unstable();
    assert_eq!(seen, pushed);
}
