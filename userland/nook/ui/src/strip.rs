use hxdraw::Rect;

use crate::panel::Edge;

const WHOLE: u32 = 1000;
const LEFT_VISIBLE: u32 = 1;
const WAIT_NS: u64 = 500_000_000;
const GLIDE_NS: u64 = 140_000_000;
const FRAME_NS: u64 = 16_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reserved {
    pub top: u32,
    pub bottom: u32,
    pub left: u32,
    pub right: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Strip {
    screen: (u32, u32),
    edge: Edge,
    thickness: u32,
    hides: bool,
}

impl Strip {
    pub fn new(screen: (u32, u32), edge: Edge, thickness: u32, hides: bool) -> Self {
        let room = if edge.is_side() { screen.0 } else { screen.1 };
        Self {
            screen,
            edge,
            thickness: thickness.min(room),
            hides,
        }
    }

    pub const fn screen(self) -> (u32, u32) {
        self.screen
    }

    pub const fn is_side(self) -> bool {
        self.edge.is_side()
    }

    pub const fn thickness(self) -> u32 {
        self.thickness
    }

    pub const fn hides(self) -> bool {
        self.hides
    }

    pub const fn area(self) -> Rect {
        self.shown(WHOLE)
    }

    pub const fn shown(self, permille: u32) -> Rect {
        let (width, height) = self.screen;
        let travel = self.thickness.saturating_sub(LEFT_VISIBLE);
        let gone = (travel * (WHOLE - permille) / WHOLE) as i32;
        let thick = self.thickness;
        match self.edge {
            Edge::Top => Rect::new(0, -gone, width, thick),
            Edge::Bottom => Rect::new(0, (height - thick) as i32 + gone, width, thick),
            Edge::Left => Rect::new(-gone, 0, thick, height),
            Edge::Right => Rect::new((width - thick) as i32 + gone, 0, thick, height),
        }
    }

    pub const fn clear(self) -> Rect {
        let (width, height) = self.screen;
        let thick = self.thickness;
        match self.edge {
            Edge::Top => Rect::new(0, thick as i32, width, height - thick),
            Edge::Bottom => Rect::new(0, 0, width, height - thick),
            Edge::Left => Rect::new(thick as i32, 0, width - thick, height),
            Edge::Right => Rect::new(0, 0, width - thick, height),
        }
    }

    pub const fn usable(self) -> Rect {
        match self.hides {
            true => Rect::sized(self.screen.0, self.screen.1),
            false => self.clear(),
        }
    }

    pub fn reserved(self) -> Reserved {
        let mut reserved = Reserved::default();
        if !self.hides {
            let side = match self.edge {
                Edge::Top => &mut reserved.top,
                Edge::Bottom => &mut reserved.bottom,
                Edge::Left => &mut reserved.left,
                Edge::Right => &mut reserved.right,
            };
            *side = self.thickness;
        }
        reserved
    }

    pub const fn beside(self, size: (u32, u32), margin: u32, gap: i32, along: i32) -> Rect {
        let clear = self.clear();
        let away = gap - margin as i32;
        let (right, bottom) = (clear.x + clear.width as i32, clear.y + clear.height as i32);
        let (x, y) = match self.edge {
            Edge::Top => (along, clear.y + away),
            Edge::Bottom => (along, bottom - size.1 as i32 - away),
            Edge::Left => (clear.x + away, along),
            Edge::Right => (right - size.0 as i32 - away, along),
        };
        Rect::new(x, y, size.0, size.1)
    }

    pub const fn menu_point(self, anchor: (i32, i32), gap: i32) -> (i32, i32) {
        let clear = self.clear();
        match self.edge {
            Edge::Top => (anchor.0, clear.y + gap),
            Edge::Bottom => (anchor.0, clear.height as i32 - gap),
            Edge::Left => (clear.x + gap, anchor.1),
            Edge::Right => (clear.width as i32 - gap, anchor.1),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tuck {
    shown: u32,
    leaves_at: Option<u64>,
    moved_at: Option<u64>,
}

impl Default for Tuck {
    fn default() -> Self {
        Self {
            shown: WHOLE,
            leaves_at: None,
            moved_at: None,
        }
    }
}

impl Tuck {
    pub const fn shown(self) -> u32 {
        self.shown
    }

    pub fn step(&mut self, now: u64, is_wanted: bool, is_lively: bool) -> Option<u64> {
        if is_wanted {
            self.leaves_at = None;
        } else if self.shown > 0 {
            self.leaves_at.get_or_insert(now + WAIT_NS);
        }
        let waits = self
            .leaves_at
            .and_then(|at| at.checked_sub(now))
            .filter(|&left| left > 0);
        let aim = match is_wanted || waits.is_some() {
            true if is_wanted || self.moved_at.is_some() => WHOLE,
            true => self.shown,
            false => 0,
        };
        if self.shown != aim {
            let passed = self.moved_at.map_or(FRAME_NS, |before| now.saturating_sub(before));
            let step = (passed.min(GLIDE_NS) * u64::from(WHOLE) / GLIDE_NS) as u32;
            self.shown = match is_lively {
                false => aim,
                true if aim > self.shown => (self.shown + step).min(aim),
                true => self.shown.saturating_sub(step).max(aim),
            };
        }
        if self.shown != aim {
            self.moved_at = Some(now);
            return Some(FRAME_NS);
        }
        self.moved_at = None;
        if self.shown == 0 {
            self.leaves_at = None;
        }
        waits
    }
}
