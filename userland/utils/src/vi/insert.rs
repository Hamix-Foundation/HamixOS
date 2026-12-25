use super::buffer::{Line, Position};
use super::keys::{ENTER, ESC, Key, ctrl};
use super::{Editor, Outcome, text};

impl Editor {
    fn indent_of(&self, line: usize) -> Line {
        let line = self.buffer.line(line);
        match self.options.auto_indent {
            true => line.iter().copied().take_while(|b| matches!(b, b' ' | b'\t')).collect(),
            false => Line::new(),
        }
    }

    pub fn open_line(&mut self, below: bool) {
        let indent = self.indent_of(self.cursor.line);
        let at = self.cursor.line + usize::from(below);
        let column = indent.len();
        self.buffer.insert(at, vec![indent]);
        self.cursor = Position { line: at, column };
    }

    fn insert_text(&mut self, bytes: &[u8]) {
        for (n, piece) in bytes.split(|&b| b == b'\n').enumerate() {
            if n > 0 {
                let indent = self.indent_of(self.cursor.line);
                let column = indent.len();
                self.splice(self.cursor.line, self.cursor.column, vec![Line::new(), indent]);
                self.cursor = Position {
                    line: self.cursor.line + 1,
                    column,
                };
            }
            if !piece.is_empty() {
                self.splice(self.cursor.line, self.cursor.column, vec![piece.to_vec()]);
                self.cursor.column += piece.len();
            }
        }
    }

    fn erase_back(&mut self) {
        let end = self.cursor;
        let start = match end.column {
            0 if end.line == 0 => return,
            0 => Position {
                line: end.line - 1,
                column: self.buffer.line(end.line - 1).len(),
            },
            column => Position {
                line: end.line,
                column: text::before(self.line(), column),
            },
        };
        self.cut(start, end);
        self.cursor = start;
    }

    fn erase_while(&mut self, wanted: impl Fn(char) -> bool) {
        while self.cursor.column > 0 {
            let before = text::before(self.line(), self.cursor.column);
            if !text::char_at(self.line(), before).is_some_and(&wanted) {
                return;
            }
            self.erase_back();
        }
    }

    fn step_in_insert(&mut self, key: Key) {
        let line = self.line();
        self.cursor.column = match key {
            Key::Left => text::before(line, self.cursor.column),
            Key::Right => text::after(line, self.cursor.column),
            Key::Home => 0,
            Key::End => line.len(),
            _ => self.cursor.column,
        };
        let target = match key {
            Key::Up => self.cursor.line.saturating_sub(1),
            Key::Down => (self.cursor.line + 1).min(self.buffer.last()),
            _ => return,
        };
        let cell = text::cell_of(self.line(), self.cursor.column);
        let line = self.buffer.line(target);
        self.cursor = Position {
            line: target,
            column: match text::cells(line).len() > cell {
                true => text::column_at(line, cell),
                false => line.len(),
            },
        };
    }

    pub fn insert(&mut self, count: usize, opened: bool) -> Outcome<()> {
        let mut typed: Vec<u8> = Vec::new();
        self.message = String::from("-- INSERT --");
        loop {
            let key = self.key()?;
            match key {
                ESC => break,
                ENTER | Key::Char('\n') => {
                    self.insert_text(b"\n");
                    typed.push(b'\n');
                }
                Key::Char('\x08' | '\x7f') => {
                    self.erase_back();
                    typed.truncate(text::before(&typed, typed.len()));
                }
                key if key == ctrl('w') => {
                    self.erase_while(char::is_whitespace);
                    self.erase_while(|c| !c.is_whitespace());
                    typed.clear();
                }
                key if key == ctrl('u') => {
                    self.erase_while(|_| true);
                    typed.clear();
                }
                key if key == ctrl('v') => {
                    if let Key::Char(c) = self.key()? {
                        let mut bytes = [0; 4];
                        let bytes = c.encode_utf8(&mut bytes).as_bytes();
                        self.insert_text(bytes);
                        typed.extend_from_slice(bytes);
                    }
                }
                Key::Char(c) => {
                    let mut bytes = [0; 4];
                    let bytes = c.encode_utf8(&mut bytes).as_bytes();
                    self.insert_text(bytes);
                    typed.extend_from_slice(bytes);
                }
                Key::Delete => {
                    let end = text::after(self.line(), self.cursor.column);
                    let line = self.cursor.line;
                    self.cut(self.cursor, Position { line, column: end });
                }
                other => {
                    self.step_in_insert(other);
                    typed.clear();
                }
            }
        }
        for _ in 1..count {
            if opened {
                self.insert_text(b"\n");
            }
            self.insert_text(&typed);
        }
        self.message.clear();
        self.cursor.column = text::before(self.line(), self.cursor.column);
        self.settle();
        Ok(())
    }

    pub fn overwrite(&mut self) -> Outcome<()> {
        let mut covered: Vec<Option<Vec<u8>>> = Vec::new();
        self.message = String::from("-- REPLACE --");
        loop {
            match self.key()? {
                ESC => break,
                ENTER | Key::Char('\n') => {
                    self.insert_text(b"\n");
                    covered.clear();
                }
                Key::Char('\x08' | '\x7f') => {
                    let Some(old) = covered.pop() else { continue };
                    self.erase_back();
                    if let Some(old) = old {
                        self.splice(self.cursor.line, self.cursor.column, vec![old]);
                    }
                }
                Key::Char(c) => {
                    let end = text::after(self.line(), self.cursor.column);
                    let old = self.line()[self.cursor.column..end].to_vec();
                    let line = self.cursor.line;
                    self.cut(self.cursor, Position { line, column: end });
                    covered.push((!old.is_empty()).then_some(old));
                    self.insert_text(c.encode_utf8(&mut [0; 4]).as_bytes());
                }
                other => {
                    self.step_in_insert(other);
                    covered.clear();
                }
            }
        }
        self.message.clear();
        self.cursor.column = text::before(self.line(), self.cursor.column);
        self.settle();
        Ok(())
    }
}
