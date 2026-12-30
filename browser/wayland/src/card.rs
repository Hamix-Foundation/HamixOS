use hxdraw::Rect;

use crate::brush::{Brush, SMALL, TEXT_SIZE, middle, text_width};
use crate::icons::Icon;
use crate::theme::Theme;

const RADIUS: u32 = 10;
const BLUR: u32 = 30;
const PADDING: u32 = 24;
const TITLE_SIZE: f32 = 15.0;
const TITLE_BAR: u32 = 52;
const CLOSE: u32 = 28;
const BUTTON: (u32, u32) = (96, 32);

const KEYS_WIDTH: u32 = 520;
const KEYS_ROW: u32 = 30;
const CAP_HEIGHT: u32 = 21;
const CAP_GAP: i32 = 4;

const ABOUT: (u32, u32) = (400, 354);
const LOGO: u32 = 64;
const LOGO_GAP: u32 = 18;
const NAME_SIZE: f32 = 27.0;
const FACT_ROW: u32 = 27;
const FACT_NAME: u32 = 130;
const NAME: &str = "Nook Browser";
const SOURCE: &str = "github.com/Hamix-Foundation/HamixOS";
const SOURCE_ADDRESS: &str = "https://github.com/Hamix-Foundation/HamixOS";

const KEYS: [(&str, &str); 15] = [
    ("Ctrl T | Ctrl W", "Open a tab, close a tab"),
    ("Ctrl Shift T", "Open the closed tab again"),
    ("Ctrl Tab | Ctrl 1–9", "Go to another tab"),
    ("Ctrl L", "Type an address"),
    ("Ctrl F | F3", "Find in the page, find the next place"),
    ("Ctrl R | F5", "Load the page again"),
    ("Alt ← | Alt →", "Go back and forward"),
    ("Alt Home", "Open the start page"),
    ("Ctrl D", "Add or remove a bookmark"),
    ("Ctrl Shift B", "Show or hide the bookmarks bar"),
    ("Ctrl + | − | 0", "Change the size of the page"),
    ("F11", "Fill the whole screen"),
    ("F10", "Open the menu"),
    ("Middle button", "Open a link in a new tab, close a tab"),
    ("Ctrl Q", "Quit"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    Keys,
    About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Close,
    Done,
    Source,
    Inside,
    Outside,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Stay,
    Close,
    Open(&'static str),
}

pub struct Card {
    subject: Subject,
    over: Part,
    connections: &'static str,
}

pub fn close_button(panel: Rect) -> Rect {
    let x = panel.right() as i32 - CLOSE as i32 - 12;
    Rect::new(x, panel.y + 12, CLOSE, CLOSE)
}

pub fn draw_panel(brush: &mut Brush, theme: &Theme, panel: Rect, is_over_close: bool) {
    brush.shadow(panel, RADIUS, BLUR);
    brush.round(panel, RADIUS, theme.popover);
    brush.ring(panel, RADIUS, theme.edge);
    let close = close_button(panel);
    if is_over_close {
        brush.round(close, 5, theme.hover);
    }
    brush.icon(
        Icon::Close,
        close,
        14.0,
        if is_over_close { theme.text } else { theme.muted },
    );
}

pub fn draw_button(brush: &mut Brush, theme: &Theme, area: Rect, label: &str, (is_main, is_over): (bool, bool)) {
    brush.round(area, 5, if is_main { theme.accent } else { theme.bar });
    if is_over {
        brush.round(area, 5, theme.hover);
    }
    if !is_main {
        brush.ring(area, 5, theme.edge);
    }
    let width = text_width(brush.faces(), label, TEXT_SIZE);
    let left = area.x as f32 + (area.width as f32 - width) / 2.0;
    let color = if is_main { theme.accent_text } else { theme.text };
    brush.text(label, (left, middle(area, TEXT_SIZE)), TEXT_SIZE, color);
}

fn draw_centred(brush: &mut Brush, text: &str, area: Rect, size: f32, color: hxdraw::Color) {
    let width = text_width(brush.faces(), text, size);
    let left = area.x as f32 + (area.width as f32 - width) / 2.0;
    brush.text(text, (left, middle(area, size)), size, color);
}

fn draw_caps(brush: &mut Brush, theme: &Theme, keys: &str, row: Rect) {
    let mut x = row.x;
    let y = row.y + (row.height - CAP_HEIGHT) as i32 / 2;
    for (index, choice) in keys.split(" | ").enumerate() {
        if index > 0 {
            x += 4;
            let slash = Rect::new(x, row.y, 8, row.height);
            brush.label("/", slash, SMALL, theme.muted);
            x += 11;
        }
        let words: Vec<&str> = match choice {
            "Middle button" => vec![choice],
            _ => choice.split(' ').collect(),
        };
        for word in words {
            let wide = (text_width(brush.faces(), word, SMALL) as u32 + 13).max(CAP_HEIGHT);
            let cap = Rect::new(x, y, wide, CAP_HEIGHT);
            brush.round(cap, 4, theme.view);
            brush.ring(cap, 4, theme.edge);
            draw_centred(brush, word, cap, SMALL, theme.text);
            x += wide as i32 + CAP_GAP;
        }
    }
}

impl Card {
    pub const fn new(subject: Subject, connections: &'static str) -> Self {
        Self {
            subject,
            over: Part::Outside,
            connections,
        }
    }

    const fn wanted(&self) -> (u32, u32) {
        match self.subject {
            Subject::Keys => (KEYS_WIDTH, TITLE_BAR + KEYS.len() as u32 * KEYS_ROW + PADDING),
            Subject::About => ABOUT,
        }
    }

    fn panel(&self, size: (u32, u32)) -> Rect {
        let (wide, tall) = self.wanted();
        let x = size.0.saturating_sub(wide) / 2;
        let y = size.1.saturating_sub(tall) / 2;
        Rect::new(x as i32, y as i32, wide.min(size.0), tall)
    }

    fn done_button(panel: Rect) -> Rect {
        let x = panel.x + (panel.width - BUTTON.0) as i32 / 2;
        let y = panel.bottom() as i32 - PADDING as i32 - BUTTON.1 as i32;
        Rect::new(x, y, BUTTON.0, BUTTON.1)
    }

    fn source_link(panel: Rect) -> Rect {
        let done = Self::done_button(panel);
        Rect::new(panel.x + 50, done.y - 40, panel.width.saturating_sub(100), 26)
    }

    fn part_at(&self, (x, y): (i32, i32), size: (u32, u32)) -> Part {
        let panel = self.panel(size);
        let is_about = self.subject == Subject::About;
        if !panel.contains(x, y) {
            return Part::Outside;
        }
        if close_button(panel).contains(x, y) {
            return Part::Close;
        }
        if is_about && Self::done_button(panel).contains(x, y) {
            return Part::Done;
        }
        if is_about && Self::source_link(panel).contains(x, y) {
            return Part::Source;
        }
        Part::Inside
    }

    pub fn moved(&mut self, place: (i32, i32), size: (u32, u32)) -> bool {
        let over = self.part_at(place, size);
        std::mem::replace(&mut self.over, over) != over
    }

    pub fn click(&self, place: (i32, i32), size: (u32, u32)) -> Answer {
        match self.part_at(place, size) {
            Part::Inside => Answer::Stay,
            Part::Source => Answer::Open(SOURCE_ADDRESS),
            Part::Close | Part::Done | Part::Outside => Answer::Close,
        }
    }

    pub fn draw(&self, brush: &mut Brush, theme: &Theme, size: (u32, u32)) {
        let panel = self.panel(size);
        brush.fill(Rect::sized(size.0, size.1), theme.veil);
        draw_panel(brush, theme, panel, self.over == Part::Close);
        match self.subject {
            Subject::Keys => Self::draw_keys(brush, theme, panel),
            Subject::About => self.draw_about(brush, theme, panel),
        }
    }

    fn draw_keys(brush: &mut Brush, theme: &Theme, panel: Rect) {
        let left = panel.x + PADDING as i32;
        let heading = Rect::new(left, panel.y, panel.width - 80, TITLE_BAR);
        brush.label("Keyboard Shortcuts", heading, TITLE_SIZE, theme.text);
        let half = (panel.width - 2 * PADDING) * 4 / 10;
        for (index, (keys, meaning)) in KEYS.iter().enumerate() {
            let y = panel.y + (TITLE_BAR + index as u32 * KEYS_ROW) as i32;
            let row = Rect::new(left, y, half, KEYS_ROW);
            draw_caps(brush, theme, keys, row);
            let text = Rect::new(
                left + half as i32 + 8,
                y,
                panel.width - 2 * PADDING - half - 8,
                KEYS_ROW,
            );
            brush.label(meaning, text, TEXT_SIZE, theme.text);
        }
    }

    fn draw_about(&self, brush: &mut Brush, theme: &Theme, panel: Rect) {
        let name_width = text_width(brush.faces(), NAME, NAME_SIZE).ceil() as u32 + 2;
        let start = panel.x + (panel.width - LOGO - LOGO_GAP - name_width) as i32 / 2;
        let logo = Rect::new(start, panel.y + 38, LOGO, LOGO);
        brush.logo(logo, theme.accent);
        let beside = |y: i32, tall: u32| Rect::new(start + (LOGO + LOGO_GAP) as i32, logo.y + y, name_width, tall);
        brush.label(NAME, beside(4, 34), NAME_SIZE, theme.text);
        let version = concat!("Version ", env!("CARGO_PKG_VERSION"));
        brush.label(version, beside(40, 20), SMALL, theme.muted);
        let left = panel.x + PADDING as i32 + 6;
        let facts = [
            ("Engine", "hxweb, written in Rust"),
            ("Connections", self.connections),
            ("Pages", "each in its own sandbox"),
            ("Licence", "GPL-3.0-or-later"),
        ];
        for (index, (name, value)) in facts.iter().enumerate() {
            let y = panel.y + 130 + index as i32 * FACT_ROW as i32;
            brush.label(name, Rect::new(left, y, FACT_NAME, FACT_ROW), TEXT_SIZE, theme.muted);
            let room = panel.width - 2 * PADDING - FACT_NAME;
            let text = Rect::new(left + FACT_NAME as i32, y, room, FACT_ROW);
            brush.label(value, text, TEXT_SIZE, theme.text);
        }
        let link = Self::source_link(panel);
        if self.over == Part::Source {
            brush.round(link, 5, theme.hover);
        }
        draw_centred(brush, SOURCE, link, TEXT_SIZE, theme.accent);
        let done = Self::done_button(panel);
        draw_button(brush, theme, done, "Close", (true, self.over == Part::Done));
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
