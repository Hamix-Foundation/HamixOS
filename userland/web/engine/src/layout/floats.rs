use crate::css::Clear;

#[derive(Clone, Copy, Debug)]
struct Area {
    left: bool,
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Floats {
    areas: Vec<Area>,
}

const TINY: f32 = 0.01;

impl Floats {
    pub const fn empty() -> Self {
        Self { areas: Vec::new() }
    }

    pub fn edges(&self, y: f32, height: f32, from: f32, to: f32) -> (f32, f32) {
        let (mut left, mut right) = (from, to);
        for area in &self.areas {
            if area.y0 >= y + height.max(TINY) || area.y1 <= y + TINY {
                continue;
            }
            match area.left {
                true => left = left.max(area.x1),
                false => right = right.min(area.x0),
            }
        }
        (left, right.max(left))
    }

    pub fn next_edge(&self, y: f32) -> Option<f32> {
        let below = self.areas.iter().map(|a| a.y1).filter(|b| *b > y + TINY);
        below.reduce(f32::min)
    }

    pub fn cleared(&self, clear: Clear) -> Option<f32> {
        let counts = |a: &&Area| match clear {
            Clear::None => false,
            Clear::Left => a.left,
            Clear::Right => !a.left,
            Clear::Both => true,
        };
        self.areas.iter().filter(counts).map(|a| a.y1).reduce(f32::max)
    }

    pub fn bottom(&self) -> f32 {
        self.areas.iter().map(|a| a.y1).fold(0.0, f32::max)
    }

    pub fn find(&self, left: bool, y: f32, (width, height): (f32, f32), (from, to): (f32, f32)) -> (f32, f32) {
        let latest = self.areas.iter().map(|a| a.y0).fold(y, f32::max);
        let mut y = latest;
        loop {
            let (l, r) = self.edges(y, height, from, to);
            let unobstructed = l <= from + TINY && r >= to - TINY;
            if r - l + TINY >= width || unobstructed {
                return (if left { l } else { r - width }, y);
            }
            match self.next_edge(y) {
                Some(next) => y = next,
                None => return (if left { from } else { to - width }, y),
            }
        }
    }

    pub fn add(&mut self, left: bool, (x, y): (f32, f32), (width, height): (f32, f32)) {
        if width > 0.0 && height > 0.0 {
            self.areas.push(Area {
                left,
                x0: x,
                x1: x + width,
                y0: y,
                y1: y + height,
            });
        }
    }

    pub fn is_empty(&self) -> bool {
        self.areas.is_empty()
    }
}
