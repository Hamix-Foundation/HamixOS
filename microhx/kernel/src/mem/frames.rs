use crate::boot::{Region, RegionSet};
use crate::sync::Global;

use super::{PAGE_SIZE, phys_ptr};

struct State {
    free: RegionSet,
    window: Region,
}

static STATE: Global<State> = Global::new(State {
    free: RegionSet::new(),
    window: Region::new(0, usize::MAX),
});

pub fn init(free: RegionSet, window: Region) {
    let s = STATE.get();
    s.free = free;
    s.window = window;
}

pub fn set_window(window: Region) {
    STATE.get().window = window;
}

pub fn alloc(size: usize, align: usize) -> Option<usize> {
    let s = STATE.get();
    let pa = s.free.take(size, align.max(PAGE_SIZE), s.window)?;
    unsafe { core::ptr::write_bytes(phys_ptr::<u8>(pa), 0, size) };
    Some(pa)
}

pub fn alloc_page() -> Option<usize> {
    alloc(PAGE_SIZE, PAGE_SIZE)
}

pub fn reserve(r: Region) {
    STATE.get().free.remove(r);
}

pub fn release(r: Region) {
    STATE.get().free.add(r);
}

pub fn free_regions() -> &'static RegionSet {
    &STATE.get().free
}

pub fn take_all() -> RegionSet {
    core::mem::take(&mut STATE.get().free)
}
