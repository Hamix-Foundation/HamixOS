use alloc::string::String;

use hxdraw::Rect;
use hxkeymap::Key;

use crate::fonts::Text;
use crate::history::{History, Kind, splice};
use crate::ui::{NodeId, Response, Ui, frame_edges, shrink};

const TAB_SPACES: &str = "    ";
const DOUBLE_PRESS_NS: u64 = 400_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Caret {
    pub index: usize,
    pub goal: Option<usize>,
    pub follow: bool,
    pub anchor: Option<usize>,
}

fn floor(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn previous(text: &str, index: usize) -> usize {
    text[..index].chars().next_back().map_or(0, |c| index - c.len_utf8())
}

fn next(text: &str, index: usize) -> usize {
    text[index..]
        .chars()
        .next()
        .map_or(text.len(), |c| index + c.len_utf8())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn previous_word(text: &str, index: usize) -> usize {
    let before = text[..index].trim_end_matches(|c: char| !is_word(c));
    before.trim_end_matches(is_word).len()
}

fn next_word(text: &str, index: usize) -> usize {
    let after = text[index..].trim_start_matches(|c: char| !is_word(c));
    text.len() - after.trim_start_matches(is_word).len()
}

fn word_around(text: &str, index: usize) -> (usize, usize) {
    let start = text[..index].trim_end_matches(is_word).len();
    let end = text.len() - text[index..].trim_start_matches(is_word).len();
    match start == end {
        true => (index, next(text, index)),
        false => (start, end),
    }
}

pub fn row_column(text: &str, index: usize) -> (usize, usize) {
    let before = &text[..floor(text, index)];
    let row = before.bytes().filter(|&b| b == b'\n').count();
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count());
    (row, column)
}

fn index_of(text: &str, row: usize, column: usize) -> usize {
    let mut start = 0;
    for (r, line) in text.split('\n').enumerate() {
        if r == row {
            return start + line.char_indices().nth(column).map_or(line.len(), |(b, _)| b);
        }
        start += line.len() + 1;
    }
    text.len()
}

fn line_count(text: &str) -> usize {
    text.bytes().filter(|&b| b == b'\n').count() + 1
}

impl Caret {
    pub fn clamped(self, text: &str) -> Self {
        Self {
            index: floor(text, self.index),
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

pub fn selected(text: &str, caret: &Caret) -> Option<String> {
    let (start, end) = caret.selection()?;
    Some(String::from(&text[start..end]))
}

const fn moves(key: Key) -> bool {
    matches!(
        key,
        Key::Left | Key::Right | Key::Home | Key::End | Key::Up | Key::Down | Key::PageUp | Key::PageDown
    )
}

struct Edited<'a> {
    text: &'a mut String,
    caret: &'a mut Caret,
    history: &'a mut History,
}

impl Edited<'_> {
    fn replace(&mut self, start: usize, end: usize, inserted: &str, kind: Kind) -> bool {
        splice(self.text, self.caret, self.history, start..end, inserted, kind)
    }

    fn type_in(&mut self, inserted: &str, kind: Kind) -> bool {
        let (start, end) = self.caret.selection().unwrap_or((self.caret.index, self.caret.index));
        self.replace(start, end, inserted, kind)
    }

    fn erase(&mut self, to: usize) -> bool {
        if let Some((start, end)) = self.caret.selection() {
            return self.replace(start, end, "", Kind::Other);
        }
        let from = self.caret.index;
        let kind = if to < from { Kind::Backward } else { Kind::Forward };
        self.replace(from.min(to), from.max(to), "", kind)
    }

    fn apply(&mut self, key: Key, page: usize, modifiers: Modifiers) -> bool {
        match (moves(key), modifiers.shift) {
            (true, true) => self.caret.anchor = self.caret.anchor.or(Some(self.caret.index)),
            (true, false) => self.caret.anchor = None,
            (false, _) => {}
        }
        if moves(key) {
            self.history.seal();
        }
        let index = self.caret.index;
        let (row, column) = row_column(self.text, index);
        let goal = self.caret.goal.unwrap_or(column);
        let mut keep_goal = false;
        let changed = match key {
            Key::Char(c) => self.type_in(c.encode_utf8(&mut [0; 4]), Kind::Typing),
            Key::Enter => self.type_in("\n", Kind::Other),
            Key::Tab => self.type_in(TAB_SPACES, Kind::Other),
            Key::Backspace if modifiers.ctrl => self.erase(previous_word(self.text, index)),
            Key::Backspace => self.erase(previous(self.text, index)),
            Key::Delete if modifiers.ctrl => self.erase(next_word(self.text, index)),
            Key::Delete => self.erase(next(self.text, index)),
            Key::Left => {
                self.caret.index = match modifiers.ctrl {
                    true => previous_word(self.text, index),
                    false => previous(self.text, index),
                };
                false
            }
            Key::Right => {
                self.caret.index = match modifiers.ctrl {
                    true => next_word(self.text, index),
                    false => next(self.text, index),
                };
                false
            }
            Key::Home => {
                self.caret.index = match modifiers.ctrl {
                    true => 0,
                    false => index_of(self.text, row, 0),
                };
                false
            }
            Key::End => {
                self.caret.index = match modifiers.ctrl {
                    true => self.text.len(),
                    false => index_of(self.text, row, usize::MAX),
                };
                false
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => {
                let target = match key {
                    Key::Up => row.checked_sub(1),
                    Key::Down => Some(row + 1).filter(|&r| r < line_count(self.text)),
                    Key::PageUp => Some(row.saturating_sub(page)),
                    _ => Some((row + page).min(line_count(self.text) - 1)),
                };
                if let Some(r) = target {
                    self.caret.index = index_of(self.text, r, goal);
                }
                keep_goal = true;
                false
            }
            _ => false,
        };
        self.caret.goal = keep_goal.then_some(goal);
        self.caret.follow = true;
        changed
    }
}

impl Ui {
    fn editor_metrics(&self, id: NodeId) -> Option<(Rect, u32, u32)> {
        let style = self.styles.get(id)?;
        let inner = shrink(self.nodes[id].frame, frame_edges(style));
        let text = Text::of(&self.fonts, style, "");
        Some((inner, text.line_step().max(1), text.line_height()))
    }

    fn edited(&mut self, id: NodeId) -> Option<Edited<'_>> {
        let node = self.nodes.get_mut(id)?;
        Some(Edited {
            text: &mut node.spec.text,
            caret: &mut node.caret,
            history: &mut node.history,
        })
    }

    pub(crate) fn edit(&mut self, id: NodeId, key: Key, modifiers: Modifiers) -> Option<Response> {
        let page = self
            .editor_metrics(id)
            .map_or(1, |(inner, step, _)| (inner.height / step).max(1) as usize);
        let changed = self.edited(id)?.apply(key, page, modifiers);
        self.touch(id);
        changed.then_some(Response::Changed(id))
    }

    pub fn caret(&self, id: NodeId) -> (usize, usize) {
        self.nodes
            .get(id)
            .map_or((0, 0), |node| row_column(&node.spec.text, node.caret.index))
    }

    pub fn selected_text(&self, id: NodeId) -> Option<String> {
        let node = self.nodes.get(id)?;
        selected(&node.spec.text, &node.caret)
    }

    pub fn insert_text(&mut self, id: NodeId, inserted: &str) {
        let Some(node) = self.nodes.get(id) else {
            return;
        };
        let single = node.spec.single_line;
        let cleaned: String = inserted
            .chars()
            .filter(|&c| c != '\r' && !(single && c == '\n'))
            .collect();
        if let Some(mut edited) = self.edited(id) {
            edited.type_in(&cleaned, Kind::Other);
            edited.caret.goal = None;
            edited.caret.follow = true;
            self.touch(id);
        }
    }

    pub fn delete_selection(&mut self, id: NodeId) -> bool {
        let removed = self.edited(id).is_some_and(|mut edited| {
            edited
                .caret
                .selection()
                .is_some_and(|(start, end)| edited.replace(start, end, "", Kind::Other))
        });
        if removed {
            self.touch(id);
        }
        removed
    }

    pub fn select_all(&mut self, id: NodeId) {
        let Some(node) = self.nodes.get_mut(id) else {
            return;
        };
        node.caret.anchor = Some(0);
        node.caret.index = node.spec.text.len();
        self.touch(id);
    }

    pub fn can_undo(&self, id: NodeId) -> bool {
        self.nodes.get(id).is_some_and(|node| node.history.can_undo())
    }

    pub fn can_redo(&self, id: NodeId) -> bool {
        self.nodes.get(id).is_some_and(|node| node.history.can_redo())
    }

    pub fn undo(&mut self, id: NodeId) -> bool {
        let done = self
            .edited(id)
            .is_some_and(|edited| edited.history.undo(edited.text, edited.caret));
        if done {
            self.touch(id);
        }
        done
    }

    pub fn redo(&mut self, id: NodeId) -> bool {
        let done = self
            .edited(id)
            .is_some_and(|edited| edited.history.redo(edited.text, edited.caret));
        if done {
            self.touch(id);
        }
        done
    }

    pub(crate) fn pressed_twice(&mut self, id: NodeId) -> bool {
        let Some(index) = self.nodes.get(id).map(|node| node.caret.index) else {
            return false;
        };
        let now = self.motion.now;
        let twice = self.last_press.is_some_and(|(last, at, when)| {
            last == id && at == index && now > 0 && now.saturating_sub(when) < DOUBLE_PRESS_NS
        });
        self.last_press = (!twice).then_some((id, index, now));
        twice
    }

    pub(crate) fn select_word(&mut self, id: NodeId) {
        let Some(node) = self.nodes.get_mut(id).filter(|node| !node.spec.masked) else {
            return;
        };
        let (start, end) = word_around(&node.spec.text, node.caret.index);
        node.caret.anchor = Some(start);
        node.caret.index = end;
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
