use hxdraw::Rect;

use crate::brush::{Brush, SMALL, TEXT_SIZE, middle, text_width};
use crate::theme::Theme;

const WIDTH: u32 = 460;
const ROW: u32 = 24;
const TOP: u32 = 56;
const TITLE_SIZE: f32 = 17.0;

const KEYS: [(&str, &str); 15] = [
    ("Ctrl+T,  Ctrl+W", "Open a tab, close a tab"),
    ("Ctrl+Shift+T", "Open the closed tab again"),
    ("Ctrl+Tab,  Ctrl+1 … 9", "Go to another tab"),
    ("Ctrl+L", "Type an address"),
    ("Ctrl+F,  F3", "Find in the page, find the next place"),
    ("Ctrl+R,  F5", "Load the page again"),
    ("Alt+Left,  Alt+Right", "Go back and forward"),
    ("Alt+Home", "Open the start page"),
    ("Ctrl+D", "Add or remove a bookmark"),
    ("Ctrl+Shift+B", "Show or hide the bookmarks bar"),
    ("Ctrl++,  Ctrl+-,  Ctrl+0", "Change the size of the page"),
    ("F11", "Fill the whole screen"),
    ("F10", "Open the menu"),
    ("Middle button", "Open a link in a new tab, close a tab"),
    ("Ctrl+Q", "Quit"),
];

const ABOUT: [(&str, &str); 6] = [
    ("Version", env!("CARGO_PKG_VERSION")),
    ("Engine", "hxweb, written for HamixOS in Rust"),
    ("Secure connections", "rustls with AWS-LC"),
    ("Pages", "each tab is a separate process without files and network"),
    ("Licence", "GPL-3.0-or-later"),
    ("Source", "github.com/Hamix-Foundation/HamixOS"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    Keys,
    About,
}

impl Card {
    const fn content(self) -> (&'static str, &'static [(&'static str, &'static str)]) {
        match self {
            Self::Keys => ("Keyboard Shortcuts", &KEYS),
            Self::About => ("Nook Browser", &ABOUT),
        }
    }

    pub fn draw(self, brush: &mut Brush, theme: &Theme, size: (u32, u32)) {
        let (title, rows) = self.content();
        let tall = TOP + rows.len() as u32 * ROW + 20;
        let (x, y) = (size.0.saturating_sub(WIDTH) / 2, size.1.saturating_sub(tall) / 2);
        let area = Rect::new(x as i32, y as i32, WIDTH.min(size.0), tall);
        brush.shadow(area, 6, 24);
        brush.round(area, 6, theme.popover);
        brush.ring(area, 6, theme.edge);
        let heading = Rect::new(area.x + 20, area.y + 8, area.width - 40, TOP - 12);
        brush.label(title, heading, TITLE_SIZE, theme.text);
        for (index, (name, value)) in rows.iter().enumerate() {
            let line = area.y + (TOP + index as u32 * ROW) as i32;
            let name_area = Rect::new(area.x + 20, line, 160, ROW);
            brush.label(name, name_area, SMALL, theme.muted);
            let text = Rect::new(area.x + 186, line, area.width.saturating_sub(200), ROW);
            brush.label(value, text, TEXT_SIZE - 0.5, theme.text);
        }
    }
}

pub fn draw_notice(brush: &mut Brush, theme: &Theme, text: &str, size: (u32, u32)) {
    let wide = (text_width(brush.faces(), text, TEXT_SIZE) as u32 + 32).min(size.0.saturating_sub(20));
    let area = Rect::new((size.0 - wide) as i32 / 2, size.1 as i32 - 56, wide, 36);
    brush.shadow(area, 4, 14);
    brush.round(area, 4, theme.popover);
    brush.ring(area, 4, theme.edge);
    let baseline = middle(area, TEXT_SIZE);
    brush.within(area, |brush| {
        brush.text(text, (area.x as f32 + 16.0, baseline), TEXT_SIZE, theme.text);
    });
}
