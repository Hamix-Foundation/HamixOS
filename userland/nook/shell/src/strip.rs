use hxdraw::Rect;
use nook_ui::app::{chosen_edge, chosen_size};
use nook_ui::panel::Edge;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Strip {
    screen: (u32, u32),
    edge: Edge,
    height: u32,
}

impl Strip {
    pub fn chosen(screen: (u32, u32)) -> Self {
        Self {
            screen,
            edge: chosen_edge(),
            height: chosen_size().height().min(screen.1),
        }
    }

    pub const fn screen(self) -> (u32, u32) {
        self.screen
    }

    pub const fn area(self) -> Rect {
        let top = match self.edge {
            Edge::Top => 0,
            Edge::Bottom => self.screen.1 - self.height,
        };
        Rect::new(0, top as i32, self.screen.0, self.height)
    }

    pub const fn usable(self) -> Rect {
        let top = match self.edge {
            Edge::Top => self.height,
            Edge::Bottom => 0,
        };
        Rect::new(0, top as i32, self.screen.0, self.screen.1 - self.height)
    }

    pub const fn reserved(self) -> (u32, u32) {
        match self.edge {
            Edge::Top => (self.height, 0),
            Edge::Bottom => (0, self.height),
        }
    }

    pub const fn beside(self, height: u32, margin: u32, gap: i32) -> i32 {
        match self.edge {
            Edge::Top => self.height as i32 + gap - margin as i32,
            Edge::Bottom => (self.screen.1 - self.height) as i32 - gap - height as i32 + margin as i32,
        }
    }

    pub const fn menu_line(self, gap: i32) -> i32 {
        match self.edge {
            Edge::Top => self.height as i32 + gap,
            Edge::Bottom => (self.screen.1 - self.height) as i32 - gap,
        }
    }
}
