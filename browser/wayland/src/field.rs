use std::ops::Range;

use hxdraw::Rect;
use hxkeymap::Key;
use hxweb_scene::Typefaces;

use crate::brush::{Brush, middle, text_width};
use crate::theme::Theme;

const MAX_LENGTH: usize = 1 << 16;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    text: String,
    caret: usize,
    anchor: usize,
    first: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub shift: bool,
    pub ctrl: bool,
}

impl Field {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set(&mut self, text: &str) {
        self.text = text.into();
        (self.caret, self.anchor, self.first) = (text.len(), text.len(), 0.0);
    }

    pub const fn select_all(&mut self) {
        (self.anchor, self.caret) = (0, self.text.len());
    }

    pub fn selected(&self) -> &str {
        &self.text[self.range()]
    }

    fn range(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub fn insert(&mut self, text: &str) {
        let line: String = text.chars().filter(|c| !c.is_control()).collect();
        let range = self.range();
        if self.text.len() - range.len() + line.len() > MAX_LENGTH {
            return;
        }
        self.caret = range.start + line.len();
        self.anchor = self.caret;
        self.text.replace_range(range, &line);
    }

    fn before(&self, by_word: bool) -> usize {
        let head = &self.text[..self.caret];
        if by_word {
            let trimmed = head.trim_end_matches(|c: char| !c.is_alphanumeric());
            return trimmed.trim_end_matches(char::is_alphanumeric).len();
        }
        head.char_indices().next_back().map_or(0, |(at, _)| at)
    }

    fn after(&self, by_word: bool) -> usize {
        let tail = &self.text[self.caret..];
        if by_word {
            let rest = tail.trim_start_matches(|c: char| !c.is_alphanumeric());
            return self.text.len() - rest.trim_start_matches(char::is_alphanumeric).len();
        }
        self.caret + tail.chars().next().map_or(0, char::len_utf8)
    }

    fn go(&mut self, to: usize, keeps_anchor: bool) {
        self.caret = to;
        if !keeps_anchor {
            self.anchor = to;
        }
    }

    fn erase(&mut self, to: usize) {
        if self.range().is_empty() {
            self.anchor = to;
        }
        self.insert("");
    }

    pub fn key(&mut self, key: Key, held: Held) -> bool {
        let has_selection = !self.range().is_empty() && !held.shift;
        match key {
            Key::Char(letter) => self.insert(letter.encode_utf8(&mut [0; 4])),
            Key::Backspace => self.erase(self.before(held.ctrl)),
            Key::Delete => self.erase(self.after(held.ctrl)),
            Key::Left if has_selection && !held.ctrl => self.go(self.range().start, false),
            Key::Right if has_selection && !held.ctrl => self.go(self.range().end, false),
            Key::Left => self.go(self.before(held.ctrl), held.shift),
            Key::Right => self.go(self.after(held.ctrl), held.shift),
            Key::Home => self.go(0, held.shift),
            Key::End => self.go(self.text.len(), held.shift),
            Key::Ctrl('a') => self.select_all(),
            _ => return false,
        }
        true
    }

    fn at(&self, faces: &Typefaces, size: f32, x: f32) -> usize {
        let mut left = -self.first;
        for (at, letter) in self.text.char_indices() {
            let width = text_width(faces, letter.encode_utf8(&mut [0; 4]), size);
            if x < left + width / 2.0 {
                return at;
            }
            left += width;
        }
        self.text.len()
    }

    pub fn point(&mut self, faces: &Typefaces, size: f32, x: f32, extends: bool) {
        self.go(self.at(faces, size, x), extends);
    }

    pub fn select_word(&mut self) {
        self.anchor = self.before(true);
        self.caret = self.anchor;
        self.caret = self.after(true);
    }

    pub fn follow(&mut self, faces: &Typefaces, size: f32, room: f32) {
        let caret = text_width(faces, &self.text[..self.caret], size);
        let whole = text_width(faces, &self.text, size);
        self.first = self
            .first
            .clamp((caret - room + 2.0).max(0.0), caret)
            .min((whole - room + 2.0).max(0.0));
    }

    pub fn draw(&self, brush: &mut Brush, theme: &Theme, area: Rect, size: f32, is_focused: bool) {
        let faces = brush.faces();
        let left = area.x as f32 - self.first;
        let place = |at: usize| left + text_width(faces, &self.text[..at], size);
        brush.within(area, |brush| {
            let range = self.range();
            let (tall, top) = (size as u32 + 6, area.y + (area.height as i32 - size as i32 - 6) / 2);
            if is_focused && !range.is_empty() {
                let (from, to) = (place(range.start), place(range.end));
                let area = Rect::new(from as i32, top, (to - from).ceil() as u32 + 1, tall);
                brush.fill(area, theme.selection);
            }
            brush.text(&self.text, (left, middle(area, size)), size, theme.text);
            if is_focused && range.is_empty() {
                brush.fill(Rect::new(place(self.caret) as i32, top, 1, tall), theme.text);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Field, Held};
    use hxkeymap::Key;

    const PLAIN: Held = Held {
        shift: false,
        ctrl: false,
    };
    const SHIFT: Held = Held {
        shift: true,
        ctrl: false,
    };
    const CTRL: Held = Held {
        shift: false,
        ctrl: true,
    };

    fn field(text: &str) -> Field {
        let mut field = Field::default();
        field.set(text);
        field
    }

    #[test]
    fn letters_of_any_length_are_edited() {
        let mut line = field("їжак");
        line.key(Key::Left, PLAIN);
        line.key(Key::Backspace, PLAIN);
        line.key(Key::Char('є'), PLAIN);
        assert_eq!(line.text(), "їжєк");
        line.key(Key::Home, SHIFT);
        assert_eq!(line.selected(), "їжє");
        line.key(Key::Delete, PLAIN);
        assert_eq!(line.text(), "к");
        line.key(Key::Left, PLAIN);
        line.key(Key::Left, PLAIN);
        line.key(Key::Backspace, PLAIN);
        assert_eq!(line.text(), "к");
    }

    #[test]
    fn words_are_steps() {
        let mut line = field("https://uk.wikipedia.org/wiki");
        line.key(Key::Backspace, CTRL);
        assert_eq!(line.text(), "https://uk.wikipedia.org/");
        line.key(Key::Left, CTRL);
        line.key(Key::Delete, CTRL);
        assert_eq!(line.text(), "https://uk.wikipedia./");
    }

    #[test]
    fn pasted_lines_become_one() {
        let mut line = field("one");
        line.select_all();
        line.insert("two\nthree\t");
        assert_eq!(line.text(), "twothree");
    }
}
