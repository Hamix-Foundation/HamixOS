use crate::Rect;

pub const MAX_DAMAGE: usize = 16;

#[derive(Clone, Debug, Default)]
pub struct Damage {
    rects: [Rect; MAX_DAMAGE],
    count: usize,
}

impl Damage {
    pub const fn new() -> Self {
        Self {
            rects: [Rect::new(0, 0, 0, 0); MAX_DAMAGE],
            count: 0,
        }
    }

    pub fn add(&mut self, rect: Rect) {
        if rect.is_empty() {
            return;
        }
        let mut merged = rect;
        let mut i = 0;
        while i < self.count {
            let other = self.rects[i];
            if !other.intersect(&merged).is_empty() || touches(&other, &merged) {
                merged = merged.union(&other);
                self.count -= 1;
                self.rects[i] = self.rects[self.count];
                i = 0;
            } else {
                i += 1;
            }
        }
        if self.count == MAX_DAMAGE {
            merged = self.rects.iter().fold(merged, |all, r| all.union(r));
            self.count = 0;
        }
        self.rects[self.count] = merged;
        self.count += 1;
    }

    pub fn rects(&self) -> &[Rect] {
        &self.rects[..self.count]
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn clear(&mut self) {
        self.count = 0;
    }
}

fn touches(a: &Rect, b: &Rect) -> bool {
    let joined = a.union(b);
    joined.area() <= a.area() + b.area()
}
