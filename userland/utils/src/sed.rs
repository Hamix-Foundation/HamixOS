use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, Write};
use std::rc::Rc;

use hxregex::{Options, Syntax};

use crate::util::{self, Status, Tool};

const LIST_WIDTH: usize = 70;

struct Pattern(hxregex::Regex);

impl Pattern {
    fn compile(source: &str, extended: bool, ignore_case: bool) -> Result<Self, String> {
        let source = source.replace("\\n", "\n");
        let syntax = Syntax {
            extended,
            ignore_case,
            ..Syntax::default()
        };
        hxregex::Regex::new(source.as_bytes(), syntax)
            .map(Self)
            .map_err(|e| format!("bad regular expression: {e:?}"))
    }

    fn groups(&self, text: &[u8], not_bol: bool) -> Option<Vec<Option<(usize, usize)>>> {
        let options = Options {
            not_bol,
            not_eol: false,
        };
        match self.0.find(text, options) {
            Ok(Some(groups)) => Some(groups.iter().map(|g| g.map(|m| (m.start, m.end))).collect()),
            _ => None,
        }
    }
}

enum Address {
    Line(u64),
    Last,
    Match(Option<usize>),
}

#[derive(Clone)]
enum Piece {
    Text(Vec<u8>),
    Whole,
    Group(usize),
}

enum Occurrence {
    All,
    Nth(usize),
}

enum Action {
    Block(usize),
    EndBlock,
    Substitute {
        pattern: Option<usize>,
        replacement: Vec<Piece>,
        occurrence: Occurrence,
        print: bool,
        write: Option<usize>,
    },
    Translate(Vec<(char, char)>),
    Delete,
    DeleteFirst,
    Print,
    PrintFirst,
    Next,
    AppendNext,
    Quit(i32),
    Append(String),
    Insert(String),
    Change(String),
    LineNumber,
    List,
    ReadFile(String),
    WriteFile(usize),
    Branch(Option<String>),
    Test(Option<String>),
    Label,
    Hold,
    HoldAppend,
    Get,
    GetAppend,
    Exchange,
}

struct Command {
    first: Option<Address>,
    last: Option<Address>,
    negated: bool,
    action: Action,
}

struct Script {
    commands: Vec<Command>,
    patterns: Vec<Pattern>,
    outputs: Vec<File>,
    labels: HashMap<String, usize>,
}

struct Parser<'a> {
    text: &'a [char],
    at: usize,
    extended: bool,
    script: Script,
    paths: HashMap<String, usize>,
    open_blocks: Vec<usize>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.text.get(self.at).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += 1;
        Some(c)
    }

    fn skip_blanks(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.at += 1;
        }
    }

    fn skip_separators(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | ';')) {
            self.at += 1;
        }
    }

    fn delimited(&mut self, delimiter: char, is_regex: bool) -> Result<String, String> {
        let mut out = String::new();
        loop {
            match self.bump() {
                None => return Err(format!("unterminated `{delimiter}`")),
                Some(c) if c == delimiter => return Ok(out),
                Some('\\') => match self.bump() {
                    Some(c) if c == delimiter => out.push(c),
                    Some('n') if !is_regex => out.push('\n'),
                    Some(c) => {
                        out.push('\\');
                        out.push(c);
                    }
                    None => return Err(String::from("unterminated escape")),
                },
                Some('\n') if is_regex => return Err(String::from("newline in a regular expression")),
                Some(c) => out.push(c),
            }
        }
    }

    fn pattern(&mut self, source: String, ignore_case: bool) -> Result<Option<usize>, String> {
        if source.is_empty() {
            return Ok(None);
        }
        let compiled = Pattern::compile(&source, self.extended, ignore_case)?;
        self.script.patterns.push(compiled);
        Ok(Some(self.script.patterns.len() - 1))
    }

    fn number(&mut self) -> u64 {
        let mut value = 0u64;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            value = value.saturating_mul(10).saturating_add(u64::from(d));
            self.at += 1;
        }
        value
    }

    fn address(&mut self) -> Result<Option<Address>, String> {
        match self.peek() {
            Some(c) if c.is_ascii_digit() => Ok(Some(Address::Line(self.number()))),
            Some('$') => {
                self.at += 1;
                Ok(Some(Address::Last))
            }
            Some('/') => {
                self.at += 1;
                let source = self.delimited('/', true)?;
                let ignore = self.take_if('I');
                Ok(Some(Address::Match(self.pattern(source, ignore)?)))
            }
            Some('\\') => {
                self.at += 1;
                let delimiter = self.bump().ok_or("missing delimiter")?;
                let source = self.delimited(delimiter, true)?;
                let ignore = self.take_if('I');
                Ok(Some(Address::Match(self.pattern(source, ignore)?)))
            }
            _ => Ok(None),
        }
    }

    fn take_if(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        if found {
            self.at += 1;
        }
        found
    }

    fn rest_of_line(&mut self) -> String {
        let mut out = String::new();
        while let Some(c) = self.peek().filter(|&c| c != '\n') {
            out.push(c);
            self.at += 1;
        }
        out
    }

    fn label(&mut self) -> Option<String> {
        self.skip_blanks();
        let mut out = String::new();
        while let Some(c) = self.peek().filter(|&c| c != '\n' && c != ';' && c != '}') {
            out.push(c);
            self.at += 1;
        }
        let trimmed = out.trim_end().to_string();
        (!trimmed.is_empty()).then_some(trimmed)
    }

    fn text_argument(&mut self) -> String {
        self.skip_blanks();
        if self.take_if('\\') {
            self.take_if('\n');
        }
        let mut out = String::new();
        while let Some(c) = self.bump() {
            match c {
                '\\' => match self.bump() {
                    Some(next) => out.push(next),
                    None => break,
                },
                '\n' => break,
                c => out.push(c),
            }
        }
        out
    }

    fn output_file(&mut self) -> Result<usize, String> {
        self.skip_blanks();
        let path = self.rest_of_line();
        if path.is_empty() {
            return Err(String::from("missing file name"));
        }
        if let Some(&index) = self.paths.get(&path) {
            return Ok(index);
        }
        let file = File::create(&path).map_err(|e| format!("{path}: {}", util::describe(&e)))?;
        self.script.outputs.push(file);
        let index = self.script.outputs.len() - 1;
        self.paths.insert(path, index);
        Ok(index)
    }

    fn replacement(&mut self, delimiter: char) -> Result<Vec<Piece>, String> {
        let mut pieces = Vec::new();
        let mut text = Vec::new();
        let flush = |text: &mut Vec<u8>, pieces: &mut Vec<Piece>| {
            if !text.is_empty() {
                pieces.push(Piece::Text(core::mem::take(text)));
            }
        };
        loop {
            match self.bump() {
                None => return Err(format!("unterminated `{delimiter}`")),
                Some(c) if c == delimiter => break,
                Some('&') => {
                    flush(&mut text, &mut pieces);
                    pieces.push(Piece::Whole);
                }
                Some('\\') => match self.bump() {
                    Some(d) if d.is_ascii_digit() => {
                        flush(&mut text, &mut pieces);
                        pieces.push(Piece::Group(d as usize - '0' as usize));
                    }
                    Some('n') => text.push(b'\n'),
                    Some(c) => {
                        let mut buf = [0; 4];
                        text.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                    }
                    None => return Err(String::from("unterminated escape")),
                },
                Some(c) => {
                    let mut buf = [0; 4];
                    text.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            }
        }
        flush(&mut text, &mut pieces);
        Ok(pieces)
    }

    fn substitute(&mut self) -> Result<Action, String> {
        let delimiter = self
            .bump()
            .filter(|&c| c != '\n' && c != '\\')
            .ok_or("bad substitute delimiter")?;
        let source = self.delimited(delimiter, true)?;
        let replacement = self.replacement(delimiter)?;
        let mut occurrence = Occurrence::Nth(1);
        let mut print = false;
        let mut ignore_case = false;
        let mut write = None;
        loop {
            match self.peek() {
                Some('g') => occurrence = Occurrence::All,
                Some('p') => print = true,
                Some('i' | 'I') => ignore_case = true,
                Some(c) if c.is_ascii_digit() => {
                    let n = self.number();
                    occurrence = Occurrence::Nth(usize::try_from(n).ok().filter(|&n| n > 0).ok_or("bad occurrence")?);
                    continue;
                }
                Some('w') => {
                    self.at += 1;
                    write = Some(self.output_file()?);
                    break;
                }
                _ => break,
            }
            self.at += 1;
        }
        Ok(Action::Substitute {
            pattern: self.pattern(source, ignore_case)?,
            replacement,
            occurrence,
            print,
            write,
        })
    }

    fn translate(&mut self) -> Result<Action, String> {
        let delimiter = self.bump().ok_or("bad y delimiter")?;
        let from: Vec<char> = self.delimited(delimiter, false)?.chars().collect();
        let to: Vec<char> = self.delimited(delimiter, false)?.chars().collect();
        if from.len() != to.len() {
            return Err(String::from("y strings differ in length"));
        }
        Ok(Action::Translate(from.into_iter().zip(to).collect()))
    }

    fn action(&mut self, name: char) -> Result<Action, String> {
        Ok(match name {
            '{' => {
                self.open_blocks.push(self.script.commands.len());
                Action::Block(0)
            }
            's' => self.substitute()?,
            'y' => self.translate()?,
            'd' => Action::Delete,
            'D' => Action::DeleteFirst,
            'p' => Action::Print,
            'P' => Action::PrintFirst,
            'n' => Action::Next,
            'N' => Action::AppendNext,
            'q' => {
                self.skip_blanks();
                Action::Quit(i32::try_from(self.number()).unwrap_or(0))
            }
            'a' => Action::Append(self.text_argument()),
            'i' => Action::Insert(self.text_argument()),
            'c' => Action::Change(self.text_argument()),
            '=' => Action::LineNumber,
            'l' => Action::List,
            'r' => {
                self.skip_blanks();
                Action::ReadFile(self.rest_of_line())
            }
            'w' => Action::WriteFile(self.output_file()?),
            'b' => Action::Branch(self.label()),
            't' => Action::Test(self.label()),
            ':' => {
                let name = self.label().ok_or("missing label")?;
                self.script.labels.insert(name, self.script.commands.len());
                Action::Label
            }
            'h' => Action::Hold,
            'H' => Action::HoldAppend,
            'g' => Action::Get,
            'G' => Action::GetAppend,
            'x' => Action::Exchange,
            other => return Err(format!("unknown command: `{other}`")),
        })
    }

    fn parse(mut self) -> Result<Script, String> {
        loop {
            self.skip_separators();
            let Some(c) = self.peek() else { break };
            if c == '#' {
                self.rest_of_line();
                continue;
            }
            if c == '}' {
                self.at += 1;
                let open = self.open_blocks.pop().ok_or("unexpected `}`")?;
                let end = self.script.commands.len();
                self.script.commands[open].action = Action::Block(end);
                self.push(None, None, false, Action::EndBlock);
                continue;
            }
            let first = self.address()?;
            let last = match (first.is_some(), self.take_if(',')) {
                (true, true) => Some(self.address()?.ok_or("missing second address")?),
                _ => None,
            };
            self.skip_blanks();
            let negated = self.take_if('!');
            self.skip_blanks();
            let name = self.bump().ok_or("missing command")?;
            let action = self.action(name)?;
            self.push(first, last, negated, action);
        }
        if !self.open_blocks.is_empty() {
            return Err(String::from("unmatched `{`"));
        }
        for command in &self.script.commands {
            if let Action::Branch(Some(l)) | Action::Test(Some(l)) = &command.action
                && !self.script.labels.contains_key(l)
            {
                return Err(format!("undefined label: {l}"));
            }
        }
        Ok(self.script)
    }

    fn push(&mut self, first: Option<Address>, last: Option<Address>, negated: bool, action: Action) {
        self.script.commands.push(Command {
            first,
            last,
            negated,
            action,
        });
    }
}

struct Input {
    files: Vec<String>,
    current: Option<Box<dyn BufRead>>,
    lookahead: Option<Vec<u8>>,
    line: u64,
}

impl Input {
    fn raw_line(&mut self, tool: &mut Tool) -> Option<Vec<u8>> {
        loop {
            if self.current.is_none() {
                if self.files.is_empty() {
                    return None;
                }
                let path = self.files.remove(0);
                match util::open_input(&path) {
                    Ok(r) => self.current = Some(r),
                    Err(e) => {
                        tool.fail(&path, &e);
                        continue;
                    }
                }
            }
            let reader = self.current.as_mut()?;
            let mut buf = Vec::new();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => self.current = None,
                Ok(_) => {
                    if buf.last() == Some(&b'\n') {
                        buf.pop();
                    }
                    return Some(buf);
                }
            }
        }
    }

    fn next(&mut self, tool: &mut Tool) -> Option<Vec<u8>> {
        let line = match self.lookahead.take() {
            Some(l) => l,
            None => self.raw_line(tool)?,
        };
        self.lookahead = self.raw_line(tool);
        self.line += 1;
        Some(line)
    }

    fn at_end(&self) -> bool {
        self.lookahead.is_none()
    }
}

struct Program {
    commands: Vec<Command>,
    patterns: Vec<Pattern>,
    labels: HashMap<String, usize>,
}

struct Machine<'a> {
    program: Rc<Program>,
    outputs: Vec<File>,
    active: Vec<bool>,
    quiet: bool,
    input: Input,
    out: &'a mut dyn Write,
    hold: Vec<u8>,
    appended: Vec<Vec<u8>>,
    last_pattern: Option<usize>,
    substituted: bool,
}

enum Flow {
    Next,
    EndCycle { print: bool },
    Restart,
    Quit(i32),
}

impl Machine<'_> {
    fn regex(&mut self, index: Option<usize>) -> Option<usize> {
        if let Some(i) = index {
            self.last_pattern = Some(i);
        }
        index.or(self.last_pattern)
    }

    fn matches_address(&mut self, address: &Address, space: &[u8]) -> bool {
        match address {
            Address::Line(n) => self.input.line == *n,
            Address::Last => self.input.at_end(),
            Address::Match(index) => self
                .regex(*index)
                .is_some_and(|i| self.program.patterns[i].groups(space, false).is_some()),
        }
    }

    fn selected(&mut self, program: &Program, index: usize, space: &[u8]) -> bool {
        let command = &program.commands[index];
        let hit = match (&command.first, &command.last) {
            (None, _) => true,
            (Some(first), None) => self.matches_address(first, space),
            (Some(first), Some(last)) => self.in_range(index, first, last, space),
        };
        hit != command.negated
    }

    fn in_range(&mut self, index: usize, first: &Address, last: &Address, space: &[u8]) -> bool {
        let line = self.input.line;
        if self.active[index] {
            let ends = match last {
                Address::Line(n) => line >= *n,
                other => self.matches_address(other, space),
            };
            self.active[index] = !ends;
            return true;
        }
        if !self.matches_address(first, space) {
            return false;
        }
        self.active[index] = match last {
            Address::Line(n) => *n > line,
            _ => true,
        };
        true
    }

    fn emit(&mut self, bytes: &[u8]) {
        let _ = self.out.write_all(bytes);
        let _ = self.out.write_all(b"\n");
    }

    fn flush_appended(&mut self) {
        for text in core::mem::take(&mut self.appended) {
            let _ = self.out.write_all(&text);
        }
    }

    fn substitute(
        &mut self,
        space: &mut Vec<u8>,
        pattern: Option<usize>,
        replacement: &[Piece],
        occurrence: &Occurrence,
    ) -> Result<bool, String> {
        let index = self.regex(pattern).ok_or("no previous regular expression")?;
        let regex = &self.program.patterns[index];
        let mut result = Vec::with_capacity(space.len());
        let mut at = 0;
        let mut count = 0;
        let mut replaced = false;
        while at <= space.len() {
            let Some(groups) = regex.groups(&space[at..], at > 0) else {
                break;
            };
            let Some((start, end)) = groups[0] else { break };
            let (start, end) = (at + start, at + end);
            count += 1;
            let wanted = match occurrence {
                Occurrence::All => true,
                Occurrence::Nth(n) => count == *n,
            };
            result.extend_from_slice(&space[at..start]);
            if wanted {
                replaced = true;
                for piece in replacement {
                    match piece {
                        Piece::Text(t) => result.extend_from_slice(t),
                        Piece::Whole => result.extend_from_slice(&space[start..end]),
                        Piece::Group(g) => {
                            if let Some(Some((s, e))) = groups.get(*g) {
                                result.extend_from_slice(&space[at + s..at + e]);
                            }
                        }
                    }
                }
            } else {
                result.extend_from_slice(&space[start..end]);
            }
            let done = matches!(occurrence, Occurrence::Nth(n) if count >= *n);
            at = match end == start {
                true => {
                    if let Some(&b) = space.get(end) {
                        result.push(b);
                    }
                    end + 1
                }
                false => end,
            };
            if done {
                break;
            }
        }
        if !replaced {
            return Ok(false);
        }
        if at < space.len() {
            result.extend_from_slice(&space[at..]);
        }
        *space = result;
        Ok(true)
    }

    fn list(&mut self, space: &[u8]) {
        let mut line = String::new();
        for &b in space {
            let piece = match b {
                b'\\' => String::from("\\\\"),
                0x07 => String::from("\\a"),
                0x08 => String::from("\\b"),
                0x0c => String::from("\\f"),
                b'\n' => String::from("\\n"),
                b'\r' => String::from("\\r"),
                b'\t' => String::from("\\t"),
                0x0b => String::from("\\v"),
                0x20..=0x7e => (b as char).to_string(),
                other => format!("\\{other:03o}"),
            };
            if line.len() + piece.len() > LIST_WIDTH - 1 {
                let _ = writeln!(self.out, "{line}\\");
                line.clear();
            }
            line.push_str(&piece);
        }
        let _ = writeln!(self.out, "{line}$");
    }

    fn target(program: &Program, label: &Option<String>) -> usize {
        match label {
            Some(l) => program.labels[l],
            None => program.commands.len(),
        }
    }

    fn run_cycle(&mut self, tool: &mut Tool, space: &mut Vec<u8>) -> Result<Flow, String> {
        let program = Rc::clone(&self.program);
        let mut pc = 0;
        while pc < program.commands.len() {
            if !self.selected(&program, pc, space) {
                pc = match program.commands[pc].action {
                    Action::Block(end) => end + 1,
                    _ => pc + 1,
                };
                continue;
            }
            pc += 1;
            match self.perform(tool, &program, &program.commands[pc - 1].action, space, &mut pc)? {
                Flow::Next => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::EndCycle { print: true })
    }

    fn perform(
        &mut self,
        tool: &mut Tool,
        program: &Program,
        action: &Action,
        space: &mut Vec<u8>,
        pc: &mut usize,
    ) -> Result<Flow, String> {
        match action {
            Action::Block(_) | Action::EndBlock | Action::Label => {}
            Action::Substitute {
                pattern,
                replacement,
                occurrence,
                print,
                write,
            } => {
                if self.substitute(space, *pattern, replacement, occurrence)? {
                    self.substituted = true;
                    if *print {
                        self.emit(space);
                    }
                    if let Some(w) = write {
                        let _ = self.outputs[*w].write_all(space);
                        let _ = self.outputs[*w].write_all(b"\n");
                    }
                }
            }
            Action::Translate(pairs) => {
                let text = String::from_utf8_lossy(space).into_owned();
                let mapped: String = text
                    .chars()
                    .map(|c| pairs.iter().find(|(from, _)| *from == c).map_or(c, |(_, to)| *to))
                    .collect();
                *space = mapped.into_bytes();
            }
            Action::Delete => return Ok(Flow::EndCycle { print: false }),
            Action::DeleteFirst => match space.iter().position(|&b| b == b'\n') {
                Some(at) => {
                    space.drain(..=at);
                    return Ok(Flow::Restart);
                }
                None => return Ok(Flow::EndCycle { print: false }),
            },
            Action::Print => self.emit(space),
            Action::PrintFirst => {
                let end = space.iter().position(|&b| b == b'\n').unwrap_or(space.len());
                self.emit(&space[..end]);
            }
            Action::Next => {
                if !self.quiet {
                    self.emit(space);
                }
                self.flush_appended();
                match self.input.next(tool) {
                    Some(line) => *space = line,
                    None => return Ok(Flow::Quit(0)),
                }
            }
            Action::AppendNext => match self.input.next(tool) {
                Some(line) => {
                    space.push(b'\n');
                    space.extend_from_slice(&line);
                }
                None => return Ok(Flow::EndCycle { print: true }),
            },
            Action::Quit(code) => {
                if !self.quiet {
                    self.emit(space);
                }
                return Ok(Flow::Quit(*code));
            }
            Action::Append(text) => self.appended.push(format!("{text}\n").into_bytes()),
            Action::Insert(text) => {
                let _ = writeln!(self.out, "{text}");
            }
            Action::Change(text) => {
                let index = *pc - 1;
                let in_range = program.commands[index].last.is_some() && self.active[index];
                if !in_range {
                    let _ = writeln!(self.out, "{text}");
                }
                return Ok(Flow::EndCycle { print: false });
            }
            Action::LineNumber => {
                let _ = writeln!(self.out, "{}", self.input.line);
            }
            Action::List => self.list(space),
            Action::ReadFile(path) => {
                if let Ok(data) = std::fs::read(path) {
                    let mut data = data;
                    if !data.is_empty() && data.last() != Some(&b'\n') {
                        data.push(b'\n');
                    }
                    self.appended.push(data);
                }
            }
            Action::WriteFile(w) => {
                let _ = self.outputs[*w].write_all(space);
                let _ = self.outputs[*w].write_all(b"\n");
            }
            Action::Branch(label) => *pc = Self::target(program, label),
            Action::Test(label) => {
                if core::mem::take(&mut self.substituted) {
                    *pc = Self::target(program, label);
                }
            }
            Action::Hold => self.hold = space.clone(),
            Action::HoldAppend => {
                self.hold.push(b'\n');
                self.hold.extend_from_slice(space);
            }
            Action::Get => *space = self.hold.clone(),
            Action::GetAppend => {
                space.push(b'\n');
                space.extend_from_slice(&self.hold);
            }
            Action::Exchange => core::mem::swap(space, &mut self.hold),
        }
        Ok(Flow::Next)
    }

    fn run(&mut self, tool: &mut Tool) -> Result<i32, String> {
        let mut carried: Option<Vec<u8>> = None;
        loop {
            let mut space = match carried.take() {
                Some(rest) => rest,
                None => match self.input.next(tool) {
                    Some(line) => line,
                    None => return Ok(0),
                },
            };
            self.substituted = false;
            match self.run_cycle(tool, &mut space)? {
                Flow::EndCycle { print } => {
                    if print && !self.quiet {
                        self.emit(&space);
                    }
                    self.flush_appended();
                }
                Flow::Next => {
                    if !self.quiet {
                        self.emit(&space);
                    }
                    self.flush_appended();
                }
                Flow::Restart => {
                    self.flush_appended();
                    carried = Some(space);
                }
                Flow::Quit(code) => {
                    self.flush_appended();
                    return Ok(code);
                }
            }
        }
    }
}

fn compile(source: &str, extended: bool) -> Result<(Program, Vec<File>), String> {
    let text: Vec<char> = source.chars().collect();
    let parser = Parser {
        text: &text,
        at: 0,
        extended,
        script: Script {
            commands: Vec::new(),
            patterns: Vec::new(),
            outputs: Vec::new(),
            labels: HashMap::new(),
        },
        paths: HashMap::new(),
        open_blocks: Vec::new(),
    };
    let script = parser.parse()?;
    let program = Program {
        commands: script.commands,
        patterns: script.patterns,
        labels: script.labels,
    };
    Ok((program, script.outputs))
}

struct Request {
    script: String,
    quiet: bool,
    extended: bool,
    in_place: Option<String>,
    files: Vec<String>,
}

fn request(args: &[String]) -> Result<Request, String> {
    let mut pieces: Vec<String> = Vec::new();
    let mut quiet = false;
    let mut extended = false;
    let mut in_place = None;
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        if arg == "--" {
            i += 1;
            break;
        }
        if !arg.starts_with('-') || arg == "-" {
            break;
        }
        i += 1;
        if let Some(suffix) = arg.strip_prefix("-i") {
            in_place = Some(suffix.to_string());
            continue;
        }
        let mut letters = arg[1..].chars();
        while let Some(c) = letters.next() {
            match c {
                'n' => quiet = true,
                'E' | 'r' => extended = true,
                'e' | 'f' => {
                    let rest: String = letters.by_ref().collect();
                    let value = match rest.is_empty() {
                        false => rest,
                        true => {
                            let v = args
                                .get(i)
                                .cloned()
                                .ok_or_else(|| format!("option requires an argument -- {c}"))?;
                            i += 1;
                            v
                        }
                    };
                    let piece = match c {
                        'e' => value,
                        _ => std::fs::read_to_string(&value).map_err(|e| format!("{value}: {}", util::describe(&e)))?,
                    };
                    pieces.push(piece.trim_end_matches('\n').to_string());
                }
                other => return Err(format!("illegal option -- {other}")),
            }
        }
    }
    let mut rest = args[i..].to_vec();
    if pieces.is_empty() {
        if rest.is_empty() {
            return Err(String::from("missing script"));
        }
        pieces.push(rest.remove(0));
    }
    Ok(Request {
        script: pieces.join("\n"),
        quiet,
        extended,
        in_place,
        files: rest,
    })
}

fn execute(tool: &mut Tool, request: &Request, files: Vec<String>, out: &mut dyn Write) -> Result<i32, String> {
    let (program, outputs) = compile(&request.script, request.extended)?;
    let count = program.commands.len();
    let mut machine = Machine {
        program: Rc::new(program),
        outputs,
        active: vec![false; count],
        quiet: request.quiet,
        input: Input {
            files,
            current: None,
            lookahead: None,
            line: 0,
        },
        out,
        hold: Vec::new(),
        appended: Vec::new(),
        last_pattern: None,
        substituted: false,
    };
    let code = machine.run(tool)?;
    let _ = machine.out.flush();
    Ok(code)
}

fn edit_in_place(tool: &mut Tool, request: &Request, suffix: &str) -> Status {
    let mut status = 0;
    for path in &request.files {
        let mut edited = Vec::new();
        match execute(tool, request, vec![path.clone()], &mut edited) {
            Ok(_) => {}
            Err(e) => {
                tool.warn(e);
                return 1;
            }
        }
        if !suffix.is_empty()
            && let Err(e) = std::fs::copy(path, format!("{path}{suffix}"))
        {
            tool.fail(path, &e);
            status = 1;
            continue;
        }
        if let Err(e) = std::fs::write(path, &edited) {
            tool.fail(path, &e);
            status = 1;
        }
    }
    status
}

pub fn sed(tool: &mut Tool, args: &[String]) -> Status {
    let request = match request(args) {
        Ok(r) => r,
        Err(e) => {
            tool.warn(e);
            return tool.usage("[-nE] [-i[suffix]] script [file ...] | [-nE] [-e script] ... [-f file] ... [file ...]");
        }
    };
    if let Some(suffix) = &request.in_place {
        if request.files.is_empty() {
            tool.warn("-i needs at least one file");
            return 1;
        }
        return edit_in_place(tool, &request, &suffix.clone());
    }
    let files = match request.files.is_empty() {
        true => vec![String::from("-")],
        false => request.files.clone(),
    };
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    match execute(tool, &request, files, &mut out) {
        Ok(code) => code,
        Err(e) => {
            tool.warn(e);
            1
        }
    }
}
