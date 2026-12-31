use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;

use crate::edit::Caret;

const MOST_CHANGES: usize = 500;
const MOST_BYTES: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Typing,
    Backward,
    Forward,
    Other,
}

struct Change {
    at: usize,
    removed: String,
    inserted: String,
    before: (usize, Option<usize>),
    kind: Kind,
}

impl Change {
    fn bytes(&self) -> usize {
        self.removed.len() + self.inserted.len()
    }

    fn absorb(&mut self, next: &Self) -> bool {
        if self.kind != next.kind {
            return false;
        }
        match next.kind {
            Kind::Typing => {
                let follows = next.removed.is_empty() && next.at == self.at + self.inserted.len();
                let starts_word =
                    next.inserted.starts_with(char::is_whitespace) && !self.inserted.ends_with(char::is_whitespace);
                if follows && !starts_word {
                    self.inserted.push_str(&next.inserted);
                    return true;
                }
                false
            }
            Kind::Backward if next.at + next.removed.len() == self.at => {
                self.removed.insert_str(0, &next.removed);
                self.at = next.at;
                true
            }
            Kind::Forward if next.at == self.at => {
                self.removed.push_str(&next.removed);
                true
            }
            _ => false,
        }
    }
}

#[derive(Default)]
pub(crate) struct History {
    done: Vec<Change>,
    undone: Vec<Change>,
    is_sealed: bool,
}

impl History {
    pub(crate) fn seal(&mut self) {
        self.is_sealed = true;
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    fn record(&mut self, change: Change) {
        self.undone.clear();
        let is_absorbed = !self.is_sealed && self.done.last_mut().is_some_and(|last| last.absorb(&change));
        self.is_sealed = false;
        if !is_absorbed {
            self.done.push(change);
        }
        let mut held: usize = self.done.iter().map(Change::bytes).sum();
        while self.done.len() > 1 && (self.done.len() > MOST_CHANGES || held > MOST_BYTES) {
            held -= self.done.remove(0).bytes();
        }
    }

    pub(crate) fn undo(&mut self, text: &mut String, caret: &mut Caret) -> bool {
        let Some(change) = self.done.pop() else {
            return false;
        };
        text.replace_range(change.at..change.at + change.inserted.len(), &change.removed);
        (caret.index, caret.anchor) = change.before;
        caret.goal = None;
        caret.follow = true;
        self.undone.push(change);
        self.is_sealed = true;
        true
    }

    pub(crate) fn redo(&mut self, text: &mut String, caret: &mut Caret) -> bool {
        let Some(change) = self.undone.pop() else {
            return false;
        };
        text.replace_range(change.at..change.at + change.removed.len(), &change.inserted);
        caret.index = change.at + change.inserted.len();
        caret.anchor = None;
        caret.goal = None;
        caret.follow = true;
        self.done.push(change);
        self.is_sealed = true;
        true
    }
}

pub(crate) fn splice(
    text: &mut String,
    caret: &mut Caret,
    history: &mut History,
    range: Range<usize>,
    inserted: &str,
    kind: Kind,
) -> bool {
    let before = (caret.index, caret.anchor);
    caret.anchor = None;
    if range.is_empty() && inserted.is_empty() {
        return false;
    }
    let at = range.start;
    let removed = String::from(&text[range.clone()]);
    text.replace_range(range, inserted);
    caret.index = at + inserted.len();
    history.record(Change {
        at,
        removed,
        inserted: String::from(inserted),
        before,
        kind,
    });
    true
}
