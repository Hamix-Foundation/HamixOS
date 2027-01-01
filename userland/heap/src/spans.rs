use alloc::collections::BTreeMap;
use alloc::vec::Vec;

#[derive(Default)]
pub struct Spans {
    ends: BTreeMap<usize, usize>,
}

impl Spans {
    pub const fn new() -> Self {
        Self { ends: BTreeMap::new() }
    }

    pub fn add(&mut self, mut start: usize, mut end: usize) {
        if start >= end {
            return;
        }
        while let Some((&from, &to)) = self.ends.range(..=end).next_back()
            && to >= start
        {
            start = start.min(from);
            end = end.max(to);
            self.ends.remove(&from);
        }
        self.ends.insert(start, end);
    }

    pub fn remove(&mut self, start: usize, end: usize) -> Vec<(usize, usize)> {
        let mut removed = Vec::new();
        while start < end
            && let Some((&from, &to)) = self.ends.range(..end).next_back()
            && to > start
        {
            self.ends.remove(&from);
            removed.push((from.max(start), to.min(end)));
            if to > end {
                self.ends.insert(end, to);
            }
            if from < start {
                self.ends.insert(from, start);
                break;
            }
        }
        removed
    }

    pub fn covers(&self, start: usize, end: usize) -> bool {
        self.ends.range(..=start).next_back().is_some_and(|(_, &to)| end <= to)
    }
}
