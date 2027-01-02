use hxproto::window::{Area, Size};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Margins {
    pub top: u32,
    pub bottom: u32,
    pub left: u32,
    pub right: u32,
}

impl Margins {
    pub fn with(self, other: Self) -> Self {
        Self {
            top: self.top.max(other.top),
            bottom: self.bottom.max(other.bottom),
            left: self.left.max(other.left),
            right: self.right.max(other.right),
        }
    }

    pub fn inside(self, size: Size) -> Area {
        Area {
            x: self.left as i32,
            y: self.top as i32,
            width: size.width.saturating_sub(self.left + self.right),
            height: size.height.saturating_sub(self.top + self.bottom),
        }
    }
}
