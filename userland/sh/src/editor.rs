use hxposix::fd::{self, Fd};
use hxposix::terminal;

const HISTORY_LIMIT: usize = 500;
const HISTORY_MODE: u32 = 0o600;
const HISTORY_NAME: &str = ".sh_history";
const ESC: u8 = 0x1b;

pub enum Read {
    Line(String),
    Interrupted,
    End,
}

pub struct Candidate {
    pub text: String,
    pub directory: bool,
}

pub struct Editor {
    input: Fd,
    output: Fd,
    history: Vec<String>,
    file: Option<String>,
}

struct State<'a> {
    prompt: &'a str,
    line: Vec<char>,
    cursor: usize,
    output: Fd,
}

impl State<'_> {
    fn write(&self, text: &str) {
        let _ = fd::write_all(self.output, text.as_bytes());
    }

    fn redraw(&self) {
        let line: String = self.line.iter().collect();
        let mut text = format!("\r{}{line}\x1b[K", self.prompt);
        let back = self.line.len() - self.cursor;
        if back > 0 {
            text.push_str(&format!("\x1b[{back}D"));
        }
        self.write(&text);
    }

    fn insert(&mut self, text: &str) {
        let at_end = self.cursor == self.line.len();
        for c in text.chars() {
            self.line.insert(self.cursor, c);
            self.cursor += 1;
        }
        match at_end {
            true => self.write(text),
            false => self.redraw(),
        }
    }

    fn set(&mut self, text: &str) {
        self.line = text.chars().collect();
        self.cursor = self.line.len();
        self.redraw();
    }

    fn text(&self) -> String {
        self.line.iter().collect()
    }

    fn word_start(&self) -> usize {
        let mut at = self.cursor;
        while at > 0 && !matches!(self.line[at - 1], ' ' | '\t' | ';' | '|' | '&' | '(' | '<' | '>') {
            at -= 1;
        }
        at
    }
}

fn common_prefix(items: &[Candidate]) -> String {
    let Some(first) = items.first() else {
        return String::new();
    };
    let mut prefix: Vec<char> = first.text.chars().collect();
    for item in &items[1..] {
        let shared = prefix
            .iter()
            .zip(item.text.chars())
            .take_while(|(a, b)| **a == *b)
            .count();
        prefix.truncate(shared);
    }
    prefix.into_iter().collect()
}

impl Editor {
    pub fn new(input: Fd, output: Fd) -> Self {
        Self {
            input,
            output,
            history: Vec::new(),
            file: None,
        }
    }

    pub fn keep_history(&mut self, path: String) {
        if let Ok(text) = std::fs::read_to_string(&path) {
            let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
            let kept = lines.len().saturating_sub(HISTORY_LIMIT);
            self.history = lines[kept..].iter().map(|l| l.to_string()).collect();
        }
        self.file = Some(path);
    }

    pub fn write_history_to(&mut self, path: Option<String>) {
        self.file = path;
    }

    fn save(&self, line: &str) {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let Some(path) = &self.file else {
            return;
        };
        let opened = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(HISTORY_MODE)
            .open(path);
        if let Ok(mut file) = opened {
            let _ = writeln!(file, "{line}");
        }
    }

    pub fn remember(&mut self, line: &str) {
        let line = line.trim_end();
        if line.trim().is_empty() || self.history.last().is_some_and(|l| l == line) {
            return;
        }
        if self.history.len() == HISTORY_LIMIT {
            self.history.remove(0);
        }
        self.history.push(line.to_string());
        self.save(line);
    }

    fn byte(&self) -> Option<u8> {
        let mut b = [0u8];
        match fd::read(self.input, &mut b) {
            Ok(1) => Some(b[0]),
            _ => None,
        }
    }

    fn character(&self, first: u8) -> Option<char> {
        let extra = match first {
            0xc0..=0xdf => 1,
            0xe0..=0xef => 2,
            0xf0..=0xf7 => 3,
            _ => 0,
        };
        let mut bytes = vec![first];
        for _ in 0..extra {
            bytes.push(self.byte()?);
        }
        std::str::from_utf8(&bytes).ok()?.chars().next()
    }

    pub fn read_line(&mut self, prompt: &str, complete: &mut dyn FnMut(&str, bool) -> Vec<Candidate>) -> Read {
        let saved = terminal::attributes(self.input).ok();
        if let Some(modes) = &saved {
            let _ = terminal::set_attributes_now(self.input, &terminal::character_mode(modes));
        }
        let result = self.edit(prompt, complete);
        if let Some(modes) = &saved {
            let _ = terminal::set_attributes_now(self.input, modes);
        }
        result
    }

    fn edit(&mut self, prompt: &str, complete: &mut dyn FnMut(&str, bool) -> Vec<Candidate>) -> Read {
        let mut s = State {
            prompt,
            line: Vec::new(),
            cursor: 0,
            output: self.output,
        };
        s.write(prompt);
        let mut recalled = self.history.len();
        let mut draft = String::new();
        loop {
            let Some(b) = self.byte() else {
                return Read::End;
            };
            match b {
                b'\r' | b'\n' => {
                    s.write("\n");
                    let text = s.text();
                    self.remember(&text);
                    return Read::Line(text);
                }
                0x03 => {
                    s.write("^C\n");
                    return Read::Interrupted;
                }
                0x04 if s.line.is_empty() => {
                    s.write("\n");
                    return Read::End;
                }
                0x04 => {
                    if s.cursor < s.line.len() {
                        s.line.remove(s.cursor);
                        s.redraw();
                    }
                }
                0x7f | 0x08 => {
                    if s.cursor > 0 {
                        s.cursor -= 1;
                        s.line.remove(s.cursor);
                        match s.cursor == s.line.len() {
                            true => s.write("\x08 \x08"),
                            false => s.redraw(),
                        }
                    }
                }
                0x01 => {
                    s.cursor = 0;
                    s.redraw();
                }
                0x05 => {
                    s.cursor = s.line.len();
                    s.redraw();
                }
                0x02 => self.move_left(&mut s),
                0x06 => self.move_right(&mut s),
                0x0b => {
                    s.line.truncate(s.cursor);
                    s.redraw();
                }
                0x15 => {
                    s.line.drain(..s.cursor);
                    s.cursor = 0;
                    s.redraw();
                }
                0x17 => {
                    let mut start = s.cursor;
                    while start > 0 && s.line[start - 1] == ' ' {
                        start -= 1;
                    }
                    while start > 0 && s.line[start - 1] != ' ' {
                        start -= 1;
                    }
                    s.line.drain(start..s.cursor);
                    s.cursor = start;
                    s.redraw();
                }
                0x0c => {
                    s.write("\x1b[2J\x1b[H");
                    s.redraw();
                }
                b'\t' => self.complete(&mut s, complete),
                ESC => match self.escape() {
                    Some(b'A') => {
                        if recalled == self.history.len() {
                            draft = s.text();
                        }
                        if recalled > 0 {
                            recalled -= 1;
                            s.set(&self.history[recalled]);
                        }
                    }
                    Some(b'B') => {
                        if recalled < self.history.len() {
                            recalled += 1;
                            let text = self.history.get(recalled).cloned().unwrap_or_else(|| draft.clone());
                            s.set(&text);
                        }
                    }
                    Some(b'C') => self.move_right(&mut s),
                    Some(b'D') => self.move_left(&mut s),
                    Some(b'H') => {
                        s.cursor = 0;
                        s.redraw();
                    }
                    Some(b'F') => {
                        s.cursor = s.line.len();
                        s.redraw();
                    }
                    Some(b'3') if s.cursor < s.line.len() => {
                        s.line.remove(s.cursor);
                        s.redraw();
                    }
                    _ => {}
                },
                b if b >= 0x20 => {
                    if let Some(c) = self.character(b) {
                        s.insert(&c.to_string());
                    }
                }
                _ => {}
            }
        }
    }

    fn move_left(&self, s: &mut State) {
        if s.cursor > 0 {
            s.cursor -= 1;
            s.write("\x1b[D");
        }
    }

    fn move_right(&self, s: &mut State) {
        if s.cursor < s.line.len() {
            s.cursor += 1;
            s.write("\x1b[C");
        }
    }

    fn escape(&self) -> Option<u8> {
        let kind = self.byte()?;
        if kind != b'[' && kind != b'O' {
            return None;
        }
        let mut last = self.byte()?;
        let code = last;
        while last.is_ascii_digit() || last == b';' {
            last = self.byte()?;
        }
        Some(match (code, last) {
            (b'1' | b'7', b'~') => b'H',
            (b'4' | b'8', b'~') => b'F',
            (b'3', b'~') => b'3',
            (_, other) => other,
        })
    }

    fn complete(&self, s: &mut State, complete: &mut dyn FnMut(&str, bool) -> Vec<Candidate>) {
        let start = s.word_start();
        let word: String = s.line[start..s.cursor].iter().collect();
        let before: String = s.line[..start].iter().collect();
        let command = before
            .trim_end()
            .chars()
            .last()
            .is_none_or(|c| matches!(c, ';' | '|' | '&' | '('));
        let mut candidates = complete(&word, command && !word.contains('/'));
        candidates.sort_by(|a, b| a.text.cmp(&b.text));
        candidates.dedup_by(|a, b| a.text == b.text);
        match candidates.len() {
            0 => s.write("\x07"),
            1 => {
                let c = &candidates[0];
                let rest: String = c.text.chars().skip(word.chars().count()).collect();
                let tail = if c.directory { "/" } else { " " };
                s.insert(&format!("{rest}{tail}"));
            }
            _ => {
                let prefix = common_prefix(&candidates);
                if prefix.chars().count() > word.chars().count() {
                    let rest: String = prefix.chars().skip(word.chars().count()).collect();
                    s.insert(&rest);
                    return;
                }
                let names: Vec<String> = candidates
                    .iter()
                    .map(|c| {
                        let name = c.text.rsplit('/').next().unwrap_or(&c.text);
                        if c.directory {
                            format!("{name}/")
                        } else {
                            name.to_string()
                        }
                    })
                    .collect();
                s.write(&format!("\n{}\n", names.join("  ")));
                s.redraw();
            }
        }
    }
}

pub fn history_path(histfile: Option<&str>, home: Option<&str>) -> Option<String> {
    match (histfile, home) {
        (Some(path), _) if !path.is_empty() => Some(path.to_string()),
        (_, Some(home)) if !home.is_empty() => Some(crate::shell::join_path(home, HISTORY_NAME)),
        _ => None,
    }
}
