use alloc::string::String;

use hxdraw::Rect;
use hxkeymap::Key;

use crate::fonts::Text;
use crate::ui::{NodeId, Response, Ui, frame_edges, shrink};

const TAB_SPACES: &str = "    ";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caret {
    pub index: usize,
    pub goal: Option<usize>,
    pub follow: bool,
    pub anchor: Option<usize>,
}

fn byte_of(text: &str, index: usize) -> usize {
    text.char_indices().nth(index).map_or(text.len(), |(b, _)| b)
}

pub fn row_column(text: &str, index: usize) -> (usize, usize) {
    let before = &text[..byte_of(text, index)];
    let row = before.matches('\n').count();
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count());
    (row, column)
}

fn index_of(text: &str, row: usize, column: usize) -> usize {
    let mut index = 0;
    for (r, line) in text.split('\n').enumerate() {
        let length = line.chars().count();
        if r == row {
            return index + column.min(length);
        }
        index += length + 1;
    }
    text.chars().count()
}

fn line_count(text: &str) -> usize {
    text.matches('\n').count() + 1
}

impl Caret {
    pub fn clamped(self, text: &str) -> Self {
        Self {
            index: self.index.min(text.chars().count()),
            goal: None,
            follow: true,
            anchor: None,
        }
    }

    pub fn selection(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        (anchor != self.index).then(|| (anchor.min(self.index), anchor.max(self.index)))
    }
}

fn remove_range(text: &mut String, start: usize, end: usize) {
    let (from, to) = (byte_of(text, start), byte_of(text, end));
    text.replace_range(from..to, "");
}

fn take_selection(text: &mut String, caret: &mut Caret) -> bool {
    let Some((start, end)) = caret.selection() else {
        caret.anchor = None;
        return false;
    };
    remove_range(text, start, end);
    caret.index = start;
    caret.anchor = None;
    true
}

pub fn selected(text: &str, caret: &Caret) -> Option<String> {
    let (start, end) = caret.selection()?;
    Some(String::from(&text[byte_of(text, start)..byte_of(text, end)]))
}

pub fn insert(text: &mut String, caret: &mut Caret, inserted: &str) {
    take_selection(text, caret);
    text.insert_str(byte_of(text, caret.index), inserted);
    caret.index += inserted.chars().count();
    caret.goal = None;
    caret.follow = true;
}

const fn moves(key: Key) -> bool {
    matches!(
        key,
        Key::Left | Key::Right | Key::Home | Key::End | Key::Up | Key::Down | Key::PageUp | Key::PageDown
    )
}

fn apply(text: &mut String, caret: &mut Caret, key: Key, page: usize, extend: bool) -> bool {
    match (moves(key), extend) {
        (true, true) => caret.anchor = caret.anchor.or(Some(caret.index)),
        (true, false) => caret.anchor = None,
        (false, _) => {}
    }
    let removed = match key {
        Key::Char(_) | Key::Enter | Key::Tab => {
            take_selection(text, caret);
            false
        }
        Key::Backspace | Key::Delete => take_selection(text, caret),
        _ => false,
    };
    if removed {
        caret.goal = None;
        caret.follow = true;
        return true;
    }
    let count = text.chars().count();
    let (row, column) = row_column(text, caret.index);
    let goal = caret.goal.unwrap_or(column);
    let mut keep_goal = false;
    let changed = match key {
        Key::Char(c) => {
            text.insert(byte_of(text, caret.index), c);
            caret.index += 1;
            true
        }
        Key::Enter => {
            text.insert(byte_of(text, caret.index), '\n');
            caret.index += 1;
            true
        }
        Key::Tab => {
            text.insert_str(byte_of(text, caret.index), TAB_SPACES);
            caret.index += TAB_SPACES.len();
            true
        }
        Key::Backspace if caret.index > 0 => {
            caret.index -= 1;
            text.remove(byte_of(text, caret.index));
            true
        }
        Key::Delete if caret.index < count => {
            text.remove(byte_of(text, caret.index));
            true
        }
        Key::Left => {
            caret.index = caret.index.saturating_sub(1);
            false
        }
        Key::Right => {
            caret.index = (caret.index + 1).min(count);
            false
        }
        Key::Home => {
            caret.index = index_of(text, row, 0);
            false
        }
        Key::End => {
            caret.index = index_of(text, row, usize::MAX);
            false
        }
        Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
            let target = match key {
                Key::Up => row.checked_sub(1),
                Key::Down => Some(row + 1).filter(|&r| r < line_count(text)),
                Key::PageUp => Some(row.saturating_sub(page)),
                _ => Some((row + page).min(line_count(text) - 1)),
            };
            if let Some(r) = target {
                caret.index = index_of(text, r, goal);
            }
            keep_goal = true;
            false
        }
        _ => false,
    };
    caret.goal = keep_goal.then_some(goal);
    caret.follow = true;
    changed
}

impl Ui {
    fn editor_metrics(&self, id: NodeId) -> Option<(Rect, u32, u32)> {
        let style = self.styles.get(id)?;
        let inner = shrink(self.nodes[id].frame, frame_edges(style));
        let text = Text::of(&self.fonts, style, "");
        Some((inner, text.line_step().max(1), text.line_height()))
    }

    pub(crate) fn edit(&mut self, id: NodeId, key: Key, extend: bool) -> Option<Response> {
        let page = self
            .editor_metrics(id)
            .map_or(1, |(inner, step, _)| (inner.height / step).max(1) as usize);
        let node = &mut self.nodes[id];
        let changed = apply(&mut node.spec.text, &mut node.caret, key, page, extend);
        self.touch(id);
        changed.then_some(Response::Changed(id))
    }

    pub fn caret(&self, id: NodeId) -> (usize, usize) {
        let node = &self.nodes[id];
        row_column(&node.spec.text, node.caret.index)
    }

    pub fn selected_text(&self, id: NodeId) -> Option<String> {
        let node = &self.nodes[id];
        selected(&node.spec.text, &node.caret)
    }

    pub fn insert_text(&mut self, id: NodeId, inserted: &str) {
        let node = &mut self.nodes[id];
        let cleaned: String = match node.spec.single_line {
            true => inserted.chars().filter(|&c| c != '\n' && c != '\r').collect(),
            false => inserted.chars().filter(|&c| c != '\r').collect(),
        };
        insert(&mut node.spec.text, &mut node.caret, &cleaned);
        self.touch(id);
    }

    pub fn delete_selection(&mut self, id: NodeId) -> bool {
        let node = &mut self.nodes[id];
        let removed = take_selection(&mut node.spec.text, &mut node.caret);
        if removed {
            self.touch(id);
        }
        removed
    }

    pub fn select_all(&mut self, id: NodeId) {
        let node = &mut self.nodes[id];
        node.caret.anchor = Some(0);
        node.caret.index = node.spec.text.chars().count();
        self.touch(id);
    }

    pub(crate) fn place_caret(&mut self, id: NodeId, x: i32, y: i32, extend: bool) {
        let Some((inner, step, _)) = self.editor_metrics(id) else {
            return;
        };
        let style = &self.styles[id];
        let node = &self.nodes[id];
        let rows = line_count(&node.spec.text);
        let row = ((((y - inner.y).max(0) as u32 + node.scroll).saturating_add_signed(node.stretch) / step) as usize)
            .min(rows - 1);
        let text = Text::of(&self.fonts, style, &node.spec.text);
        let line = node.spec.text.split('\n').nth(row).unwrap_or("");
        let column = text.column_at(line, x - inner.x);
        let index = index_of(&node.spec.text, row, column);
        let caret = &mut self.nodes[id].caret;
        caret.anchor = match extend {
            true => caret.anchor.or(Some(caret.index)),
            false => Some(index),
        };
        caret.index = index;
        caret.goal = None;
        caret.follow = true;
        self.touch(id);
    }

    pub(crate) fn fit_editor(&mut self, id: NodeId, inner: Rect) {
        let style = &self.styles[id];
        let text = Text::of(&self.fonts, style, "");
        let (step, height) = (text.line_step().max(1), text.line_height());
        let node = &mut self.nodes[id];
        let rows = line_count(&node.spec.text) as u32;
        node.extent = (rows - 1) * step + height;
        if node.caret.follow {
            let (row, _) = row_column(&node.spec.text, node.caret.index);
            let top = row as u32 * step;
            if top < node.scroll {
                node.scroll = top;
            } else if top + height > node.scroll + inner.height {
                node.scroll = top + height - inner.height.min(top + height);
            }
        }
        node.scroll = node.scroll.min(node.extent.saturating_sub(inner.height));
    }
}
