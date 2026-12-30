use hxdraw::{Color, Rect};

use crate::brush::{Brush, SMALL, TEXT_SIZE, middle, text_width};
use crate::field::Field;
use crate::icons::Icon;
use crate::theme::{Theme, glass};

const SIZE: (u32, u32) = (400, 42);
const BUTTON: u32 = 28;
const FOUND: Color = glass(0x66, 0xff_d54a);
const CHOSEN: Color = glass(0x99, 0xff_8a1f);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinderPart {
    Field,
    Before,
    Next,
    Close,
    Panel,
}

#[derive(Default)]
pub struct Finder {
    pub field: Field,
    pub places: Vec<Rect>,
    pub chosen: usize,
    pub drawn: u64,
}

impl Finder {
    fn panel(width: u32, top: u32) -> Rect {
        let wide = SIZE.0.min(width.saturating_sub(40));
        Rect::new((width - wide) as i32 - 24, top as i32 + 8, wide, SIZE.1)
    }

    fn area(part: FinderPart, width: u32, top: u32) -> Rect {
        let panel = Self::panel(width, top);
        let button = |index: i32| {
            let x = panel.right() as i32 - 7 - (index + 1) * BUTTON as i32;
            Rect::new(x, panel.y + 7, BUTTON, BUTTON)
        };
        match part {
            FinderPart::Close => button(0),
            FinderPart::Next => button(1),
            FinderPart::Before => button(2),
            FinderPart::Field => Rect::new(panel.x + 7, panel.y + 7, (button(2).x - panel.x - 14) as u32, BUTTON),
            FinderPart::Panel => panel,
        }
    }

    pub fn part_at(&self, (x, y): (i32, i32), width: u32, top: u32) -> Option<FinderPart> {
        [
            FinderPart::Close,
            FinderPart::Next,
            FinderPart::Before,
            FinderPart::Field,
            FinderPart::Panel,
        ]
        .into_iter()
        .find(|part| Self::area(*part, width, top).contains(x, y))
    }

    pub fn text_area(&self, width: u32, top: u32) -> Rect {
        let field = Self::area(FinderPart::Field, width, top);
        Rect::new(field.x + 8, field.y, field.width.saturating_sub(84), field.height)
    }

    pub fn step(&mut self, forward: bool) {
        let count = self.places.len().max(1);
        self.chosen = (self.chosen + if forward { 1 } else { count - 1 }) % count;
    }

    pub fn start_from(&mut self, top: i32) {
        self.chosen = self.places.iter().position(|p| p.y >= top).unwrap_or(0);
    }

    pub fn draw_places(&self, brush: &mut Brush, place: impl Fn(Rect) -> Rect) {
        for (index, found) in self.places.iter().enumerate() {
            brush.fill(place(*found), if index == self.chosen { CHOSEN } else { FOUND });
        }
    }

    pub fn draw(&self, brush: &mut Brush, theme: &Theme, width: u32, top: u32) {
        let panel = Self::panel(width, top);
        brush.shadow(panel, 4, 16);
        brush.round(panel, 4, theme.popover);
        brush.ring(panel, 4, theme.edge);
        let field = Self::area(FinderPart::Field, width, top);
        brush.round(field, 3, theme.view);
        brush.ring(field, 3, theme.accent);
        self.field
            .draw(brush, theme, self.text_area(width, top), TEXT_SIZE, true);
        let is_empty = self.field.text().is_empty();
        let count = match (is_empty, self.places.len()) {
            (true, _) => String::new(),
            (false, 0) => String::from("nothing"),
            (false, count) => format!("{} of {count}", self.chosen + 1),
        };
        let left = field.right() as f32 - 8.0 - text_width(brush.faces(), &count, SMALL);
        let color = if self.places.is_empty() {
            theme.danger
        } else {
            theme.muted
        };
        brush.text(&count, (left, middle(field, SMALL)), SMALL, color);
        for (part, icon) in [
            (FinderPart::Before, Icon::Up),
            (FinderPart::Next, Icon::Down),
            (FinderPart::Close, Icon::Close),
        ] {
            brush.icon(icon, Self::area(part, width, top), 14.0, theme.text);
        }
    }
}
