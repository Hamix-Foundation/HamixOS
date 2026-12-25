#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Region {
    pub start: usize,
    pub end: usize,
}

impl Region {
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub const fn len(&self) -> usize {
        self.end - self.start
    }

    pub const fn is_empty(&self) -> bool {
        self.end <= self.start
    }

    pub const fn overlaps(&self, o: &Region) -> bool {
        self.start < o.end && o.start < self.end
    }

    pub const fn contains(&self, addr: usize) -> bool {
        self.start <= addr && addr < self.end
    }

    pub const fn align_inward(&self, align: usize) -> Region {
        let start = (self.start + align - 1) & !(align - 1);
        let end = self.end & !(align - 1);
        if end > start {
            Region::new(start, end)
        } else {
            Region::new(start, start)
        }
    }
}

const CAPACITY: usize = 128;

#[derive(Clone)]
pub struct RegionSet {
    items: [Region; CAPACITY],
    len: usize,
}

impl Default for RegionSet {
    fn default() -> Self {
        Self::new()
    }
}

impl RegionSet {
    pub const fn new() -> Self {
        Self {
            items: [Region::new(0, 0); CAPACITY],
            len: 0,
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Region> {
        self.items[..self.len].iter()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn total(&self) -> usize {
        self.iter().map(|r| r.len()).sum()
    }

    pub fn highest(&self) -> usize {
        self.iter().map(|r| r.end).max().unwrap_or(0)
    }

    fn insert_at(&mut self, idx: usize, r: Region) {
        self.items.copy_within(idx..self.len, idx + 1);
        self.items[idx] = r;
        self.len += 1;
    }

    fn remove_at(&mut self, idx: usize) {
        self.items.copy_within(idx + 1..self.len, idx);
        self.len -= 1;
    }

    pub fn add(&mut self, r: Region) -> bool {
        if r.is_empty() {
            return true;
        }
        let mut merged = r;
        let mut i = 0;
        while i < self.len {
            let cur = self.items[i];
            if cur.end < merged.start {
                i += 1;
            } else if merged.end < cur.start {
                break;
            } else {
                merged = Region::new(cur.start.min(merged.start), cur.end.max(merged.end));
                self.remove_at(i);
            }
        }
        if self.len == CAPACITY {
            return false;
        }
        self.insert_at(i, merged);
        true
    }

    pub fn add_or_merge(&mut self, r: Region) {
        if self.add(r) {
            return;
        }
        let mut best = 0;
        let mut best_gap = usize::MAX;
        for (i, cur) in self.iter().enumerate() {
            let gap = r.start.saturating_sub(cur.end) + cur.start.saturating_sub(r.end);
            if gap < best_gap {
                best_gap = gap;
                best = i;
            }
        }
        let cur = self.items[best];
        self.remove_at(best);
        self.add(Region::new(cur.start.min(r.start), cur.end.max(r.end)));
    }

    pub fn remove(&mut self, r: Region) {
        if r.is_empty() {
            return;
        }
        let mut i = 0;
        while i < self.len {
            let cur = self.items[i];
            if !cur.overlaps(&r) {
                i += 1;
                continue;
            }
            let left = Region::new(cur.start, r.start.max(cur.start));
            let right = Region::new(r.end.min(cur.end), cur.end);
            self.remove_at(i);
            if !right.is_empty() && right.start >= r.end {
                self.insert_at(i, right);
            }
            if !left.is_empty() && left.end <= r.start {
                self.insert_at(i, left);
                i += 1;
            }
            if !right.is_empty() && right.start >= r.end {
                i += 1;
            }
        }
    }

    pub fn take(&mut self, size: usize, align: usize, window: Region) -> Option<usize> {
        for i in (0..self.len).rev() {
            let cur = self.items[i];
            let top = cur.end.min(window.end);
            let bottom = cur.start.max(window.start);
            if top < size || top <= bottom {
                continue;
            }
            let start = (top - size) & !(align - 1);
            if start >= bottom && start + size <= top {
                self.remove(Region::new(start, start + size));
                return Some(start);
            }
        }
        None
    }
}
