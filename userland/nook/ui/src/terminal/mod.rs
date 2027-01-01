mod cells;
mod selection;
pub mod shapes;

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use hxkeymap::Key;

pub use cells::columns_of;
use cells::{Line, drawn};
pub use selection::Grain;
use selection::Selection;

pub const SCROLLBACK_LINES: usize = 2000;
const TAB_WIDTH: usize = 8;
const PARAMS: usize = 16;
const PARAM_LIMIT: u16 = 9999;
const TITLE_BYTES: usize = 256;
const ESC: u8 = 0x1b;
const REPLACEMENT: char = '\u{fffd}';

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shade {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attributes {
    pub foreground: Shade,
    pub background: Shade,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
    pub struck: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub attributes: Attributes,
}

impl Cell {
    pub const BLANK: Self = Self {
        ch: ' ',
        attributes: Attributes {
            foreground: Shade::Default,
            background: Shade::Default,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            inverse: false,
            struck: false,
        },
    };
    pub const REST: char = '\0';

    const fn blank(attributes: Attributes) -> Self {
        Self {
            ch: ' ',
            attributes: Attributes {
                background: attributes.background,
                ..Self::BLANK.attributes
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum MouseTracking {
    #[default]
    Off,
    Clicks,
    Drags,
    Motion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Move,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseEvent {
    pub action: MouseAction,
    pub button: MouseButton,
    pub row: usize,
    pub column: usize,
    pub shift: bool,
    pub control: bool,
}

const MOUSE_MOTION: usize = 32;
const MOUSE_SHIFT: usize = 4;
const MOUSE_CONTROL: usize = 16;
const MOUSE_WHEEL: usize = 64;
const MOUSE_NO_BUTTON: usize = 3;
const LEGACY_OFFSET: usize = 32;
const LEGACY_LIMIT: usize = 223;

impl MouseButton {
    const fn code(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Middle => 1,
            Self::Right => 2,
            Self::None => MOUSE_NO_BUTTON,
            Self::WheelUp => MOUSE_WHEEL,
            Self::WheelDown => MOUSE_WHEEL + 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    pub row: usize,
    pub column: usize,
}

#[derive(Clone, Copy, Debug, Default)]
struct Saved {
    cursor: Position,
    attributes: Attributes,
    wrap_pending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    Csi,
    Osc,
    OscEscape,
    Charset(usize),
}

#[derive(Clone, Copy, Debug, Default)]
struct Utf8 {
    value: u32,
    remaining: u8,
}

pub struct Terminal {
    rows: usize,
    columns: usize,
    grid: Vec<Line>,
    primary: Option<Vec<Line>>,
    scrollback: VecDeque<Line>,
    cursor: Position,
    wrap_pending: bool,
    attributes: Attributes,
    saved: Saved,
    top: usize,
    bottom: usize,
    autowrap: bool,
    cursor_visible: bool,
    application_cursor: bool,
    bracketed_paste: bool,
    mouse: MouseTracking,
    mouse_sgr: bool,
    state: State,
    params: Vec<u16>,
    private: Option<u8>,
    intermediate: Option<u8>,
    osc: Vec<u8>,
    utf8: Utf8,
    title: Option<String>,
    replies: Vec<u8>,
    view: usize,
    dropped: u64,
    selection: Option<Selection>,
    drawing: [bool; 2],
    shifted: bool,
}

impl Terminal {
    pub fn new(rows: usize, columns: usize) -> Self {
        let (rows, columns) = (rows.max(1), columns.max(1));
        Self {
            rows,
            columns,
            grid: (0..rows).map(|_| Line::blank(columns, Attributes::default())).collect(),
            primary: None,
            scrollback: VecDeque::new(),
            cursor: Position::default(),
            wrap_pending: false,
            attributes: Attributes::default(),
            saved: Saved::default(),
            top: 0,
            bottom: rows - 1,
            autowrap: true,
            cursor_visible: true,
            application_cursor: false,
            bracketed_paste: false,
            mouse: MouseTracking::Off,
            mouse_sgr: false,
            state: State::Ground,
            params: Vec::new(),
            private: None,
            intermediate: None,
            osc: Vec::new(),
            utf8: Utf8::default(),
            title: None,
            replies: Vec::new(),
            view: 0,
            dropped: 0,
            selection: None,
            drawing: [false; 2],
            shifted: false,
        }
    }

    pub const fn size(&self) -> (usize, usize) {
        (self.rows, self.columns)
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub const fn application_cursor(&self) -> bool {
        self.application_cursor
    }

    pub const fn bracketed_paste(&self) -> bool {
        self.bracketed_paste
    }

    pub const fn alternate_screen(&self) -> bool {
        self.primary.is_some()
    }

    pub fn take_replies(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.replies)
    }

    pub fn history(&self) -> usize {
        self.scrollback.len()
    }

    pub const fn view(&self) -> usize {
        self.view
    }

    pub fn scroll_view(&mut self, lines: i32) {
        if self.alternate_screen() {
            return;
        }
        let wanted = self.view as i64 + i64::from(lines);
        self.view = wanted.clamp(0, self.scrollback.len() as i64) as usize;
    }

    pub fn line(&self, row: usize) -> &[Cell] {
        let history = self.scrollback.len();
        let index = history - self.view + row;
        match index.checked_sub(history) {
            Some(i) => self.grid.get(i).map_or(&[], |line| line),
            None => self.scrollback.get(index).map_or(&[], |line| line),
        }
    }

    pub fn cursor(&self) -> Option<Position> {
        let row = self.cursor.row + self.view;
        (self.cursor_visible && row < self.rows).then_some(Position {
            row,
            column: self.cursor.column,
        })
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.byte(b);
        }
    }

    pub fn resize(&mut self, rows: usize, columns: usize) {
        let (rows, columns) = (rows.max(1), columns.max(1));
        if (rows, columns) == (self.rows, self.columns) {
            return;
        }
        self.selection = None;
        let fit = |screen: &mut Vec<Line>| {
            for line in screen.iter_mut() {
                line.widen(columns);
            }
        };
        fit(&mut self.grid);
        if let Some(primary) = &mut self.primary {
            fit(primary);
            primary.resize_with(rows, || Line::blank(columns, Attributes::default()));
        }
        let from_top = self.grid.len().saturating_sub(rows).min(self.cursor.row);
        let dropped: Vec<Line> = self.grid.drain(..from_top).collect();
        dropped.into_iter().for_each(|line| self.keep(line));
        self.cursor.row -= from_top;
        self.grid.truncate(rows);
        self.grid
            .resize_with(rows, || Line::blank(columns, Attributes::default()));
        self.rows = rows;
        self.columns = columns;
        self.top = 0;
        self.bottom = rows - 1;
        self.cursor.row = self.cursor.row.min(rows - 1);
        self.cursor.column = self.cursor.column.min(columns - 1);
        self.saved.cursor.row = self.saved.cursor.row.min(rows - 1);
        self.saved.cursor.column = self.saved.cursor.column.min(columns - 1);
        self.wrap_pending = false;
        self.view = self.view.min(self.scrollback.len());
    }

    fn keep(&mut self, line: Line) {
        if self.primary.is_some() {
            return;
        }
        if self.scrollback.len() == SCROLLBACK_LINES {
            self.scrollback.pop_front();
            self.dropped += 1;
        }
        self.scrollback.push_back(line);
        if self.view > 0 {
            self.view = (self.view + 1).min(self.scrollback.len());
        }
    }

    fn byte(&mut self, b: u8) {
        match self.state {
            State::Ground => self.ground(b),
            State::Escape => self.escape(b),
            State::Csi => self.csi(b),
            State::Osc => self.osc(b),
            State::OscEscape => {
                self.state = State::Ground;
                if b == b'\\' {
                    self.finish_osc();
                } else {
                    self.escape(b);
                }
            }
            State::Charset(set) => {
                if let Some(drawing) = self.drawing.get_mut(set) {
                    *drawing = b == b'0';
                }
                self.state = State::Ground;
            }
        }
    }

    fn ground(&mut self, b: u8) {
        if self.utf8.remaining > 0 {
            if b & 0xc0 == 0x80 {
                self.utf8.value = (self.utf8.value << 6) | u32::from(b & 0x3f);
                self.utf8.remaining -= 1;
                if self.utf8.remaining == 0 {
                    self.print(char::from_u32(self.utf8.value).unwrap_or(REPLACEMENT));
                }
                return;
            }
            self.utf8 = Utf8::default();
            self.print(REPLACEMENT);
        }
        match b {
            ESC => self.state = State::Escape,
            0x20..=0x7e => self.print(char::from(b)),
            0x00..=0x1f | 0x7f => self.control(b),
            0xc2..=0xdf => self.start_utf8(b & 0x1f, 1),
            0xe0..=0xef => self.start_utf8(b & 0x0f, 2),
            0xf0..=0xf4 => self.start_utf8(b & 0x07, 3),
            _ => self.print(REPLACEMENT),
        }
    }

    fn start_utf8(&mut self, bits: u8, remaining: u8) {
        self.utf8 = Utf8 {
            value: u32::from(bits),
            remaining,
        };
    }

    fn control(&mut self, b: u8) {
        match b {
            0x08 => {
                self.cursor.column = self.cursor.column.saturating_sub(1);
                self.wrap_pending = false;
            }
            0x09 => {
                let next = (self.cursor.column / TAB_WIDTH + 1) * TAB_WIDTH;
                self.cursor.column = next.min(self.columns - 1);
                self.wrap_pending = false;
            }
            0x0a..=0x0c => self.line_feed(),
            0x0d => self.carriage_return(),
            0x0e => self.shifted = true,
            0x0f => self.shifted = false,
            _ => {}
        }
    }

    fn print(&mut self, c: char) {
        let c = match self.drawing[usize::from(self.shifted)] {
            true => drawn(c),
            false => c,
        };
        let width = columns_of(c).min(self.columns);
        if width == 0 {
            return;
        }
        let overflows = self.cursor.column + width > self.columns;
        if (self.wrap_pending || overflows) && self.autowrap {
            self.grid[self.cursor.row].wraps = true;
            self.carriage_return();
            self.line_feed();
        }
        self.wrap_pending = false;
        let row = self.cursor.row;
        let column = self.cursor.column.min(self.columns - width);
        self.disturb(row..row + 1);
        let attributes = self.attributes;
        self.part_wide(row, column);
        self.part_wide(row, column + width);
        let line = &mut self.grid[row];
        line[column..column + width].fill(Cell {
            ch: Cell::REST,
            attributes,
        });
        line[column].ch = c;
        if column + width < self.columns {
            self.cursor.column = column + width;
        } else {
            self.cursor.column = self.columns - 1;
            self.wrap_pending = self.autowrap;
        }
    }

    fn part_wide(&mut self, row: usize, column: usize) {
        let line = &mut self.grid[row];
        if column > 0 && line.get(column).is_some_and(|cell| cell.ch == Cell::REST) {
            line[column - 1].ch = ' ';
            line[column].ch = ' ';
        }
    }

    fn carriage_return(&mut self) {
        self.cursor.column = 0;
        self.wrap_pending = false;
    }

    fn line_feed(&mut self) {
        self.wrap_pending = false;
        if self.cursor.row == self.bottom {
            self.scroll_up(1);
        } else if self.cursor.row + 1 < self.rows {
            self.cursor.row += 1;
        }
    }

    fn reverse_index(&mut self) {
        self.wrap_pending = false;
        if self.cursor.row == self.top {
            self.scroll_down(1);
        } else {
            self.cursor.row = self.cursor.row.saturating_sub(1);
        }
    }

    fn blank(&self) -> Line {
        Line::blank(self.columns, self.attributes)
    }

    fn scroll_up(&mut self, count: usize) {
        if self.top > 0 || self.primary.is_some() {
            self.disturb(self.top..self.bottom + 1);
        }
        for _ in 0..count.min(self.bottom - self.top + 1) {
            let line = self.grid.remove(self.top);
            if self.top == 0 {
                self.keep(line);
            }
            self.grid.insert(self.bottom, self.blank());
        }
    }

    fn scroll_down(&mut self, count: usize) {
        self.disturb(self.top..self.bottom + 1);
        for _ in 0..count.min(self.bottom - self.top + 1) {
            self.grid.remove(self.bottom);
            self.grid.insert(self.top, self.blank());
        }
    }

    fn escape(&mut self, b: u8) {
        self.state = State::Ground;
        match b {
            b'[' => {
                self.params.clear();
                self.private = None;
                self.intermediate = None;
                self.state = State::Csi;
            }
            b']' => {
                self.osc.clear();
                self.state = State::Osc;
            }
            b'(' | b')' | b'*' | b'+' => self.state = State::Charset(usize::from(b - b'(')),
            b'7' => self.save_cursor(),
            b'8' => self.restore_cursor(),
            b'D' => self.line_feed(),
            b'E' => {
                self.carriage_return();
                self.line_feed();
            }
            b'M' => self.reverse_index(),
            b'c' => self.reset(),
            _ => {}
        }
    }

    fn reset(&mut self) {
        let fresh = Self::new(self.rows, self.columns);
        let (scrollback, dropped) = (core::mem::take(&mut self.scrollback), self.dropped);
        *self = fresh;
        self.scrollback = scrollback;
        self.dropped = dropped;
    }

    fn csi(&mut self, b: u8) {
        match b {
            b'0'..=b'9' => {
                if self.params.is_empty() {
                    self.params.push(0);
                }
                if let Some(p) = self.params.last_mut() {
                    *p = p
                        .saturating_mul(10)
                        .saturating_add(u16::from(b - b'0'))
                        .min(PARAM_LIMIT);
                }
            }
            b';' | b':' => {
                if self.params.is_empty() {
                    self.params.push(0);
                }
                if self.params.len() < PARAMS {
                    self.params.push(0);
                }
            }
            b'<'..=b'?' if self.params.is_empty() => self.private = Some(b),
            0x20..=0x2f => self.intermediate = Some(b),
            0x40..=0x7e => {
                self.state = State::Ground;
                self.dispatch(b);
            }
            ESC => self.state = State::Escape,
            0x18 | 0x1a => self.state = State::Ground,
            0x00..=0x1f => self.control(b),
            _ => {}
        }
    }

    fn param(&self, index: usize, default: usize) -> usize {
        match self.params.get(index).copied() {
            Some(0) | None => default,
            Some(v) => usize::from(v),
        }
    }

    fn dispatch(&mut self, last: u8) {
        if self.intermediate.is_some() {
            return;
        }
        let n = self.param(0, 1);
        match (self.private, last) {
            (None, b'A') => self.move_to(self.cursor.row.saturating_sub(n), self.cursor.column),
            (None, b'B' | b'e') => self.move_to(self.cursor.row + n, self.cursor.column),
            (None, b'C' | b'a') => self.move_to(self.cursor.row, self.cursor.column + n),
            (None, b'D') => self.move_to(self.cursor.row, self.cursor.column.saturating_sub(n)),
            (None, b'E') => self.move_to(self.cursor.row + n, 0),
            (None, b'F') => self.move_to(self.cursor.row.saturating_sub(n), 0),
            (None, b'G' | b'`') => self.move_to(self.cursor.row, n - 1),
            (None, b'H' | b'f') => self.move_to(n - 1, self.param(1, 1) - 1),
            (None, b'd') => self.move_to(n - 1, self.cursor.column),
            (None, b'J') => self.erase_display(self.param(0, 0)),
            (None, b'K') => self.erase_line(self.param(0, 0)),
            (None, b'L') => self.insert_lines(n),
            (None, b'M') => self.delete_lines(n),
            (None, b'@') => self.insert_chars(n),
            (None, b'P') => self.delete_chars(n),
            (None, b'X') => self.erase_chars(n),
            (None, b'S') => self.scroll_up(n),
            (None, b'T') => self.scroll_down(n),
            (None, b'm') => self.select_graphics(),
            (None, b'r') => self.set_region(),
            (None, b's') => self.save_cursor(),
            (None, b'u') => self.restore_cursor(),
            (None, b'n') => self.report(self.param(0, 0)),
            (None, b'c') => self.replies.extend_from_slice(b"\x1b[?6c"),
            (Some(b'>'), b'c') => self.replies.extend_from_slice(b"\x1b[>0;0;0c"),
            (Some(b'?'), b'h') => self.set_modes(true),
            (Some(b'?'), b'l') => self.set_modes(false),
            _ => {}
        }
    }

    fn move_to(&mut self, row: usize, column: usize) {
        self.cursor = Position {
            row: row.min(self.rows - 1),
            column: column.min(self.columns - 1),
        };
        self.wrap_pending = false;
    }

    fn clear(&mut self, row: usize, from: usize, to: usize) {
        let blank = Cell::blank(self.attributes);
        self.disturb(row..row + 1);
        let line = &mut self.grid[row];
        if to >= self.columns {
            line.cut(self.columns);
        }
        let end = to.min(line.len());
        if from < end {
            line[from..end].fill(blank);
        }
    }

    fn erase_display(&mut self, mode: usize) {
        let Position { row, column } = self.cursor;
        match mode {
            0 => {
                self.clear(row, column, self.columns);
                (row + 1..self.rows).for_each(|r| self.clear(r, 0, self.columns));
            }
            1 => {
                (0..row).for_each(|r| self.clear(r, 0, self.columns));
                self.clear(row, 0, column + 1);
            }
            2 => (0..self.rows).for_each(|r| self.clear(r, 0, self.columns)),
            3 => {
                self.dropped += self.scrollback.len() as u64;
                self.scrollback.clear();
                self.selection = None;
                self.view = 0;
            }
            _ => {}
        }
    }

    fn erase_line(&mut self, mode: usize) {
        let Position { row, column } = self.cursor;
        match mode {
            0 => self.clear(row, column, self.columns),
            1 => self.clear(row, 0, column + 1),
            2 => self.clear(row, 0, self.columns),
            _ => {}
        }
    }

    fn insert_lines(&mut self, count: usize) {
        let row = self.cursor.row;
        self.disturb(row..self.bottom + 1);
        if !(self.top..=self.bottom).contains(&row) {
            return;
        }
        for _ in 0..count.min(self.bottom - row + 1) {
            self.grid.remove(self.bottom);
            self.grid.insert(row, self.blank());
        }
        self.carriage_return();
    }

    fn delete_lines(&mut self, count: usize) {
        let row = self.cursor.row;
        self.disturb(row..self.bottom + 1);
        if !(self.top..=self.bottom).contains(&row) {
            return;
        }
        for _ in 0..count.min(self.bottom - row + 1) {
            self.grid.remove(row);
            self.grid.insert(self.bottom, self.blank());
        }
        self.carriage_return();
    }

    fn insert_chars(&mut self, count: usize) {
        let Position { row, column } = self.cursor;
        self.disturb(row..row + 1);
        self.grid[row].cut(self.columns);
        let blank = Cell::blank(self.attributes);
        let tail = &mut self.grid[row][column..];
        let n = count.min(tail.len());
        tail.rotate_right(n);
        tail[..n].fill(blank);
        self.wrap_pending = false;
    }

    fn delete_chars(&mut self, count: usize) {
        let Position { row, column } = self.cursor;
        self.disturb(row..row + 1);
        self.grid[row].cut(self.columns);
        let blank = Cell::blank(self.attributes);
        let tail = &mut self.grid[row][column..];
        let n = count.min(tail.len());
        tail.rotate_left(n);
        let len = tail.len();
        tail[len - n..].fill(blank);
        self.wrap_pending = false;
    }

    fn erase_chars(&mut self, count: usize) {
        let Position { row, column } = self.cursor;
        self.clear(row, column, column + count);
        self.wrap_pending = false;
    }

    fn set_region(&mut self) {
        let top = self.param(0, 1) - 1;
        let bottom = self.param(1, self.rows).min(self.rows) - 1;
        if top < bottom {
            self.top = top;
            self.bottom = bottom;
            self.move_to(0, 0);
        }
    }

    fn save_cursor(&mut self) {
        self.saved = Saved {
            cursor: self.cursor,
            attributes: self.attributes,
            wrap_pending: self.wrap_pending,
        };
    }

    fn restore_cursor(&mut self) {
        self.cursor = Position {
            row: self.saved.cursor.row.min(self.rows - 1),
            column: self.saved.cursor.column.min(self.columns - 1),
        };
        self.attributes = self.saved.attributes;
        self.wrap_pending = self.saved.wrap_pending;
    }

    fn report(&mut self, kind: usize) {
        match kind {
            5 => self.replies.extend_from_slice(b"\x1b[0n"),
            6 => {
                let answer = format!("\x1b[{};{}R", self.cursor.row + 1, self.cursor.column + 1);
                self.replies.extend_from_slice(answer.as_bytes());
            }
            _ => {}
        }
    }

    fn enter_alternate(&mut self) {
        if self.primary.is_none() {
            let fresh = (0..self.rows)
                .map(|_| Line::blank(self.columns, Attributes::default()))
                .collect();
            self.primary = Some(core::mem::replace(&mut self.grid, fresh));
            self.view = 0;
            self.selection = None;
        }
    }

    fn leave_alternate(&mut self) {
        if let Some(primary) = self.primary.take() {
            self.grid = primary;
            self.selection = None;
        }
    }

    fn set_modes(&mut self, on: bool) {
        for index in 0..self.params.len().max(1) {
            match self.params.get(index).copied().unwrap_or(0) {
                1 => self.application_cursor = on,
                7 => self.autowrap = on,
                25 => self.cursor_visible = on,
                47 | 1047 if on => self.enter_alternate(),
                47 | 1047 => self.leave_alternate(),
                1048 if on => self.save_cursor(),
                1048 => self.restore_cursor(),
                1049 if on => {
                    self.save_cursor();
                    self.enter_alternate();
                }
                1049 => {
                    self.leave_alternate();
                    self.restore_cursor();
                }
                2004 => self.bracketed_paste = on,
                1000 => self.track_mouse(MouseTracking::Clicks, on),
                1002 => self.track_mouse(MouseTracking::Drags, on),
                1003 => self.track_mouse(MouseTracking::Motion, on),
                1006 => self.mouse_sgr = on,
                _ => {}
            }
        }
    }

    fn track_mouse(&mut self, mode: MouseTracking, on: bool) {
        self.mouse = match on {
            true => mode,
            false => MouseTracking::Off,
        };
    }

    pub const fn mouse_tracking(&self) -> MouseTracking {
        self.mouse
    }

    pub fn encode_mouse(&self, event: MouseEvent) -> Option<Vec<u8>> {
        let wanted = match (event.action, event.button) {
            (MouseAction::Move, MouseButton::None) => MouseTracking::Motion,
            (MouseAction::Move, _) => MouseTracking::Drags,
            _ => MouseTracking::Clicks,
        };
        if self.mouse < wanted || self.mouse == MouseTracking::Off {
            return None;
        }
        let wheel = matches!(event.button, MouseButton::WheelUp | MouseButton::WheelDown);
        if wheel && event.action == MouseAction::Release {
            return None;
        }
        let mut code = event.button.code();
        if event.action == MouseAction::Move {
            code += MOUSE_MOTION;
        }
        if event.shift {
            code += MOUSE_SHIFT;
        }
        if event.control {
            code += MOUSE_CONTROL;
        }
        let (column, row) = (event.column.min(self.columns - 1) + 1, event.row.min(self.rows - 1) + 1);
        if self.mouse_sgr {
            let end = if event.action == MouseAction::Release { 'm' } else { 'M' };
            return Some(format!("\x1b[<{code};{column};{row}{end}").into_bytes());
        }
        if event.action == MouseAction::Release {
            code = (code & !0b11) | MOUSE_NO_BUTTON;
        }
        let legacy = |v: usize| (v.min(LEGACY_LIMIT) + LEGACY_OFFSET) as u8;
        Some(vec![0x1b, b'[', b'M', legacy(code), legacy(column), legacy(row)])
    }

    fn select_graphics(&mut self) {
        if self.params.is_empty() {
            self.attributes = Attributes::default();
            return;
        }
        let mut i = 0;
        while i < self.params.len() {
            let p = self.params[i];
            let a = &mut self.attributes;
            match p {
                0 => *a = Attributes::default(),
                1 => a.bold = true,
                2 => a.dim = true,
                3 => a.italic = true,
                4 => a.underline = true,
                7 => a.inverse = true,
                9 => a.struck = true,
                22 => {
                    a.bold = false;
                    a.dim = false;
                }
                23 => a.italic = false,
                24 => a.underline = false,
                27 => a.inverse = false,
                29 => a.struck = false,
                30..=37 => a.foreground = Shade::Indexed((p - 30) as u8),
                39 => a.foreground = Shade::Default,
                40..=47 => a.background = Shade::Indexed((p - 40) as u8),
                49 => a.background = Shade::Default,
                90..=97 => a.foreground = Shade::Indexed((p - 90 + 8) as u8),
                100..=107 => a.background = Shade::Indexed((p - 100 + 8) as u8),
                38 | 48 => {
                    let (shade, used) = self.extended(i + 1);
                    let a = &mut self.attributes;
                    match (p, shade) {
                        (38, Some(s)) => a.foreground = s,
                        (_, Some(s)) => a.background = s,
                        _ => {}
                    }
                    i += used;
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn extended(&self, at: usize) -> (Option<Shade>, usize) {
        let channel = |k: usize| self.params.get(at + k).map(|&v| v.min(255) as u8);
        match self.params.get(at).copied() {
            Some(5) => (channel(1).map(Shade::Indexed), 2),
            Some(2) => match (channel(1), channel(2), channel(3)) {
                (Some(r), Some(g), Some(b)) => (Some(Shade::Rgb(r, g, b)), 4),
                _ => (None, self.params.len() - at),
            },
            _ => (None, self.params.len() - at),
        }
    }

    fn osc(&mut self, b: u8) {
        match b {
            0x07 => {
                self.state = State::Ground;
                self.finish_osc();
            }
            ESC => self.state = State::OscEscape,
            _ if self.osc.len() < TITLE_BYTES => self.osc.push(b),
            _ => {}
        }
    }

    fn finish_osc(&mut self) {
        let text = core::mem::take(&mut self.osc);
        let Some(split) = text.iter().position(|&b| b == b';') else {
            return;
        };
        if matches!(&text[..split], b"0" | b"2") {
            self.title = Some(String::from_utf8_lossy(&text[split + 1..]).into_owned());
        }
    }
}

fn control_code(c: char) -> Option<u8> {
    match c.to_ascii_lowercase() {
        l @ 'a'..='z' => Some(l as u8 - b'a' + 1),
        '@' | ' ' | '2' => Some(0),
        '[' | '3' => Some(ESC),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '7' | '/' => Some(0x1f),
        '?' | '8' => Some(0x7f),
        _ => None,
    }
}

pub fn key_bytes(key: Key, application_cursor: bool, out: &mut Vec<u8>) {
    let cursor = |out: &mut Vec<u8>, last: u8| {
        let lead: &[u8] = if application_cursor { b"\x1bO" } else { b"\x1b[" };
        out.extend_from_slice(lead);
        out.push(last);
    };
    match key {
        Key::None => {}
        Key::Char(c) => {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
        Key::Ctrl(c) => out.extend(control_code(c)),
        Key::Escape => out.push(ESC),
        Key::Backspace => out.push(0x7f),
        Key::Tab => out.push(b'\t'),
        Key::Enter => out.push(b'\r'),
        Key::Up => cursor(out, b'A'),
        Key::Down => cursor(out, b'B'),
        Key::Right => cursor(out, b'C'),
        Key::Left => cursor(out, b'D'),
        Key::Home => cursor(out, b'H'),
        Key::End => cursor(out, b'F'),
        Key::PageUp => out.extend_from_slice(b"\x1b[5~"),
        Key::PageDown => out.extend_from_slice(b"\x1b[6~"),
        Key::Delete => out.extend_from_slice(b"\x1b[3~"),
    }
}

pub const fn palette(index: u8) -> (u8, u8, u8) {
    const BASE: [(u8, u8, u8); 16] = [
        (0x2e, 0x34, 0x36),
        (0xcc, 0x00, 0x00),
        (0x4e, 0x9a, 0x06),
        (0xc4, 0xa0, 0x00),
        (0x34, 0x65, 0xa4),
        (0x75, 0x50, 0x7b),
        (0x06, 0x98, 0x9a),
        (0xd3, 0xd7, 0xcf),
        (0x55, 0x57, 0x53),
        (0xef, 0x29, 0x29),
        (0x8a, 0xe2, 0x34),
        (0xfc, 0xe9, 0x4f),
        (0x72, 0x9f, 0xcf),
        (0xad, 0x7f, 0xa8),
        (0x34, 0xe2, 0xe2),
        (0xee, 0xee, 0xec),
    ];
    const fn level(step: u8) -> u8 {
        match step {
            0 => 0,
            s => 55 + s * 40,
        }
    }
    match index {
        0..=15 => BASE[index as usize],
        16..=231 => {
            let i = index - 16;
            (level(i / 36), level(i / 6 % 6), level(i % 6))
        }
        _ => {
            let gray = 8 + (index - 232) * 10;
            (gray, gray, gray)
        }
    }
}
