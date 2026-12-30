use core::ops::{Deref, DerefMut};

use hxdraw::Rect;
use hxweb_scene::Scale;
use hxweb_wire::Command;
use nook_browser_core::{PLAIN_ZOOM, Tab as Page};
use nook_ui::NodeId;

use crate::engine::Engine;
use crate::view::BAR_WIDTH;

const THUMB_LEAST: u32 = 28;

pub struct Tab {
    pub node: NodeId,
    pub label: NodeId,
    pub close: NodeId,
    pub zoom: u32,
    pub size: (u32, u32),
    is_dark: bool,
    page: Page<Engine>,
}

impl Tab {
    pub fn new((node, label, close): (NodeId, NodeId, NodeId), engine: Engine) -> Self {
        Self {
            node,
            label,
            close,
            zoom: PLAIN_ZOOM,
            size: (1, 1),
            is_dark: false,
            page: Page::new(engine),
        }
    }

    pub const fn scale(&self) -> Scale {
        Scale(self.zoom as f32 / PLAIN_ZOOM as f32)
    }

    pub fn point(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let unzoomed = |value: i32| (value * PLAIN_ZOOM as i32).div_euclid(self.zoom as i32);
        (unzoomed(x), unzoomed(y))
    }

    pub const fn resize_command(&self) -> Command {
        Command::Resize {
            width: self.size.0,
            height: self.size.1,
            dark: self.is_dark,
        }
    }

    pub fn prefer(&mut self, is_dark: bool) {
        if self.is_dark != is_dark {
            self.is_dark = is_dark;
            self.send(self.resize_command());
        }
    }

    pub fn fit(&mut self, view: (u32, u32)) {
        let unzoomed = |length: u32| (length * PLAIN_ZOOM / self.zoom).max(1);
        let size = (unzoomed(view.0.saturating_sub(BAR_WIDTH)), unzoomed(view.1));
        if self.size != size {
            self.size = size;
            self.send(self.resize_command());
        }
    }

    pub fn handle(&self, view: Rect) -> Option<Rect> {
        let track = Rect::new(view.right() as i32 - BAR_WIDTH as i32, view.y, BAR_WIDTH, view.height);
        self.thumb(track, self.size.1, THUMB_LEAST)
    }

    pub fn scroll_by(&mut self, step: i32) {
        let limit = self.limit(self.size.1).max(0);
        self.goal = self.goal.saturating_add(step).clamp(0, limit);
    }
}

impl Deref for Tab {
    type Target = Page<Engine>;

    fn deref(&self) -> &Self::Target {
        &self.page
    }
}

impl DerefMut for Tab {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.page
    }
}
