mod buffer;
mod command;
mod ex;
mod insert;
mod keys;
mod motion;
mod pattern;
mod screen;
mod text;

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::ops::Range;
use std::time::SystemTime;

use buffer::{Buffer, Line, Position};
use keys::{ENTER, ESC, Key, Keys, ctrl};
use motion::Find;
use pattern::Pattern;
use screen::{Screen, Status as StatusLine};

use crate::util::{Flags, Status, Tool, describe};

const UNNAMED: char = '"';
const DEFAULT_SHIFT: usize = 8;

enum Stop {
    Finished,
    Refused(String),
}

impl From<String> for Stop {
    fn from(text: String) -> Self {
        Self::Refused(text)
    }
}

impl From<&str> for Stop {
    fn from(text: &str) -> Self {
        Self::Refused(text.to_string())
    }
}

type Outcome<T> = Result<T, Stop>;

#[derive(Clone, Default)]
struct Register {
    lines: Vec<Line>,
    whole: bool,
}

#[derive(Clone, Default)]
struct Repeat {
    keys: Vec<Key>,
    count: Option<usize>,
    register: Option<char>,
}

struct Options {
    ignore_case: bool,
    auto_indent: bool,
    wrap_search: bool,
    shift: usize,
}

struct Substitution {
    pattern: String,
    with: String,
}

struct Editor {
    buffer: Buffer,
    cursor: Position,
    wanted_cell: Option<usize>,
    path: Option<String>,
    files: Vec<String>,
    file: usize,
    changed_at: Option<SystemTime>,
    registers: BTreeMap<char, Register>,
    marks: BTreeMap<char, Position>,
    pattern: Option<String>,
    search_forward: bool,
    found: Option<Find>,
    substitution: Option<Substitution>,
    last: Repeat,
    repeating: bool,
    options: Options,
    keys: Keys,
    screen: Screen,
    message: String,
    visual: bool,
    warned: bool,
    failed: bool,
}

impl Editor {
    fn new(files: Vec<String>, visual: bool) -> Self {
        Self {
            buffer: Buffer::new(b""),
            cursor: Position::default(),
            wanted_cell: None,
            path: None,
            files,
            file: 0,
            changed_at: None,
            registers: BTreeMap::new(),
            marks: BTreeMap::new(),
            pattern: None,
            search_forward: true,
            found: None,
            substitution: None,
            last: Repeat::default(),
            repeating: false,
            options: Options {
                ignore_case: false,
                auto_indent: false,
                wrap_search: true,
                shift: DEFAULT_SHIFT,
            },
            keys: Keys::new(hxposix::fd::STDIN),
            screen: Screen::open(visual),
            message: String::new(),
            visual,
            warned: false,
            failed: false,
        }
    }

    fn line(&self) -> &[u8] {
        self.buffer.line(self.cursor.line)
    }

    fn draw(&mut self, left: &str, at_status: Option<usize>) {
        let status = StatusLine { left, at_status };
        self.screen.draw(&self.buffer, self.cursor, &status);
    }

    fn key(&mut self) -> Outcome<Key> {
        if self.keys.waiting() {
            let message = self.message.clone();
            self.draw(&message, None);
        }
        self.keys.next().ok_or(Stop::Finished)
    }

    fn ask(&mut self, prompt: char) -> Outcome<Option<String>> {
        let mut text = String::new();
        loop {
            if self.keys.waiting() {
                let shown = format!("{prompt}{text}");
                self.draw(&shown, Some(shown.chars().count()));
            }
            match self.keys.next().ok_or(Stop::Finished)? {
                ESC => return Ok(None),
                ENTER | Key::Char('\n') => return Ok(Some(text)),
                Key::Char('\x08' | '\x7f') => {
                    if text.pop().is_none() {
                        return Ok(None);
                    }
                }
                key if key == ctrl('u') => text.clear(),
                key if key == ctrl('v') => {
                    if let Key::Char(c) = self.keys.next().ok_or(Stop::Finished)? {
                        text.push(c);
                    }
                }
                Key::Char(c) => text.push(c),
                _ => {}
            }
        }
    }

    fn show(&mut self, lines: &[String]) -> Outcome<()> {
        if self.screen.is_live() {
            if let [only] = lines {
                self.message = only.clone();
                return Ok(());
            }
            self.screen.leave();
            print!("{}\n[press any key]", lines.join("\n"));
            let _ = std::io::stdout().flush();
            self.screen.enter();
            self.keys.next().ok_or(Stop::Finished)?;
            return Ok(());
        }
        let mut out = std::io::stdout().lock();
        for line in lines {
            let _ = writeln!(out, "{line}");
        }
        let _ = out.flush();
        Ok(())
    }

    fn compile(&self, source: &str) -> Outcome<Pattern> {
        Ok(Pattern::new(source, self.options.ignore_case)?)
    }

    fn current_pattern(&self) -> Outcome<Pattern> {
        let source = self.pattern.as_deref().ok_or("no previous regular expression")?;
        self.compile(source)
    }

    fn move_to(&mut self, to: Position) {
        self.cursor = to;
        self.settle();
    }

    fn settle(&mut self) {
        self.cursor.line = self.cursor.line.min(self.buffer.last());
        let line = self.buffer.line(self.cursor.line);
        self.cursor.column = self.cursor.column.min(text::last_char(line));
    }

    fn go_to_line(&mut self, line: usize) {
        let line = line.min(self.buffer.last());
        self.cursor = Position {
            line,
            column: text::first_nonblank(self.buffer.line(line)),
        };
    }

    fn store(&mut self, name: Option<char>, taken: Register) {
        if let Some(name) = name.filter(|n| *n != UNNAMED) {
            let key = name.to_ascii_lowercase();
            match self.registers.get_mut(&key).filter(|_| name.is_ascii_uppercase()) {
                Some(old) => old.append(&taken),
                None => {
                    self.registers.insert(key, taken.clone());
                }
            }
        }
        self.registers.insert(UNNAMED, taken);
    }

    fn register(&self, name: Option<char>) -> Outcome<Register> {
        let name = name.unwrap_or(UNNAMED).to_ascii_lowercase();
        Ok(self.registers.get(&name).cloned().ok_or("the register is empty")?)
    }

    fn put(&mut self, register: &Register, count: usize, after: bool) {
        if register.whole {
            let at = self.cursor.line + usize::from(after);
            let lines: Vec<Line> = (0..count).flat_map(|_| register.lines.iter().cloned()).collect();
            self.buffer.insert(at, lines);
            self.go_to_line(at);
            return;
        }
        let mut column = self.cursor.column;
        if after {
            column = text::after(self.line(), column);
        }
        let mut lines: Vec<Line> = vec![Line::new()];
        for _ in 0..count {
            for (n, piece) in register.lines.iter().enumerate() {
                if n > 0 {
                    lines.push(Line::new());
                }
                lines.last_mut().into_iter().for_each(|l| l.extend_from_slice(piece));
            }
        }
        let single = lines.len() == 1;
        let inserted = lines[0].len();
        self.splice(self.cursor.line, column, lines);
        self.cursor.column = match single {
            true => text::before(self.line(), column + inserted),
            false => column,
        };
        self.settle();
    }

    fn splice(&mut self, at: usize, column: usize, mut lines: Vec<Line>) {
        let old = self.buffer.line(at);
        let (head, tail) = old.split_at(column.min(old.len()));
        let (head, tail) = (head.to_vec(), tail.to_vec());
        if let Some(first) = lines.first_mut() {
            first.splice(0..0, head);
        }
        if let Some(last) = lines.last_mut() {
            last.extend_from_slice(&tail);
        }
        self.buffer.replace(at..at + 1, lines);
    }

    fn cut(&mut self, start: Position, end: Position) {
        let mut joined = self.buffer.line(start.line)[..start.column].to_vec();
        let last = self.buffer.line(end.line);
        joined.extend_from_slice(&last[end.column.min(last.len())..]);
        self.buffer.replace(start.line..end.line + 1, vec![joined]);
    }

    fn copied(&self, start: Position, end: Position) -> Register {
        let mut lines = self.buffer.lines(start.line..end.line + 1).to_vec();
        if let Some(last) = lines.last_mut() {
            last.truncate(end.column);
        }
        if let Some(first) = lines.first_mut() {
            first.drain(..start.column.min(first.len()));
        }
        Register { lines, whole: false }
    }

    fn copied_lines(&self, range: Range<usize>) -> Register {
        Register {
            lines: self.buffer.lines(range).to_vec(),
            whole: true,
        }
    }

    fn shift(&mut self, range: Range<usize>, right: bool, times: usize) {
        let width = self.options.shift * times;
        for at in range {
            let line = self.buffer.line(at);
            let body = line
                .iter()
                .position(|b| !matches!(b, b' ' | b'\t'))
                .unwrap_or(line.len());
            if body == line.len() {
                continue;
            }
            let old = text::cell_of(line, body);
            let indent = match right {
                true => old + width,
                false => old.saturating_sub(width),
            };
            let mut shifted = vec![b'\t'; indent / text::TAB_STOP];
            shifted.resize(shifted.len() + indent % text::TAB_STOP, b' ');
            shifted.extend_from_slice(&line[body..]);
            self.buffer.set_line(at, shifted);
        }
    }

    fn join(&mut self, at: usize, count: usize, spaced: bool) {
        let end = (at + count).min(self.buffer.len());
        let mut joined = self.buffer.line(at).to_vec();
        let mut seam = joined.len();
        for next in self.buffer.lines(at + 1..end).to_vec() {
            seam = joined.len();
            if !spaced {
                joined.extend_from_slice(&next);
                continue;
            }
            let body = next.trim_ascii_start();
            if !body.is_empty() && !joined.is_empty() && !joined.ends_with(b" ") && !body.starts_with(b")") {
                joined.push(b' ');
            }
            joined.extend_from_slice(body);
        }
        self.buffer.replace(at..end, vec![joined]);
        self.cursor = Position { line: at, column: seam };
        self.settle();
    }

    fn pipe(&mut self, command: &str, input: Vec<u8>) -> Outcome<Vec<u8>> {
        use std::process::{Command, Stdio};
        let mut child = Command::new("/bin/sh")
            .args(["-c", command])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| describe(&e))?;
        let stdin = child.stdin.take();
        let writer = std::thread::spawn(move || {
            if let Some(mut stdin) = stdin {
                let _ = stdin.write_all(&input);
            }
        });
        let output = child.wait_with_output().map_err(|e| describe(&e))?;
        let _ = writer.join();
        match output.status.success() {
            true => Ok(output.stdout),
            false => Err(format!("{command}: {}", output.status).into()),
        }
    }

    fn filter(&mut self, range: Range<usize>, command: &str) -> Outcome<()> {
        let output = self.pipe(command, self.buffer.text(range.clone()))?;
        let lines = match output.is_empty() {
            true => Vec::new(),
            false => buffer::split(&output),
        };
        self.buffer.replace(range.clone(), lines);
        self.screen.forget();
        self.go_to_line(range.start);
        Ok(())
    }

    fn run_shell(&mut self, command: &str) -> Outcome<()> {
        self.screen.leave();
        let status = std::process::Command::new("/bin/sh").args(["-c", command]).status();
        if self.screen.is_live() {
            print!("[press any key]");
            let _ = std::io::stdout().flush();
        }
        self.screen.enter();
        if self.screen.is_live() {
            self.keys.next().ok_or(Stop::Finished)?;
        }
        match status {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(format!("{command}: {s}").into()),
            Err(e) => Err(describe(&e).into()),
        }
    }

    fn open(&mut self, path: &str) -> Outcome<()> {
        let (text, note) = match fs::read(path) {
            Ok(text) => {
                let note = match fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
                    true => " [read only]",
                    false => "",
                };
                (text, note)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => (Vec::new(), " [new file]"),
            Err(e) => return Err(format!("{path}: {}", describe(&e)).into()),
        };
        let size = text.len();
        self.buffer = Buffer::new(&text);
        self.changed_at = modified_at(path);
        self.path = Some(path.to_string());
        self.marks.clear();
        self.go_to_line(0);
        let lines = if self.buffer.is_vacant() { 0 } else { self.buffer.len() };
        self.message = format!("\"{path}\"{note} {lines} lines, {size} characters");
        Ok(())
    }

    fn write(&mut self, path: Option<&str>, range: Range<usize>, force: bool, append: bool) -> Outcome<()> {
        let own = self.path.clone();
        let target = path
            .map(str::to_string)
            .or_else(|| own.clone())
            .ok_or("no current file name")?;
        let is_own = own.as_deref() == Some(target.as_str());
        let whole = range == (0..self.buffer.len());
        let changed_at = modified_at(&target);
        if !force && !append && changed_at.is_some() {
            if !is_own {
                return Err(format!("{target}: the file exists, use w! to overwrite it").into());
            }
            if changed_at != self.changed_at {
                return Err(format!("{target}: the file was changed by somebody else, use w! to overwrite it").into());
            }
            if !whole {
                return Err("use w! to write only a part of the buffer".into());
            }
        }
        let text = match whole && self.buffer.is_vacant() {
            true => Vec::new(),
            false => self.buffer.text(range.clone()),
        };
        let mut options = OpenOptions::new();
        options.create(true).write(true).append(append).truncate(!append);
        options
            .open(&target)
            .and_then(|mut file| file.write_all(&text).and_then(|()| file.sync_all()))
            .map_err(|e| format!("{target}: {}", describe(&e)))?;
        if own.is_none() {
            self.path = Some(target.clone());
        }
        if is_own || own.is_none() {
            self.changed_at = modified_at(&target);
            self.buffer.modified &= !whole;
        }
        self.message = format!("\"{target}\" {} lines, {} characters", range.len(), text.len());
        Ok(())
    }

    fn quit(&mut self, force: bool) -> Outcome<()> {
        if !force && self.buffer.modified {
            return Err("the file was changed, use q! to quit without saving".into());
        }
        let left = self.files.len().saturating_sub(self.file + 1);
        if !force && left > 0 && !self.warned {
            self.warned = true;
            return Err(format!("{left} more files to edit, repeat to quit").into());
        }
        Err(Stop::Finished)
    }

    fn refuse(&mut self, text: String) {
        self.keys.stop_replay();
        self.failed = true;
        match self.screen.is_live() {
            true => self.message = text,
            false => eprintln!("vi: {text}"),
        }
    }

    fn visual_loop(&mut self) {
        loop {
            let before = self.cursor;
            let result = self.command(None, None);
            self.buffer.commit(before);
            match result {
                Ok(()) => {}
                Err(Stop::Finished) => return,
                Err(Stop::Refused(text)) => self.refuse(text),
            }
            if !self.visual {
                return self.script_loop();
            }
        }
    }

    fn script_loop(&mut self) {
        let prompts = hxposix::terminal::is_terminal(hxposix::fd::STDIN);
        loop {
            if prompts {
                print!(":");
                let _ = std::io::stdout().flush();
            }
            let Some(line) = read_script_line() else { return };
            let before = self.cursor;
            let result = self.ex(&line);
            self.buffer.commit(before);
            match result {
                Ok(()) => {}
                Err(Stop::Finished) => return,
                Err(Stop::Refused(text)) => self.refuse(text),
            }
        }
    }

    fn settings(&mut self) {
        let text = std::env::var("EXINIT").ok().or_else(|| {
            let home = std::env::var("HOME").ok()?;
            fs::read_to_string(format!("{home}/.exrc")).ok()
        });
        for line in text.iter().flat_map(|t| t.lines()) {
            if let Err(Stop::Refused(text)) = self.ex(line) {
                self.refuse(text);
            }
        }
    }
}

impl Register {
    fn append(&mut self, more: &Register) {
        let mut added = more.lines.iter().cloned();
        if !self.whole && !more.whole {
            let first = added.next().unwrap_or_default();
            self.lines
                .last_mut()
                .into_iter()
                .for_each(|l| l.extend_from_slice(&first));
        }
        self.lines.extend(added);
        self.whole |= more.whole;
    }
}

fn modified_at(path: &str) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn read_script_line() -> Option<String> {
    let line = hxposix::fd::read_line(hxposix::fd::STDIN).ok()??;
    Some(String::from_utf8_lossy(&line).into_owned())
}

pub fn vi(tool: &mut Tool, args: &[String]) -> Status {
    edit(tool, args, true)
}

pub fn ex(tool: &mut Tool, args: &[String]) -> Status {
    edit(tool, args, false)
}

fn edit(tool: &mut Tool, args: &[String], visual: bool) -> Status {
    let flags = match Flags::parse(args, "c:s") {
        Ok(flags) => flags,
        Err(e) => {
            tool.warn(e);
            return tool.usage("[-s] [-c command] [file ...]");
        }
    };
    let mut editor = Editor::new(flags.operands.clone(), visual);
    if !flags.has('s') {
        editor.settings();
    }
    if let Some(first) = flags.operands.first()
        && let Err(Stop::Refused(text)) = editor.open(first)
    {
        editor.refuse(text);
    }
    let mut finished = false;
    for command in flags.values('c') {
        match editor.ex(command) {
            Ok(()) => editor.buffer.commit(Position::default()),
            Err(Stop::Finished) => {
                finished = true;
                break;
            }
            Err(Stop::Refused(text)) => editor.refuse(text),
        }
    }
    match (finished, visual) {
        (true, _) => {}
        (false, true) => editor.visual_loop(),
        (false, false) => editor.script_loop(),
    }
    editor.screen.leave();
    Status::from(!editor.screen.is_live() && editor.failed)
}
