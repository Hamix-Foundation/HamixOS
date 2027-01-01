use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use core::ptr::{NonNull, null_mut};
use core::sync::atomic::{AtomicUsize, Ordering, compiler_fence};

use hxheap::{Backing, Cache, Directory, Heap, Regions, Retired, class_for, class_size};
use microhx_sys::abi::{Error, ObjectType};

pub use hxheap::Misuse;

use crate::space::{LARGE_PAGE_SIZE, PAGE_SIZE};
use crate::sync::Mutex;

const SMALL_PAGE_ZONE: usize = 256 * 1024;
const OPERATIONS_BEFORE_CACHE: u8 = 64;

static GROWN: AtomicUsize = AtomicUsize::new(0);

struct Mapper;

fn map_step(va: usize) -> Option<usize> {
    if va.is_multiple_of(LARGE_PAGE_SIZE) {
        if let Some(pager) = crate::paging::pager() {
            return (pager.extend)(va).ok().map(|()| LARGE_PAGE_SIZE);
        }
        if crate::space::map_new_large_page(va).is_ok() {
            return Some(LARGE_PAGE_SIZE);
        }
    }
    crate::space::map_new_page(va).ok().map(|_| PAGE_SIZE)
}

impl Backing for Mapper {
    fn extend(&mut self, start: usize, limit: usize) -> usize {
        let mut mapped = start;
        while let Some(step) = (mapped < limit).then(|| map_step(mapped)).flatten() {
            mapped += step;
        }
        GROWN.fetch_add(mapped - start, Ordering::Relaxed);
        mapped
    }

    fn map_metadata(&mut self, page: usize) -> Option<()> {
        crate::space::map_new_page(page).ok().map(|_| ())
    }
}

static DIRECTORY: Directory = Directory::new();
static HEAP: Mutex<Heap<Mapper>> = Mutex::unattached(Heap::new(&DIRECTORY, Mapper));

#[thread_local]
static CACHE: Cell<*mut Cache> = Cell::new(null_mut());
#[thread_local]
static CACHE_BUSY: Cell<bool> = Cell::new(false);
#[thread_local]
static OPERATIONS: Cell<u8> = Cell::new(0);

pub(crate) fn init() -> Result<(), Error> {
    let (region, end) = crate::space::heap_range();
    let records = region + hxheap::maps_bytes(end - region);
    let start = (records + hxheap::records_bytes(end - region)).next_multiple_of(LARGE_PAGE_SIZE) + LARGE_PAGE_SIZE
        - SMALL_PAGE_ZONE;
    let regions = Regions {
        maps: region,
        records,
        start,
        end,
    };
    HEAP.lock().place(regions, crate::random::u64());
    HEAP.attach(crate::space::create(ObjectType::Notification, 0)?);
    Ok(())
}

fn new_cache() -> *mut Cache {
    let mut heap = HEAP.lock();
    let Some(block) = heap.alloc_large(size_of::<Cache>(), align_of::<Cache>()) else {
        return null_mut();
    };
    let cache = block.address as *mut Cache;
    unsafe { cache.write(Cache::new(heap.seed())) };
    cache
}

fn current_cache() -> Option<NonNull<Cache>> {
    if let Some(cache) = NonNull::new(CACHE.get()) {
        return Some(cache);
    }
    let operations = OPERATIONS.get();
    if operations < OPERATIONS_BEFORE_CACHE {
        OPERATIONS.set(operations + 1);
        return None;
    }
    CACHE.set(new_cache());
    NonNull::new(CACHE.get())
}

fn with_cache<R>(work: impl FnOnce(&mut Cache) -> R) -> Option<R> {
    if CACHE_BUSY.replace(true) {
        return None;
    }
    compiler_fence(Ordering::SeqCst);
    let result = current_cache().map(|mut cache| work(unsafe { cache.as_mut() }));
    compiler_fence(Ordering::SeqCst);
    CACHE_BUSY.set(false);
    result
}

pub(crate) fn retire_cache() {
    CACHE_BUSY.set(true);
    compiler_fence(Ordering::SeqCst);
    let cache = CACHE.replace(null_mut());
    OPERATIONS.set(0);
    if let Some(cache) = unsafe { cache.as_mut() } {
        let mut heap = HEAP.lock();
        cache.drain(|blocks| heap.put_small(blocks));
        if DIRECTORY.retire(&raw const *cache as usize) == Ok(Retired::Large) {
            heap.free_large(&raw const *cache as usize);
        }
    }
    compiler_fence(Ordering::SeqCst);
    CACHE_BUSY.set(false);
}

fn take_uncached(class: usize) -> Option<usize> {
    let mut block = [0];
    (HEAP.lock().take_small(class, &mut block) == 1).then_some(block[0])
}

fn take_small(class: usize) -> Option<usize> {
    let cached = with_cache(|cache| {
        cache.pop(class).or_else(|| {
            cache.refill(class, |blocks| HEAP.lock().take_small(class, blocks));
            cache.pop(class)
        })
    });
    let block = cached.unwrap_or_else(|| take_uncached(class))?;
    DIRECTORY.claim(block).ok().map(|()| block)
}

fn put_small(class: usize, block: usize) {
    let cached = with_cache(|cache| {
        if cache.is_full(class) {
            cache.spill(class, |blocks| HEAP.lock().put_small(blocks));
        }
        cache.push(class, block);
    });
    if cached.is_none() {
        HEAP.lock().put_small(&[block]);
    }
}

pub fn allocate(layout: Layout) -> Option<NonNull<u8>> {
    let block = match class_for(layout.size(), layout.align()) {
        Some(class) => take_small(class),
        None => HEAP
            .lock()
            .alloc_large(layout.size(), layout.align())
            .map(|block| block.address),
    };
    NonNull::new(block? as *mut u8)
}

pub fn allocate_zeroed(layout: Layout) -> Option<NonNull<u8>> {
    let (block, dirty_bytes) = match class_for(layout.size(), layout.align()) {
        Some(class) => (take_small(class)?, layout.size()),
        None => {
            let block = HEAP.lock().alloc_large(layout.size(), layout.align())?;
            (block.address, block.dirty_bytes)
        }
    };
    let block = NonNull::new(block as *mut u8)?;
    unsafe { block.write_bytes(0, dirty_bytes) };
    Some(block)
}

pub fn usable_size(block: *const u8) -> Result<usize, Misuse> {
    DIRECTORY.usable_size(block as usize)
}

pub fn release(block: *mut u8) -> Result<(), Misuse> {
    match DIRECTORY.retire(block as usize)? {
        Retired::Small(class) => put_small(class, block as usize),
        Retired::Large => HEAP.lock().free_large(block as usize),
    }
    Ok(())
}

pub fn resize_in_place(block: *mut u8, size: usize) -> Result<bool, Misuse> {
    let usable = usable_size(block)?;
    Ok(match class_for(size, 1) {
        Some(class) => class_size(class) == usable,
        None => usable >= PAGE_SIZE && HEAP.lock().resize_large(block as usize, size),
    })
}

fn stop_on_misuse(block: *mut u8, misuse: Misuse) -> ! {
    microhx_sys::println!("hxrt: heap misuse at {block:p}: {misuse:?}");
    crate::abort()
}

pub struct Allocator;

unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        allocate(layout)
            .or_else(|| RESERVE.take(layout))
            .map_or(null_mut(), NonNull::as_ptr)
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        allocate_zeroed(layout)
            .or_else(|| RESERVE.take(layout))
            .map_or(null_mut(), NonNull::as_ptr)
    }

    unsafe fn dealloc(&self, block: *mut u8, _: Layout) {
        if RESERVE.holds(block) {
            return RESERVE.give_back();
        }
        if let Err(misuse) = release(block) {
            stop_on_misuse(block, misuse)
        }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if !RESERVE.holds(block) {
            match resize_in_place(block, size) {
                Ok(true) => return block,
                Ok(false) => {}
                Err(misuse) => stop_on_misuse(block, misuse),
            }
        }
        let Ok(wanted) = Layout::from_size_align(size, layout.align()) else {
            return null_mut();
        };
        let Some(fresh) = allocate(wanted).or_else(|| RESERVE.take(wanted)) else {
            return null_mut();
        };
        unsafe {
            core::ptr::copy_nonoverlapping(block, fresh.as_ptr(), layout.size().min(size));
            self.dealloc(block, layout);
        }
        fresh.as_ptr()
    }
}

const RESERVE_BYTES: usize = 64 * 1024;
const LARGEST_RESERVED: usize = PAGE_SIZE;

#[repr(C, align(4096))]
struct Reserve {
    bytes: core::cell::UnsafeCell<[u8; RESERVE_BYTES]>,
    used: AtomicUsize,
    live: AtomicUsize,
}

unsafe impl Sync for Reserve {}

static RESERVE: Reserve = Reserve {
    bytes: core::cell::UnsafeCell::new([0; RESERVE_BYTES]),
    used: AtomicUsize::new(0),
    live: AtomicUsize::new(0),
};

impl Reserve {
    fn take(&self, layout: Layout) -> Option<NonNull<u8>> {
        if layout.size() > LARGEST_RESERVED || layout.align() > LARGEST_RESERVED {
            return None;
        }
        let mut start = 0;
        self.used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                start = used.next_multiple_of(layout.align());
                Some(start + layout.size()).filter(|&end| end <= RESERVE_BYTES)
            })
            .ok()?;
        self.live.fetch_add(1, Ordering::AcqRel);
        let block = unsafe { self.bytes.get().cast::<u8>().add(start) };
        unsafe { block.write_bytes(0, layout.size()) };
        NonNull::new(block)
    }

    fn holds(&self, block: *const u8) -> bool {
        (block as usize).wrapping_sub(self.bytes.get() as usize) < RESERVE_BYTES
    }

    fn give_back(&self) {
        let used = self.used.load(Ordering::Acquire);
        if self.live.fetch_sub(1, Ordering::AcqRel) == 1 {
            let _ = self.used.compare_exchange(used, 0, Ordering::AcqRel, Ordering::Relaxed);
        }
    }
}

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

pub struct Usage {
    pub mapped: usize,
    pub top: usize,
    pub idle: usize,
}

pub fn usage() -> Usage {
    let heap = HEAP.lock();
    Usage {
        mapped: heap.mapped_bytes(),
        top: heap.top_bytes(),
        idle: heap.idle_bytes(),
    }
}

pub fn grown_bytes() -> usize {
    GROWN.load(Ordering::Relaxed)
}

pub fn forget_growth() {
    GROWN.store(0, Ordering::Relaxed);
}

pub(crate) fn locks_are_free() -> bool {
    HEAP.is_free()
}
