use crate::PAGE_SIZE;

const SMALL_ALIGN: usize = 16;
const LINEAR_CLASSES: usize = 8;
const STEPS_PER_DOUBLING: usize = 4;
const DOUBLINGS: usize = 4;
const LINEAR_LIMIT: usize = LINEAR_CLASSES * SMALL_ALIGN;
const SINGLE_PAGE_LIMIT: usize = 256;
const WIDE_SLAB_PAGES: usize = 4;
const MAGAZINE_BYTES: usize = 16384;
const MIN_MAGAZINE: usize = 8;
const RECIPROCAL_SHIFT: u32 = 32;

pub const CLASSES: usize = LINEAR_CLASSES + DOUBLINGS * STEPS_PER_DOUBLING;
pub const MAX_SMALL: usize = class_size(CLASSES - 1);
pub const MAX_SLOTS: usize = PAGE_SIZE / SMALL_ALIGN;

const RECIPROCALS: [u64; CLASSES] = reciprocals();

pub const fn class_size(class: usize) -> usize {
    if class < LINEAR_CLASSES {
        (class + 1) * SMALL_ALIGN
    } else {
        let k = class - LINEAR_CLASSES;
        let shift = k / STEPS_PER_DOUBLING + 5;
        (STEPS_PER_DOUBLING + 1 + k % STEPS_PER_DOUBLING) << shift
    }
}

const fn reciprocals() -> [u64; CLASSES] {
    let mut table = [0; CLASSES];
    let mut class = 0;
    while class < CLASSES {
        table[class] = (1 << RECIPROCAL_SHIFT) / class_size(class) as u64 + 1;
        class += 1;
    }
    table
}

fn class_of(size: usize) -> usize {
    if size <= LINEAR_LIMIT {
        return size.max(1).div_ceil(SMALL_ALIGN) - 1;
    }
    let top = (usize::BITS - 1 - (size - 1).leading_zeros()) as usize;
    let step = top - 2;
    LINEAR_CLASSES + (top - 7) * STEPS_PER_DOUBLING + ((size - 1) >> step) - STEPS_PER_DOUBLING
}

pub fn class_for(size: usize, align: usize) -> Option<usize> {
    if size > MAX_SMALL || align > MAX_SMALL {
        return None;
    }
    let first = class_of(size.max(align));
    if align <= SMALL_ALIGN {
        return Some(first);
    }
    (first..CLASSES).find(|&class| class_size(class).is_multiple_of(align))
}

pub const fn slab_pages(class: usize) -> usize {
    if class_size(class) <= SINGLE_PAGE_LIMIT {
        1
    } else {
        WIDE_SLAB_PAGES
    }
}

pub const fn slab_slots(class: usize) -> usize {
    slab_pages(class) * PAGE_SIZE / class_size(class)
}

pub fn slot_at(class: usize, offset: usize) -> Option<usize> {
    let slot = ((offset as u64 * RECIPROCALS[class]) >> RECIPROCAL_SHIFT) as usize;
    (slot * class_size(class) == offset && slot < slab_slots(class)).then_some(slot)
}

pub fn magazine_limit(class: usize) -> usize {
    (MAGAZINE_BYTES / class_size(class)).clamp(MIN_MAGAZINE, crate::MAGAZINE)
}

const _: () = assert!(MAX_SMALL == 2048 && class_size(LINEAR_CLASSES) == 160);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_size_gets_the_smallest_class_that_holds_it() {
        for size in 1..=MAX_SMALL {
            let class = class_for(size, 1).unwrap();
            assert!(class_size(class) >= size);
            assert!(class == 0 || class_size(class - 1) < size);
        }
        assert_eq!(class_for(MAX_SMALL + 1, 1), None);
    }

    #[test]
    fn aligned_classes_keep_every_slot_aligned() {
        for shift in 0..=11 {
            let align = 1 << shift;
            for size in 1..=MAX_SMALL {
                let class = class_for(size, align).unwrap();
                assert!(class_size(class) >= size);
                assert!((0..slab_slots(class)).all(|slot| (slot * class_size(class)).is_multiple_of(align)));
            }
        }
    }

    #[test]
    fn slot_lookup_matches_division() {
        for class in 0..CLASSES {
            let size = class_size(class);
            assert!(slab_slots(class) <= MAX_SLOTS);
            for offset in 0..slab_pages(class) * PAGE_SIZE {
                let expected = (offset % size == 0 && offset / size < slab_slots(class)).then_some(offset / size);
                assert_eq!(slot_at(class, offset), expected);
            }
        }
    }
}
