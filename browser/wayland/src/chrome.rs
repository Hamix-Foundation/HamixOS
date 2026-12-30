use hxdraw::{Color, Rect};
use hxweb_scene::Typefaces;

use crate::brush::{Brush, SMALL, TEXT_SIZE, middle, text_width};
use crate::field::Field;
use crate::icons::Icon;
use crate::theme::Theme;

pub const STRIP: u32 = 38;
pub const BAR: u32 = 42;
pub const SHELF: u32 = 30;
pub const SCROLL_WIDTH: u32 = 12;
const BUTTON: u32 = 32;
const BUTTON_TALL: u32 = 30;
const GAP: i32 = 6;
const WINDOW_BUTTON: u32 = 36;
const TAB_MOST: u32 = 230;
const TAB_LEAST: u32 = 40;
const TAB_TOP: i32 = 5;
const TABS_LEFT: i32 = 8;
const HANDLE_LEAST: u32 = 40;
const CLOSE_SIZE: u32 = 20;
const CLOSE_NEEDS: u32 = 84;
const RADIUS: u32 = 4;
const ICON: f32 = 16.0;
const FIELD_ICON: u32 = 30;
const ZOOM_WIDTH: u32 = 46;
const MARK_MOST: u32 = 170;
const HINT_TALL: u32 = 24;
const SUGGESTION: u32 = 32;
pub const PLAIN_ZOOM: u32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Back,
    Forward,
    Reload,
    Site,
    Address,
    Zoom,
    Star,
    MainMenu,
    NewTab,
    Minimize,
    Maximize,
    Close,
    Tab(usize),
    CloseTab(usize),
    Mark(usize),
    Handle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Own,
    Secure,
    Open,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub title: String,
    pub is_loading: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub icon: Icon,
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub width: u32,
    pub labels: Vec<Label>,
    pub current: usize,
    pub address: String,
    pub field: Field,
    pub is_typing: bool,
    pub trust: Trust,
    pub is_marked: bool,
    pub marks: Vec<String>,
    pub shows_marks: bool,
    pub is_loading: bool,
    pub can_travel: (bool, bool),
    pub progress: (u32, u32),
    pub hovered: Option<Part>,
    pub zoom: u32,
    pub has_main_menu: bool,
    pub is_active: bool,
    pub is_maximized: bool,
    pub is_fullscreen: bool,
    pub is_framed: bool,
}

pub const fn height(shows_marks: bool, is_fullscreen: bool) -> u32 {
    match (is_fullscreen, shows_marks) {
        (true, _) => 0,
        (false, true) => STRIP + BAR + SHELF,
        (false, false) => STRIP + BAR,
    }
}

pub const fn tip(part: Part, is_loading: bool, is_marked: bool) -> Option<&'static str> {
    Some(match part {
        Part::Back => "Back  (Alt+Left)",
        Part::Forward => "Forward  (Alt+Right)",
        Part::Reload if is_loading => "Stop  (Esc)",
        Part::Reload => "Reload  (Ctrl+R)",
        Part::Zoom => "Reset the zoom  (Ctrl+0)",
        Part::Star if is_marked => "Remove the bookmark  (Ctrl+D)",
        Part::Star => "Add a bookmark  (Ctrl+D)",
        Part::MainMenu => "Menu  (F10)",
        Part::NewTab => "New tab  (Ctrl+T)",
        Part::CloseTab(_) => "Close the tab  (Ctrl+W)",
        _ => return None,
    })
}

impl Look {
    pub fn height(&self) -> u32 {
        height(self.shows_marks, self.is_fullscreen)
    }

    fn tab_width(&self) -> u32 {
        let buttons = if self.is_framed { 0 } else { 3 * WINDOW_BUTTON };
        let kept = buttons + BUTTON + HANDLE_LEAST + 2 * TABS_LEFT as u32;
        let room = self.width.saturating_sub(kept) / self.labels.len().max(1) as u32;
        room.clamp(TAB_LEAST, TAB_MOST)
    }

    pub fn area(&self, part: Part) -> Rect {
        let right = self.width as i32;
        let tool = |index: i32| {
            Rect::new(
                GAP + index * (BUTTON as i32 + 2),
                STRIP as i32 + GAP,
                BUTTON,
                BUTTON_TALL,
            )
        };
        let window = |index: i32| Rect::new(right - (index + 1) * WINDOW_BUTTON as i32 - 4, 5, WINDOW_BUTTON - 2, 28);
        let wide = self.tab_width() as i32;
        let address = || {
            let left = tool(3).x + 4;
            let end = right - GAP - BUTTON as i32 - 6;
            Rect::new(left, STRIP as i32 + GAP, (end - left).max(60) as u32, BUTTON_TALL)
        };
        let inside = |from_right: u32, width: u32| {
            let field = address();
            Rect::new(
                field.right() as i32 - (from_right + width) as i32,
                field.y,
                width,
                field.height,
            )
        };
        match part {
            Part::Back => tool(0),
            Part::Forward => tool(1),
            Part::Reload => tool(2),
            Part::Address => address(),
            Part::Site => Rect::new(address().x, address().y, FIELD_ICON, BUTTON_TALL),
            Part::Star => inside(0, FIELD_ICON),
            Part::Zoom => inside(FIELD_ICON, ZOOM_WIDTH),
            Part::MainMenu => Rect::new(right - GAP - BUTTON as i32, STRIP as i32 + GAP, BUTTON, BUTTON_TALL),
            Part::NewTab => {
                let x = TABS_LEFT + self.labels.len() as i32 * wide + 4;
                let end = if self.is_framed { right } else { window(2).x };
                Rect::new(x.min(end - BUTTON as i32 - 4), TAB_TOP + 1, 28, 28)
            }
            Part::Minimize => window(2),
            Part::Maximize => window(1),
            Part::Close => window(0),
            Part::Tab(index) => {
                let x = TABS_LEFT + index as i32 * wide;
                Rect::new(x, TAB_TOP, wide as u32 - 2, STRIP - TAB_TOP as u32)
            }
            Part::CloseTab(index) => {
                let tab = self.area(Part::Tab(index));
                Rect::new(
                    tab.right() as i32 - CLOSE_SIZE as i32 - 7,
                    tab.y + 6,
                    CLOSE_SIZE,
                    CLOSE_SIZE,
                )
            }
            Part::Mark(index) => {
                let wide = MARK_MOST.min(self.width.saturating_sub(2 * GAP as u32) / self.marks.len().max(1) as u32);
                Rect::new(
                    GAP + (index as u32 * wide) as i32,
                    (STRIP + BAR) as i32,
                    wide.max(1),
                    SHELF - 3,
                )
            }
            Part::Handle => Rect::sized(self.width, STRIP),
        }
    }

    pub fn text_area(&self) -> Rect {
        let field = self.area(Part::Address);
        let taken = FIELD_ICON * 2 + if self.zoom == PLAIN_ZOOM { 0 } else { ZOOM_WIDTH };
        Rect::new(
            field.x + FIELD_ICON as i32,
            field.y,
            field.width.saturating_sub(taken + 4),
            field.height,
        )
    }

    fn closes(&self, index: usize) -> bool {
        index == self.current || self.tab_width() >= CLOSE_NEEDS
    }

    fn parts(&self) -> impl Iterator<Item = Part> {
        let tabs = (0..self.labels.len()).flat_map(|i| [Part::CloseTab(i), Part::Tab(i)]);
        let marks = (0..if self.shows_marks { self.marks.len() } else { 0 }).map(Part::Mark);
        let fixed = [
            Part::Close,
            Part::Maximize,
            Part::Minimize,
            Part::NewTab,
            Part::Back,
            Part::Forward,
            Part::Reload,
            Part::MainMenu,
            Part::Star,
            Part::Zoom,
            Part::Site,
        ];
        fixed
            .into_iter()
            .chain(tabs)
            .chain(marks)
            .chain([Part::Address, Part::Handle])
            .filter(|part| match part {
                Part::Close | Part::Maximize | Part::Minimize => !self.is_framed,
                Part::CloseTab(index) => self.closes(*index),
                Part::Zoom => self.zoom != PLAIN_ZOOM,
                _ => true,
            })
    }

    pub fn part_at(&self, x: i32, y: i32) -> Option<Part> {
        if self.is_fullscreen {
            return None;
        }
        self.parts().find(|part| self.area(*part).contains(x, y))
    }

    fn button(&self, brush: &mut Brush, theme: &Theme, part: Part, icon: Icon, is_on: bool) {
        let area = self.area(part);
        let is_hovered = self.hovered == Some(part) && is_on;
        let is_held = part == Part::MainMenu && self.has_main_menu;
        if is_hovered || is_held {
            brush.round(area, RADIUS, if is_held { theme.pressed } else { theme.hover });
        }
        let color = if is_on { theme.text } else { theme.disabled };
        brush.icon(icon, area, ICON, color);
    }

    fn draw_strip(&self, brush: &mut Brush, theme: &Theme) {
        for (index, label) in self.labels.iter().enumerate() {
            let area = self.area(Part::Tab(index));
            let is_current = index == self.current;
            let hovered = matches!(self.hovered, Some(Part::Tab(at) | Part::CloseTab(at)) if at == index);
            if is_current {
                let tall = Rect::new(area.x, area.y, area.width, area.height + RADIUS);
                brush.round(tall, RADIUS, theme.bar);
                let line = Rect::new(area.x + RADIUS as i32, area.y, area.width - 2 * RADIUS, 2);
                brush.fill(line, if self.is_active { theme.accent } else { theme.edge });
            } else if hovered {
                let inside = Rect::new(area.x, area.y + 1, area.width, area.height - 5);
                brush.round(inside, RADIUS, theme.hover);
            } else if index + 1 != self.current && index + 1 < self.labels.len() {
                brush.fill(
                    Rect::new(area.right() as i32, area.y + 8, 1, area.height - 16),
                    theme.edge,
                );
            }
            let closes = self.closes(index);
            let mut left = area.x + 11;
            if label.is_loading {
                let place = Rect::new(left, area.y + area.height as i32 / 2 - 3, 6, 6);
                brush.round(place, 3, theme.accent);
                left += 13;
            }
            let right = if closes {
                self.area(Part::CloseTab(index)).x - 4
            } else {
                area.right() as i32 - 6
            };
            let color = if is_current { theme.text } else { theme.muted };
            let room = Rect::new(left, area.y, (right - left).max(0) as u32, area.height);
            brush.label(&label.title, room, TEXT_SIZE, color);
            if closes {
                let place = self.area(Part::CloseTab(index));
                if self.hovered == Some(Part::CloseTab(index)) {
                    brush.round(place, 3, theme.pressed);
                }
                brush.icon(Icon::Close, place, 12.0, color);
            }
        }
    }

    fn draw_window_buttons(&self, brush: &mut Brush, theme: &Theme) {
        let larger = if self.is_maximized {
            Icon::Restore
        } else {
            Icon::Maximize
        };
        for (part, icon) in [
            (Part::Minimize, Icon::Minimize),
            (Part::Maximize, larger),
            (Part::Close, Icon::Close),
        ] {
            let area = self.area(part);
            let is_hovered = self.hovered == Some(part);
            if is_hovered {
                let color = if part == Part::Close { theme.danger } else { theme.hover };
                brush.round(area, RADIUS, color);
            }
            let color = match (is_hovered && part == Part::Close, self.is_active) {
                (true, _) => Color(0xffff_ffff),
                (false, true) => theme.text,
                (false, false) => theme.muted,
            };
            brush.icon(icon, area, 15.0, color);
        }
    }

    fn draw_address(&self, brush: &mut Brush, theme: &Theme) {
        let field = self.area(Part::Address);
        brush.round(field, RADIUS, theme.view);
        brush.ring(field, RADIUS, if self.is_typing { theme.accent } else { theme.edge });
        let (icon, color) = match (self.is_typing, self.trust) {
            (true, _) | (_, Trust::Own) => (Icon::Search, theme.muted),
            (false, Trust::Secure) => (Icon::Lock, theme.muted),
            (false, Trust::Open | Trust::Failed) => (Icon::Warning, theme.danger),
        };
        brush.icon(icon, self.area(Part::Site), 14.0, color);
        let area = self.text_area();
        if self.is_typing {
            self.field.draw(brush, theme, area, TEXT_SIZE, true);
        }
        let is_empty = if self.is_typing {
            self.field.text().is_empty()
        } else {
            self.address.is_empty()
        };
        if is_empty {
            let area = Rect::new(area.x + 2, area.y, area.width.saturating_sub(2), area.height);
            brush.label("Search or enter an address", area, TEXT_SIZE, theme.disabled);
        } else if !self.is_typing {
            let (scheme, rest) = self.address.split_once("://").unwrap_or(("", &self.address));
            let start = if scheme.is_empty() || scheme == "https" {
                0
            } else {
                scheme.len() + 3
            };
            let shown = if scheme == "https" { rest } else { &self.address };
            let host = start + shown[start..].find(['/', '?', '#']).unwrap_or(shown.len() - start);
            let faces = brush.faces();
            let mut left = area.x;
            for (text, color) in [
                (&shown[..start], theme.muted),
                (&shown[start..host], theme.text),
                (&shown[host..], theme.muted),
            ] {
                let room = (area.right() as i32 - left).max(0) as u32;
                brush.label(text, Rect::new(left, area.y, room, area.height), TEXT_SIZE, color);
                left += text_width(faces, text, TEXT_SIZE).ceil() as i32;
            }
        }
        if self.zoom != PLAIN_ZOOM {
            let area = self.area(Part::Zoom);
            let badge = Rect::new(area.x, area.y + 5, area.width, area.height - 10);
            let is_hovered = self.hovered == Some(Part::Zoom);
            brush.round(badge, 3, if is_hovered { theme.pressed } else { theme.hover });
            let text = format!("{}%", self.zoom);
            let left = badge.x as f32 + (badge.width as f32 - text_width(brush.faces(), &text, SMALL)) / 2.0;
            brush.text(&text, (left, middle(badge, SMALL)), SMALL, theme.text);
        }
        if self.trust != Trust::Own {
            let area = self.area(Part::Star);
            let (icon, color) = match self.is_marked {
                true => (Icon::StarFilled, theme.accent),
                false if self.hovered == Some(Part::Star) => (Icon::Star, theme.text),
                false => (Icon::Star, theme.muted),
            };
            brush.icon(icon, area, 15.0, color);
        }
    }

    fn draw_marks(&self, brush: &mut Brush, theme: &Theme) {
        for (index, title) in self.marks.iter().enumerate() {
            let area = self.area(Part::Mark(index));
            if area.width < 30 {
                break;
            }
            if self.hovered == Some(Part::Mark(index)) {
                brush.round(area, RADIUS, theme.hover);
            }
            let icon = Rect::new(area.x + 7, area.y, 14, area.height);
            brush.icon(Icon::Page, icon, 13.0, theme.muted);
            let text = Rect::new(area.x + 26, area.y, area.width.saturating_sub(34), area.height);
            brush.label(title, text, SMALL, theme.text);
        }
    }

    pub fn draw(&self, brush: &mut Brush, theme: &Theme) {
        if self.is_fullscreen {
            return;
        }
        let tall = self.height();
        brush.fill(Rect::sized(self.width, STRIP), theme.strip);
        self.draw_strip(brush, theme);
        self.button(brush, theme, Part::NewTab, Icon::Plus, true);
        if !self.is_framed {
            self.draw_window_buttons(brush, theme);
        }
        brush.fill(Rect::new(0, STRIP as i32, self.width, tall - STRIP), theme.bar);
        let reload = if self.is_loading { Icon::Close } else { Icon::Reload };
        self.button(brush, theme, Part::Back, Icon::Back, self.can_travel.0);
        self.button(brush, theme, Part::Forward, Icon::Forward, self.can_travel.1);
        self.button(brush, theme, Part::Reload, reload, true);
        self.button(brush, theme, Part::MainMenu, Icon::Dots, true);
        self.draw_address(brush, theme);
        if self.shows_marks {
            self.draw_marks(brush, theme);
        }
        let bottom = tall as i32 - 1;
        brush.fill(Rect::new(0, bottom, self.width, 1), theme.line);
        if self.is_loading {
            const PARTS: u32 = 12;
            let done = self.width / PARTS;
            let rest = (self.width - done) * self.progress.0.min(self.progress.1) / self.progress.1.max(1);
            brush.fill(Rect::new(0, bottom - 1, done + rest, 2), theme.accent);
        }
    }

    pub fn suggestion_rows(&self, count: usize) -> Rect {
        let field = self.area(Part::Address);
        Rect::new(
            field.x,
            field.bottom() as i32 + 4,
            field.width,
            count as u32 * SUGGESTION + 8,
        )
    }

    pub fn suggestion_at(&self, count: usize, x: i32, y: i32) -> Option<usize> {
        let area = self.suggestion_rows(count);
        let row = (y - area.y - 4).div_euclid(SUGGESTION as i32);
        (area.contains(x, y) && (0..count as i32).contains(&row)).then_some(row as usize)
    }

    pub fn draw_suggestions(&self, brush: &mut Brush, theme: &Theme, rows: &[Suggestion], chosen: Option<usize>) {
        let area = self.suggestion_rows(rows.len());
        brush.shadow(area, RADIUS, 18);
        brush.round(area, RADIUS, theme.popover);
        brush.ring(area, RADIUS, theme.edge);
        for (index, row) in rows.iter().enumerate() {
            let y = area.y + 4 + (index as u32 * SUGGESTION) as i32;
            let place = Rect::new(area.x + 4, y, area.width - 8, SUGGESTION);
            let is_chosen = chosen == Some(index);
            if is_chosen {
                brush.round(place, 3, theme.accent);
            }
            let (color, faint) = match is_chosen {
                true => (theme.accent_text, theme.accent_text),
                false => (theme.text, theme.muted),
            };
            brush.icon(row.icon, Rect::new(place.x + 6, y, 16, SUGGESTION), 14.0, faint);
            let room = place.width.saturating_sub(40);
            let title = text_width(brush.faces(), &row.title, TEXT_SIZE).ceil() as u32 + 1;
            let title = title.min(if row.url.is_empty() { room } else { room * 3 / 5 });
            brush.label(
                &row.title,
                Rect::new(place.x + 32, y, title, SUGGESTION),
                TEXT_SIZE,
                color,
            );
            let url = Rect::new(
                place.x + 44 + title as i32,
                y,
                room.saturating_sub(title + 12),
                SUGGESTION,
            );
            brush.label(&row.url, url, SMALL, faint);
        }
    }
}

pub fn hint_area(faces: &Typefaces, text: &str, size: (u32, u32)) -> Rect {
    let wide = (text_width(faces, text, SMALL) as u32 + 18).min(size.0 * 2 / 3);
    Rect::new(0, size.1.saturating_sub(HINT_TALL) as i32, wide, HINT_TALL)
}

pub fn draw_hint(brush: &mut Brush, theme: &Theme, text: &str, size: (u32, u32)) {
    let area = hint_area(brush.faces(), text, size);
    brush.fill(area, theme.popover);
    brush.ring(area, 0, theme.edge);
    let inside = Rect::new(area.x + 8, area.y, area.width - 14, area.height);
    brush.label(text, inside, SMALL, theme.text);
}

pub fn draw_tip(brush: &mut Brush, theme: &Theme, text: &str, under: Rect, width: u32) {
    let wide = text_width(brush.faces(), text, SMALL) as u32 + 18;
    let x = under.x.min(width as i32 - wide as i32 - 6).max(6);
    let area = Rect::new(x, under.bottom() as i32 + 6, wide, 26);
    brush.shadow(area, RADIUS, 10);
    brush.round(area, RADIUS, theme.popover);
    brush.ring(area, RADIUS, theme.edge);
    brush.text(text, (area.x as f32 + 9.0, middle(area, SMALL)), SMALL, theme.text);
}

pub fn draw_scroll(brush: &mut Brush, theme: &Theme, track: Rect, thumb: Option<Rect>, is_held: bool) {
    brush.fill(track, theme.strip);
    if let Some(thumb) = thumb {
        let inside = Rect::new(
            thumb.x + 3,
            thumb.y + 2,
            thumb.width - 6,
            thumb.height.saturating_sub(4),
        );
        brush.round(inside, 3, if is_held { theme.muted } else { theme.edge });
    }
}
