use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use hxswap_store::store::{BLOCK, Disk, DiskError, Name, SEGMENT, Store, StoreError};

struct Scarce;

thread_local! {
    static LEFT: Cell<usize> = const { Cell::new(usize::MAX) };
}

fn left() -> usize {
    LEFT.try_with(Cell::get).unwrap_or(usize::MAX)
}

fn set_left(bytes: usize) {
    let _ = LEFT.try_with(|left| left.set(bytes));
}

unsafe impl GlobalAlloc for Scarce {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        match left().checked_sub(layout.size()) {
            Some(rest) => {
                set_left(rest);
                unsafe { System.alloc(layout) }
            }
            None => core::ptr::null_mut(),
        }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        set_left(left().saturating_add(layout.size()));
        unsafe { System.dealloc(block, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Scarce = Scarce;

struct Plate(Vec<u8>);

impl Disk for Plate {
    fn blocks(&self) -> u64 {
        (self.0.len() / BLOCK) as u64
    }

    fn read(&mut self, first: u64, out: &mut [u8]) -> Result<(), DiskError> {
        let at = first as usize * BLOCK;
        out.copy_from_slice(self.0.get(at..at + out.len()).ok_or(DiskError::OutOfRange)?);
        Ok(())
    }

    fn write(&mut self, first: u64, data: &[u8]) -> Result<(), DiskError> {
        let at = first as usize * BLOCK;
        let place = self.0.get_mut(at..at + data.len()).ok_or(DiskError::OutOfRange)?;
        place.copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        Ok(())
    }
}

const NAMES: u64 = 120;
const PLATE_BLOCKS: usize = 256;
const MEMORY_LIMIT: usize = 256 * 1024;
const FEWEST_BYTES: usize = 64 * 1024;
const MOST_BYTES: usize = 320 * 1024;
const STEP: usize = 4008;

fn segment(number: u64) -> Box<[u8; SEGMENT]> {
    let mut data = Box::new([0; SEGMENT]);
    let mut state = number + 1;
    for byte in &mut data[..8 * 1024] {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *byte = (state >> 56) as u8;
    }
    data
}

fn fill_until_exhausted(bytes: usize, plate: Option<Plate>, segments: &[Box<[u8; SEGMENT]>]) -> usize {
    let mut store = Store::new(&[7; 32], MEMORY_LIMIT);
    if let Some(plate) = plate {
        assert!(store.attach(plate));
    }
    let name = |segment: usize| Name {
        owner: 1,
        segment: segment as u64,
    };
    let mut kept = [false; NAMES as usize];
    set_left(bytes);
    for (number, data) in segments.iter().enumerate() {
        match store.put(name(number), data) {
            Ok(()) => kept[number] = true,
            Err(e) => assert_eq!(e, StoreError::Full),
        }
    }
    set_left(usize::MAX);
    let mut out = Box::new([0; SEGMENT]);
    for (number, data) in segments.iter().enumerate() {
        let taken = store.take(name(number), &mut out);
        assert_eq!(taken.is_ok(), kept[number]);
        assert!(taken.is_err() || out == *data);
    }
    kept.iter().filter(|&&is_kept| is_kept).count()
}

#[test]
fn exhausted_memory_is_an_answer_and_not_the_end_of_the_server() {
    let segments: Vec<_> = (0..NAMES).map(segment).collect();
    for bytes in (FEWEST_BYTES..MOST_BYTES).step_by(STEP) {
        fill_until_exhausted(bytes, None, &segments);
    }
    assert!(fill_until_exhausted(MOST_BYTES, None, &segments) > 0);
}

#[test]
fn exhausted_memory_with_a_disk_loses_nothing() {
    let segments: Vec<_> = (0..NAMES).map(segment).collect();
    for bytes in (FEWEST_BYTES..MOST_BYTES).step_by(STEP) {
        fill_until_exhausted(bytes, Some(Plate(vec![0; PLATE_BLOCKS * BLOCK])), &segments);
    }
}
