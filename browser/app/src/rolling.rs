use nook_browser_core::PLAIN_ZOOM;
use nook_ui::{NodeId, Roller, ScrollStep};

use crate::tabs::Tab;

const MIDDLE: u32 = 1 << 24;

pub struct Rolling {
    node: NodeId,
    roller: Roller,
    place: (i32, i32),
    is_inner: bool,
    zoom: i32,
}

impl Rolling {
    pub fn new(tab: &Tab, place: (i32, i32)) -> Self {
        let is_inner = tab.takes_wheel(place);
        let limit = tab.limit(tab.size.1).max(0) as u32;
        let roller = match is_inner {
            true => Roller::new(MIDDLE, 2 * MIDDLE, tab.size.1),
            false => Roller::new(tab.top.max(0) as u32, limit, tab.size.1),
        };
        Self {
            node: tab.node,
            roller,
            place,
            is_inner,
            zoom: tab.zoom.max(1) as i32,
        }
    }

    pub fn belongs_to(&self, tab: &Tab) -> bool {
        self.node == tab.node
    }

    pub fn is_held(&self) -> bool {
        self.roller.is_held()
    }

    pub fn is_moving(&self) -> bool {
        self.roller.is_moving()
    }

    pub fn stretch(&self) -> i32 {
        self.roller.stretch() * self.zoom / PLAIN_ZOOM as i32
    }

    pub fn feel(&mut self, step: ScrollStep, is_lively: bool, now: u64) {
        match step {
            ScrollStep::Touched => self.roller.touch(now),
            ScrollStep::Moved(moved) => self.roller.drag(moved * PLAIN_ZOOM as i32 / self.zoom, now),
            ScrollStep::Released { coasts } => self.roller.let_go(coasts && is_lively, now),
        }
        if !is_lively && self.roller.stretch() != 0 {
            self.roller.settle();
        }
    }

    pub fn advance(&mut self, tab: &mut Tab, now: u64) {
        let height = tab.size.1;
        if !self.is_inner {
            self.roller.fit(tab.limit(height).max(0) as u32, height);
        }
        let before = if self.is_inner {
            self.roller.place() as i32
        } else {
            tab.top
        };
        let was_moving = self.roller.is_moving();
        self.roller.advance(now);
        let moved = self.roller.place() as i32 - before;
        if !was_moving || moved == 0 {
            return;
        }
        match self.is_inner {
            true => {
                tab.wheel(self.place, moved, height);
                tab.top = tab.goal;
                tab.tell_scroll();
            }
            false => tab.roll(self.place, moved),
        }
    }
}
