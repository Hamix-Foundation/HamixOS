#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self { x, y, width, height }
    }

    pub const fn sized(width: u32, height: u32) -> Self {
        Self::new(0, 0, width, height)
    }

    pub const fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    pub fn right(&self) -> i64 {
        i64::from(self.x) + i64::from(self.width)
    }

    pub fn bottom(&self) -> i64 {
        i64::from(self.y) + i64::from(self.height)
    }

    fn from_edges(left: i64, top: i64, right: i64, bottom: i64) -> Self {
        let clamp = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        let (x, y) = (clamp(left), clamp(top));
        let span = |from: i32, to: i64| (to - i64::from(from)).clamp(0, i64::from(u32::MAX)) as u32;
        Self::new(x, y, span(x, right), span(y, bottom))
    }

    pub fn intersect(&self, other: &Self) -> Self {
        let left = i64::from(self.x.max(other.x));
        let top = i64::from(self.y.max(other.y));
        let right = self.right().min(other.right()).max(left);
        let bottom = self.bottom().min(other.bottom()).max(top);
        match right > left && bottom > top {
            true => Self::from_edges(left, top, right, bottom),
            false => Self::from_edges(left, top, left, top),
        }
    }

    pub fn union(&self, other: &Self) -> Self {
        match (self.is_empty(), other.is_empty()) {
            (true, _) => *other,
            (_, true) => *self,
            _ => Self::from_edges(
                i64::from(self.x.min(other.x)),
                i64::from(self.y.min(other.y)),
                self.right().max(other.right()),
                self.bottom().max(other.bottom()),
            ),
        }
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && i64::from(x) < self.right() && i64::from(y) < self.bottom()
    }

    pub fn offset(&self, dx: i32, dy: i32) -> Self {
        Self::from_edges(
            i64::from(self.x) + i64::from(dx),
            i64::from(self.y) + i64::from(dy),
            self.right() + i64::from(dx),
            self.bottom() + i64::from(dy),
        )
    }

    pub fn held_within(&self, reach: u16) -> Self {
        let span = u32::from(reach);
        let reach = i32::from(reach);
        Self::new(
            self.x.clamp(-reach, reach),
            self.y.clamp(-reach, reach),
            self.width.min(span),
            self.height.min(span),
        )
    }

    pub fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}
