use crate::class::{CLASSES, magazine_limit};
use crate::random::Shuffle;

pub const MAGAZINE: usize = 64;

pub struct Cache {
    shuffle: Shuffle,
    counts: [u8; CLASSES],
    slots: [[usize; MAGAZINE]; CLASSES],
}

impl Cache {
    pub const fn new(seed: u64) -> Self {
        Self {
            shuffle: Shuffle::new(seed),
            counts: [0; CLASSES],
            slots: [[0; MAGAZINE]; CLASSES],
        }
    }

    pub fn pop(&mut self, class: usize) -> Option<usize> {
        let count = usize::from(self.counts[class]).checked_sub(1)?;
        self.counts[class] = count as u8;
        Some(self.slots[class][count])
    }

    pub fn push(&mut self, class: usize, block: usize) {
        let count = usize::from(self.counts[class]);
        let at = self.shuffle.below(count + 1);
        let slots = &mut self.slots[class];
        slots[count] = slots[at];
        slots[at] = block;
        self.counts[class] = count as u8 + 1;
    }

    pub fn is_full(&self, class: usize) -> bool {
        usize::from(self.counts[class]) >= magazine_limit(class)
    }

    pub fn refill(&mut self, class: usize, fetch: impl FnOnce(&mut [usize]) -> usize) {
        let batch = magazine_limit(class) / 2;
        self.counts[class] = fetch(&mut self.slots[class][..batch]).min(batch) as u8;
    }

    pub fn spill(&mut self, class: usize, give: impl FnOnce(&[usize])) {
        let kept = usize::from(self.counts[class]) / 2;
        give(&self.slots[class][kept..usize::from(self.counts[class])]);
        self.counts[class] = kept as u8;
    }

    pub fn drain(&mut self, mut give: impl FnMut(&[usize])) {
        for (count, slots) in self.counts.iter_mut().zip(&self.slots) {
            give(&slots[..usize::from(*count)]);
            *count = 0;
        }
    }
}

const _: () = assert!(size_of::<Cache>() <= 4 * crate::PAGE_SIZE);
