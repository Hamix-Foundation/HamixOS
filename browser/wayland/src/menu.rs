use hxdraw::Rect;
use hxkeymap::Key;
use hxweb_scene::Typefaces;

use crate::brush::{Brush, SMALL, TEXT_SIZE, text_width};
use crate::icons::Icon;
use crate::theme::Theme;

const ROW: u32 = 28;
const LINE: u32 = 9;
const PADDING: u32 = 5;
const ICON_ROOM: i32 = 30;
const LEAST: u32 = 190;
const MOST: u32 = 380;
const RADIUS: u32 = 4;
const SHADOW: u32 = 18;
const OVERLAP: i32 = 3;

#[derive(Clone, Debug, PartialEq)]
pub enum Action<T> {
    Do(T),
    Open(Vec<Row<T>>),
    Line,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row<T> {
    label: String,
    hint: &'static str,
    icon: Option<Icon>,
    is_enabled: bool,
    action: Action<T>,
}

impl<T> Row<T> {
    pub fn new(label: &str, action: T) -> Self {
        Self::with(label, Action::Do(action))
    }

    fn with(label: &str, action: Action<T>) -> Self {
        Self {
            label: label.into(),
            hint: "",
            icon: None,
            is_enabled: true,
            action,
        }
    }

    pub fn list(label: &str, rows: Vec<Self>) -> Self {
        let is_enabled = !rows.is_empty();
        Self::with(label, Action::Open(rows)).enabled(is_enabled)
    }

    pub fn line() -> Self {
        Self::with("", Action::Line)
    }

    pub const fn hint(mut self, hint: &'static str) -> Self {
        self.hint = hint;
        self
    }

    pub const fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub const fn enabled(mut self, is_enabled: bool) -> Self {
        self.is_enabled = is_enabled;
        self
    }

    pub const fn checked(mut self, is_checked: bool) -> Self {
        self.icon = if is_checked { Some(Icon::Check) } else { None };
        self
    }

    const fn height(&self) -> u32 {
        if matches!(self.action, Action::Line) { LINE } else { ROW }
    }

    fn is_choice(&self) -> bool {
        self.is_enabled && !matches!(self.action, Action::Line)
    }
}

struct Level<T> {
    rows: Vec<Row<T>>,
    area: Rect,
    chosen: Option<usize>,
}

impl<T> Level<T> {
    fn new(rows: Vec<Row<T>>, faces: &Typefaces) -> Self {
        let width = |row: &Row<T>| {
            let hint = text_width(faces, row.hint, SMALL);
            text_width(faces, &row.label, TEXT_SIZE) as u32 + hint as u32 + 72
        };
        let wide = rows.iter().map(width).max().unwrap_or(0).clamp(LEAST, MOST);
        let tall = rows.iter().map(Row::height).sum::<u32>() + 2 * PADDING;
        Self {
            rows,
            area: Rect::sized(wide, tall),
            chosen: None,
        }
    }

    fn put(&mut self, x: i32, y: i32, bounds: Rect) {
        let limit = |start: i32, end: i64, length: u32| (end as i32 - length as i32).max(start);
        self.area.x = x.clamp(bounds.x, limit(bounds.x, bounds.right(), self.area.width));
        self.area.y = y.clamp(bounds.y, limit(bounds.y, bounds.bottom(), self.area.height));
    }

    fn places(&self) -> impl Iterator<Item = (Rect, &Row<T>)> {
        let mut y = self.area.y + PADDING as i32;
        self.rows.iter().map(move |row| {
            let place = Rect::new(self.area.x, y, self.area.width, row.height());
            y += row.height() as i32;
            (place, row)
        })
    }

    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        self.places()
            .position(|(place, row)| place.contains(x, y) && row.is_choice())
    }
}

pub struct Menu<T> {
    levels: Vec<Level<T>>,
    bounds: Rect,
    hangs_left: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome<T> {
    Stay,
    Close,
    Chosen(T),
}

impl<T: Clone> Menu<T> {
    pub const fn hangs_left(&self) -> bool {
        self.hangs_left
    }

    pub fn open(rows: Vec<Row<T>>, faces: &Typefaces, at: (i32, i32), hangs_left: bool, bounds: Rect) -> Self {
        let mut level = Level::new(rows, faces);
        let x = if hangs_left {
            at.0 - level.area.width as i32
        } else {
            at.0
        };
        level.put(x, at.1, bounds);
        Self {
            levels: vec![level],
            bounds,
            hangs_left,
        }
    }

    fn descend(&mut self, depth: usize, index: usize, faces: &Typefaces) {
        self.levels.truncate(depth + 1);
        let level = &mut self.levels[depth];
        level.chosen = Some(index);
        let Some(Action::Open(rows)) = level.rows.get(index).filter(|r| r.is_enabled).map(|r| &r.action) else {
            return;
        };
        let mut next = Level::new(rows.clone(), faces);
        let area = level.area;
        let top = level.places().nth(index).map_or(area.y, |(place, _)| place.y) - PADDING as i32;
        let right = area.right() as i32 - OVERLAP;
        let fits = i64::from(right) + i64::from(next.area.width) <= self.bounds.right();
        let x = if fits {
            right
        } else {
            area.x - next.area.width as i32 + OVERLAP
        };
        next.put(x, top, self.bounds);
        self.levels.push(next);
    }

    pub fn moved(&mut self, x: i32, y: i32, faces: &Typefaces) -> bool {
        let Some(depth) = self.levels.iter().rposition(|l| l.area.contains(x, y)) else {
            return false;
        };
        let index = self.levels[depth].row_at(x, y);
        if index == self.levels[depth].chosen {
            return false;
        }
        match index {
            Some(index) => self.descend(depth, index, faces),
            None => {
                self.levels.truncate(depth + 1);
                self.levels[depth].chosen = None;
            }
        }
        true
    }

    fn choose(&mut self, depth: usize, index: usize, faces: &Typefaces) -> Outcome<T> {
        match self.levels[depth].rows.get(index).map(|r| &r.action) {
            Some(Action::Do(action)) => Outcome::Chosen(action.clone()),
            Some(Action::Open(_)) => {
                self.descend(depth, index, faces);
                Outcome::Stay
            }
            _ => Outcome::Stay,
        }
    }

    pub fn click(&mut self, x: i32, y: i32, faces: &Typefaces) -> Outcome<T> {
        let Some(depth) = self.levels.iter().rposition(|l| l.area.contains(x, y)) else {
            return Outcome::Close;
        };
        match self.levels[depth].row_at(x, y) {
            Some(index) => self.choose(depth, index, faces),
            None => Outcome::Stay,
        }
    }

    fn step(&mut self, is_down: bool) {
        let Some(level) = self.levels.last_mut() else {
            return;
        };
        let count = level.rows.len();
        let from = match level.chosen {
            Some(at) => at,
            None if is_down => count - 1,
            None => 0,
        };
        let steps = (1..=count).map(|step| if is_down { from + step } else { from + count - step } % count);
        level.chosen = steps.into_iter().find(|at| level.rows[*at].is_choice());
    }

    pub fn key(&mut self, key: Key, faces: &Typefaces) -> Outcome<T> {
        let depth = self.levels.len() - 1;
        match (key, self.levels[depth].chosen) {
            (Key::Down, _) => self.step(true),
            (Key::Up, _) => self.step(false),
            (Key::Escape, _) => return Outcome::Close,
            (Key::Left, _) if depth > 0 => self.levels.truncate(depth),
            (Key::Right, Some(index)) if matches!(self.levels[depth].rows[index].action, Action::Open(_)) => {
                self.descend(depth, index, faces);
                self.step(true);
            }
            (Key::Enter | Key::Char(' '), Some(index)) => {
                let outcome = self.choose(depth, index, faces);
                if self.levels.len() > depth + 1 {
                    self.step(true);
                }
                return outcome;
            }
            _ => {}
        }
        Outcome::Stay
    }

    pub fn draw(&self, brush: &mut Brush, theme: &Theme) {
        for level in &self.levels {
            brush.shadow(level.area, RADIUS, SHADOW);
            brush.round(level.area, RADIUS, theme.popover);
            brush.ring(level.area, RADIUS, theme.edge);
            for (index, (place, row)) in level.places().enumerate() {
                if let Action::Line = row.action {
                    let line = Rect::new(place.x + 1, place.y + LINE as i32 / 2, place.width - 2, 1);
                    brush.fill(line, theme.pressed);
                    continue;
                }
                let is_chosen = level.chosen == Some(index);
                if is_chosen {
                    let inside = Rect::new(place.x + 4, place.y, place.width - 8, place.height);
                    brush.round(inside, 3, theme.accent);
                }
                let color = match (row.is_enabled, is_chosen) {
                    (false, _) => theme.disabled,
                    (true, true) => theme.accent_text,
                    (true, false) => theme.text,
                };
                if let Some(icon) = row.icon {
                    brush.icon(icon, Rect::new(place.x + 9, place.y, 16, place.height), 14.0, color);
                }
                let hint = text_width(brush.faces(), row.hint, SMALL);
                let right = place.right() as i32 - 12;
                let room = (right - hint as i32 - 10 - place.x - ICON_ROOM).max(0) as u32;
                let label = Rect::new(place.x + ICON_ROOM, place.y, room, place.height);
                brush.label(&row.label, label, TEXT_SIZE, color);
                let faint = if is_chosen { theme.accent_text } else { theme.muted };
                if let Action::Open(_) = row.action {
                    brush.icon(
                        Icon::More,
                        Rect::new(right - 10, place.y, 12, place.height),
                        12.0,
                        color,
                    );
                } else {
                    let area = Rect::new(right - hint as i32, place.y, hint as u32 + 2, place.height);
                    brush.label(row.hint, area, SMALL, faint);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Menu, Outcome, Row};
    use hxdraw::Rect;
    use hxkeymap::Key;
    use hxweb_scene::Typefaces;

    const SANS: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSans-Regular.ttf");
    const BOLD: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSans-Bold.ttf");
    const MONO: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSansMono-Regular.ttf");

    fn faces() -> Option<Typefaces<'static>> {
        Typefaces::parse(SANS, BOLD, MONO)
    }

    fn menu() -> Menu<u32> {
        let inner = vec![
            Row::new("One", 1),
            Row::new("Two", 2).enabled(false),
            Row::new("Three", 3),
        ];
        let rows = vec![
            Row::new("Title", 0).enabled(false),
            Row::list("More", inner),
            Row::line(),
            Row::new("Last", 9),
        ];
        Menu::open(rows, &faces().unwrap(), (380, 10), true, Rect::sized(400, 300))
    }

    #[test]
    fn keys_walk_over_the_choices() {
        let (mut menu, faces) = (menu(), faces().unwrap());
        assert_eq!(menu.key(Key::Down, &faces), Outcome::Stay);
        assert_eq!(menu.key(Key::Right, &faces), Outcome::Stay);
        assert_eq!(menu.key(Key::Down, &faces), Outcome::Stay);
        assert_eq!(menu.key(Key::Enter, &faces), Outcome::Chosen(3));
        assert_eq!(menu.key(Key::Left, &faces), Outcome::Stay);
        assert_eq!(menu.key(Key::Up, &faces), Outcome::Stay);
        assert_eq!(menu.key(Key::Enter, &faces), Outcome::Chosen(9));
    }

    #[test]
    fn a_list_opens_under_the_pointer_and_stays_inside() {
        let (mut menu, faces) = (menu(), faces().unwrap());
        assert!(menu.moved(250, 55, &faces));
        assert_eq!(menu.levels.len(), 2);
        let bounds = Rect::sized(400, 300);
        for level in &menu.levels {
            assert_eq!(level.area.intersect(&bounds), level.area);
        }
        assert_eq!(menu.click(399, 299, &faces), Outcome::Close);
    }
}
