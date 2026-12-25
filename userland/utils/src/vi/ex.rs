use std::iter::Peekable;
use std::ops::Range;
use std::str::Chars;

use super::buffer::{Line, Position, split};
use super::{Editor, Outcome, Stop, Substitution, read_script_line, text};

const COMMANDS: [(&str, usize); 35] = [
    ("append", 1),
    ("change", 1),
    ("copy", 2),
    ("delete", 1),
    ("edit", 1),
    ("ex", 2),
    ("file", 1),
    ("global", 1),
    ("insert", 1),
    ("join", 1),
    ("k", 1),
    ("list", 1),
    ("mark", 2),
    ("move", 1),
    ("next", 1),
    ("number", 2),
    ("previous", 4),
    ("print", 1),
    ("put", 2),
    ("quit", 1),
    ("read", 1),
    ("redo", 3),
    ("rewind", 3),
    ("set", 2),
    ("source", 2),
    ("substitute", 1),
    ("t", 1),
    ("undo", 1),
    ("v", 1),
    ("visual", 2),
    ("wq", 2),
    ("write", 1),
    ("xit", 1),
    ("yank", 1),
    ("z", 1),
];

const WINDOW: usize = 10;

struct Parser<'a> {
    rest: Peekable<Chars<'a>>,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            rest: text.chars().peekable(),
        }
    }

    fn blanks(&mut self) {
        while self.rest.next_if(|c| c.is_whitespace()).is_some() {}
    }

    fn eat(&mut self, wanted: char) -> bool {
        self.rest.next_if_eq(&wanted).is_some()
    }

    fn number(&mut self) -> Option<usize> {
        let mut number: Option<usize> = None;
        while let Some(c) = self.rest.next_if(char::is_ascii_digit) {
            let digit = c as usize - '0' as usize;
            number = Some(number.unwrap_or(0).saturating_mul(10).saturating_add(digit));
        }
        number
    }

    fn delimited(&mut self, delimiter: char) -> String {
        let mut out = String::new();
        while let Some(c) = self.rest.next() {
            match c {
                c if c == delimiter => break,
                '\\' => match self.rest.next() {
                    Some(d) if d == delimiter => out.push(d),
                    Some(other) => out.extend(['\\', other]),
                    None => out.push('\\'),
                },
                c => out.push(c),
            }
        }
        out
    }

    fn name(&mut self) -> String {
        let mut name = String::new();
        while let Some(c) = self.rest.next_if(char::is_ascii_alphabetic) {
            name.push(c);
            if name == "k" {
                break;
            }
        }
        if name.is_empty()
            && let Some(c) = self.rest.next_if(|c| "=!<>&#".contains(*c))
        {
            name.push(c);
        }
        name
    }

    fn remainder(&mut self) -> String {
        let text: String = self.rest.by_ref().collect();
        text.trim().to_string()
    }
}

struct Addresses {
    given: usize,
    first: usize,
    last: usize,
}

impl Addresses {
    fn lines(&self) -> Outcome<Range<usize>> {
        match self.first {
            0 => Err("line 0 is not a line of the file".into()),
            first => Ok(first - 1..self.last),
        }
    }

    const fn or(self, first: usize, last: usize) -> Self {
        match self.given {
            0 => Self { given: 2, first, last },
            _ => self,
        }
    }
}

impl Editor {
    fn address(&self, p: &mut Parser, current: usize) -> Outcome<Option<usize>> {
        p.blanks();
        let last = self.buffer.len();
        let base = match p.rest.peek().copied() {
            Some('.') => {
                p.rest.next();
                Some(current)
            }
            Some('$') => {
                p.rest.next();
                Some(last)
            }
            Some('\'') => {
                p.rest.next();
                let name = p.rest.next().ok_or("a mark needs a name")?;
                Some(self.marks.get(&name).ok_or("the mark is not set")?.line + 1)
            }
            Some(c @ ('/' | '?')) => {
                p.rest.next();
                let source = p.delimited(c);
                let pattern = match source.is_empty() {
                    true => self.current_pattern()?,
                    false => self.compile(&source)?,
                };
                let line = current.max(1) - 1;
                let column = if c == '/' { self.buffer.line(line).len() } else { 0 };
                let found = pattern
                    .search(
                        &self.buffer,
                        Position { line, column },
                        c == '/',
                        self.options.wrap_search,
                    )
                    .ok_or("the pattern was not found")?;
                Some(found.line + 1)
            }
            Some(c) if c.is_ascii_digit() => p.number(),
            _ => None,
        };
        let mut line = base;
        loop {
            p.blanks();
            let up = match p.rest.peek() {
                Some('+') => false,
                Some('-') => true,
                _ => return Ok(line),
            };
            p.rest.next();
            let by = p.number().unwrap_or(1);
            let from = line.unwrap_or(current);
            line = Some(match up {
                true => from
                    .checked_sub(by)
                    .ok_or("the address is before the start of the file")?,
                false => from.saturating_add(by),
            });
        }
    }

    fn addresses(&self, p: &mut Parser) -> Outcome<Addresses> {
        let mut current = self.cursor.line + 1;
        p.blanks();
        if p.eat('%') {
            return Ok(Addresses {
                given: 2,
                first: 1,
                last: self.buffer.len(),
            });
        }
        let mut found: Vec<usize> = Vec::new();
        loop {
            let one = self.address(p, current)?;
            p.blanks();
            let separator = p.rest.next_if(|c| matches!(c, ',' | ';'));
            match (one, separator) {
                (None, None) if found.is_empty() => break,
                (one, _) => found.push(one.unwrap_or(current)),
            }
            match separator {
                Some(';') => current = found.last().copied().unwrap_or(current),
                Some(_) => {}
                None => break,
            }
        }
        let last = found.last().copied().unwrap_or(current);
        let first = found.iter().rev().nth(1).copied().unwrap_or(last);
        if last > self.buffer.len() {
            return Err("there are fewer lines in the file".into());
        }
        if first > last {
            return Err("the first address is after the second".into());
        }
        Ok(Addresses {
            given: found.len().min(2),
            first,
            last,
        })
    }

    pub fn ex(&mut self, line: &str) -> Outcome<()> {
        let line = line.trim_start_matches(|c: char| c == ':' || c.is_whitespace());
        if line.starts_with('"') {
            return Ok(());
        }
        let mut p = Parser::new(line);
        let addresses = self.addresses(&mut p)?;
        p.blanks();
        let name = p.name();
        if name.is_empty() {
            if p.rest.peek().is_some() {
                return Err(format!("{line}: not an editor command").into());
            }
            return self.bare_address(&addresses, line.is_empty());
        }
        let name = match name.len() {
            1 if !name.chars().all(char::is_alphanumeric) => name.as_str(),
            _ => COMMANDS
                .iter()
                .find(|(full, shortest)| name.len() >= *shortest && full.starts_with(&name))
                .map(|(full, _)| *full)
                .ok_or_else(|| Stop::Refused(format!("{name}: not an editor command")))?,
        };
        let rest = p.rest.clone().collect::<String>();
        if let Some((command, next)) = separate(name, &rest) {
            self.run(name, addresses, &mut Parser::new(command))?;
            return self.ex(next);
        }
        self.run(name, addresses, &mut p)
    }

    fn bare_address(&mut self, addresses: &Addresses, empty: bool) -> Outcome<()> {
        if empty && self.screen.is_live() {
            return Ok(());
        }
        let line = match empty {
            true => self.cursor.line + 2,
            false => addresses.last,
        };
        if line > self.buffer.len() {
            return Err("that is the end of the file".into());
        }
        self.go_to_line(line.max(1) - 1);
        match self.screen.is_live() {
            true => Ok(()),
            false => self.print(self.cursor.line..self.cursor.line + 1, "print"),
        }
    }

    fn run(&mut self, name: &str, at: Addresses, p: &mut Parser) -> Outcome<()> {
        let force = !matches!(name, "!" | "global" | "&") && p.eat('!');
        match name {
            "append" => self.type_lines(at.last..at.last),
            "insert" => {
                let before = at.last.max(1) - 1;
                self.type_lines(before..before)
            }
            "change" => self.type_lines(at.lines()?),
            "copy" | "t" => {
                let lines = self.buffer.lines(at.lines()?).to_vec();
                let to = self.destination(p)?;
                self.buffer.insert(to, lines.clone());
                self.go_to_line(to + lines.len() - 1);
                Ok(())
            }
            "delete" => {
                let (register, range) = self.register_and_count(p, at.lines()?)?;
                let taken = self.copied_lines(range.clone());
                self.store(register, taken);
                self.buffer.replace(range.clone(), Vec::new());
                self.go_to_line(range.start);
                Ok(())
            }
            "edit" | "ex" => self.edit_file(&p.remainder(), force),
            "file" => self.report_file(p.remainder()),
            "global" | "v" => {
                let everything = at.or(1, self.buffer.len());
                self.global(everything.lines()?, p, name == "global" && !force)
            }
            "join" => {
                let range = match at.given {
                    2 => at.lines()?,
                    _ => at.lines()?.start..at.last + 1,
                };
                self.join(range.start, range.len().max(2), !force);
                Ok(())
            }
            "k" | "mark" => {
                p.blanks();
                let name = p.rest.next().ok_or("a mark needs a name")?;
                let line = at.lines()?.end - 1;
                self.marks.insert(name, Position { line, column: 0 });
                Ok(())
            }
            "list" | "number" | "#" | "print" => {
                let (_, range) = self.register_and_count(p, at.lines()?)?;
                self.go_to_line(range.end - 1);
                self.print(range, name)
            }
            "move" => self.move_lines(at.lines()?, p),
            "next" => self.next_file(self.file + 1, force),
            "previous" => {
                let file = self.file.checked_sub(1).ok_or("this is the first file")?;
                self.next_file(file, force)
            }
            "rewind" => self.next_file(0, force),
            "put" => {
                p.blanks();
                let mut register = self.register(p.rest.next())?;
                register.whole = true;
                self.buffer.insert(at.last, register.lines.clone());
                self.go_to_line(at.last + register.lines.len() - 1);
                Ok(())
            }
            "quit" => self.quit(force),
            "read" => self.read(at.last, p),
            "redo" => self.history(false),
            "undo" => self.history(true),
            "set" => self.set(&p.remainder()),
            "source" => {
                let path = p.remainder();
                let commands = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
                commands.lines().try_for_each(|line| self.ex(line))
            }
            "substitute" | "&" => self.substitute(at.lines()?, p, name == "&"),
            "visual" => {
                self.visual = true;
                Ok(())
            }
            "wq" => {
                self.write_command(at, p, force)?;
                self.quit(force)
            }
            "xit" => {
                if self.buffer.modified || p.rest.peek().is_some() {
                    self.write_command(at, p, force)?;
                }
                self.quit(force)
            }
            "write" => self.write_command(at, p, force),
            "yank" => {
                let (register, range) = self.register_and_count(p, at.lines()?)?;
                let taken = self.copied_lines(range);
                self.store(register, taken);
                Ok(())
            }
            "z" => {
                let start = at.lines()?.end - 1;
                let end = (start + p.number().unwrap_or(WINDOW)).min(self.buffer.len());
                self.go_to_line(end - 1);
                self.print(start..end, "print")
            }
            "=" => {
                let line = at.or(1, self.buffer.len()).last;
                self.show(&[line.to_string()])
            }
            "<" | ">" => {
                let mut times = 1;
                while p.rest.next_if(|c| name.starts_with(*c)).is_some() {
                    times += 1;
                }
                let (_, range) = self.register_and_count(p, at.lines()?)?;
                self.shift(range.clone(), name == ">", times);
                self.go_to_line(range.end - 1);
                Ok(())
            }
            "!" => {
                let command = p.remainder();
                match at.given {
                    0 => self.run_shell(&command),
                    _ => self.filter(at.lines()?, &command),
                }
            }
            _ => Err(format!("{name}: not an editor command").into()),
        }
    }

    fn register_and_count(&self, p: &mut Parser, range: Range<usize>) -> Outcome<(Option<char>, Range<usize>)> {
        p.blanks();
        let register = p.rest.next_if(char::is_ascii_alphabetic);
        p.blanks();
        let range = match p.number() {
            Some(0) => return Err("the count must not be zero".into()),
            Some(count) => range.end - 1..(range.end - 1).saturating_add(count).min(self.buffer.len()),
            None => range,
        };
        p.blanks();
        match p.rest.peek() {
            None => Ok((register, range)),
            Some(_) => Err("extra characters after the command".into()),
        }
    }

    fn type_lines(&mut self, range: Range<usize>) -> Outcome<()> {
        if self.screen.is_live() {
            return Err("this command works only in ex".into());
        }
        let mut typed: Vec<Line> = Vec::new();
        while let Some(line) = read_script_line().filter(|l| l != ".") {
            typed.push(line.into_bytes());
        }
        let blank = self.buffer.is_vacant();
        let range = if blank { 0..1 } else { range };
        if typed.is_empty() && range.is_empty() || blank && typed.is_empty() {
            return Ok(());
        }
        let end = range.start + typed.len();
        self.buffer.replace(range, typed);
        self.go_to_line(end.max(1) - 1);
        Ok(())
    }

    fn destination(&self, p: &mut Parser) -> Outcome<usize> {
        let to = self
            .address(p, self.cursor.line + 1)?
            .ok_or("a destination line is needed")?;
        match to <= self.buffer.len() {
            true => Ok(to),
            false => Err("there are fewer lines in the file".into()),
        }
    }

    fn move_lines(&mut self, range: Range<usize>, p: &mut Parser) -> Outcome<()> {
        let to = self.destination(p)?;
        if to > range.start && to < range.end {
            return Err("cannot move lines into themselves".into());
        }
        let lines = self.buffer.lines(range.clone()).to_vec();
        let count = lines.len();
        if to >= range.end {
            self.buffer.insert(to, lines);
            self.buffer.replace(range, Vec::new());
            self.go_to_line(to - 1);
        } else {
            self.buffer.replace(range, Vec::new());
            self.buffer.insert(to, lines);
            self.go_to_line(to + count - 1);
        }
        Ok(())
    }

    fn print(&mut self, range: Range<usize>, how: &str) -> Outcome<()> {
        let shown: Vec<String> = range
            .map(|at| {
                let line = self.buffer.line(at);
                match how {
                    "list" => {
                        let visible = line.iter().map(|&b| match b {
                            b'\t' => String::from("^I"),
                            b => text::cells(&[b]).concat(),
                        });
                        format!("{}$", visible.collect::<String>())
                    }
                    "number" | "#" => format!("{:>6}  {}", at + 1, String::from_utf8_lossy(line)),
                    _ => String::from_utf8_lossy(line).into_owned(),
                }
            })
            .collect();
        self.show(&shown)
    }

    fn edit_file(&mut self, path: &str, force: bool) -> Outcome<()> {
        if self.buffer.modified && !force {
            return Err("the file was changed, use e! to discard the changes".into());
        }
        let path = match path {
            "" => self.path.clone().ok_or("no current file name")?,
            path => path.to_string(),
        };
        self.open(&path)
    }

    fn next_file(&mut self, file: usize, force: bool) -> Outcome<()> {
        let path = self.files.get(file).cloned().ok_or("there are no more files")?;
        self.edit_file(&path, force)?;
        self.file = file;
        Ok(())
    }

    fn report_file(&mut self, path: String) -> Outcome<()> {
        if !path.is_empty() {
            self.path = Some(path);
            self.changed_at = None;
        }
        let name = self.path.as_deref().unwrap_or("[no name]");
        let changed = if self.buffer.modified { " [changed]" } else { "" };
        let report = format!(
            "\"{name}\"{changed} line {} of {}",
            self.cursor.line + 1,
            self.buffer.len()
        );
        self.show(&[report])
    }

    fn write_command(&mut self, at: Addresses, p: &mut Parser, force: bool) -> Outcome<()> {
        let whole = at.given == 0;
        let range = at.or(1, self.buffer.len()).lines()?;
        if whole && p.rest.clone().collect::<String>().trim_start().starts_with('!') {
            p.blanks();
            p.rest.next();
            let output = self.pipe(&p.remainder(), self.buffer.text(range))?;
            let shown: Vec<String> = String::from_utf8_lossy(&output).lines().map(String::from).collect();
            return self.show(&shown);
        }
        let rest = p.remainder();
        let (append, path) = match rest.strip_prefix(">>") {
            Some(path) => (true, path.trim()),
            None => (false, rest.as_str()),
        };
        self.write((!path.is_empty()).then_some(path), range, force, append)
    }

    fn read(&mut self, after: usize, p: &mut Parser) -> Outcome<()> {
        let source = p.remainder();
        let text = match source.strip_prefix('!') {
            Some(command) => self.pipe(command, Vec::new())?,
            None => {
                let path = match source.as_str() {
                    "" => self.path.clone().ok_or("no current file name")?,
                    path => path.to_string(),
                };
                std::fs::read(&path).map_err(|e| format!("{path}: {}", crate::util::describe(&e)))?
            }
        };
        if !text.is_empty() {
            self.buffer.insert(after, split(&text));
            self.go_to_line(after);
        }
        Ok(())
    }

    fn history(&mut self, back: bool) -> Outcome<()> {
        let moved = match back {
            true => self.buffer.undo().ok_or("nothing to undo"),
            false => self.buffer.redo().ok_or("nothing to redo"),
        };
        self.move_to(moved?);
        Ok(())
    }

    fn substitute(&mut self, range: Range<usize>, p: &mut Parser, again: bool) -> Outcome<()> {
        let delimiter = p
            .rest
            .next_if(|c| !again && !c.is_alphanumeric() && !c.is_whitespace() && *c != '\\');
        if let Some(delimiter) = delimiter {
            let source = p.delimited(delimiter);
            let with = p.delimited(delimiter);
            if !source.is_empty() {
                self.pattern = Some(source);
            }
            let pattern = self.pattern.clone().ok_or("no previous regular expression")?;
            self.substitution = Some(Substitution { pattern, with });
        }
        let (mut everywhere, mut print) = (false, false);
        let mut nth = None;
        loop {
            match p.rest.peek().copied() {
                Some('g') => everywhere = true,
                Some('p') => print = true,
                Some(c) if c.is_ascii_digit() => {
                    nth = p.number();
                    continue;
                }
                Some(c) if c.is_whitespace() => {}
                Some(_) => return Err("unknown substitute flag".into()),
                None => break,
            }
            p.rest.next();
        }
        let substitution = self.substitution.as_ref().ok_or("no previous substitution")?;
        let pattern = self.compile(&substitution.pattern)?;
        let with = substitution.with.clone();
        let nth = if everywhere {
            None
        } else {
            Some(nth.unwrap_or(1).max(1))
        };
        let (mut at, mut end) = (range.start, range.end);
        let mut changed = None;
        while at < end {
            if let Some(lines) = pattern.substitute(self.buffer.line(at), &with, nth) {
                let added = lines.len();
                self.buffer.replace(at..at + 1, lines);
                at += added - 1;
                end += added - 1;
                changed = Some(at);
            }
            at += 1;
        }
        let line = changed.ok_or("the pattern was not found")?;
        self.go_to_line(line);
        match print {
            true => self.print(line..line + 1, "print"),
            false => Ok(()),
        }
    }

    fn global(&mut self, range: Range<usize>, p: &mut Parser, matching: bool) -> Outcome<()> {
        let delimiter = p
            .rest
            .next_if(|c| !c.is_alphanumeric() && !c.is_whitespace())
            .ok_or("a pattern is needed")?;
        let source = p.delimited(delimiter);
        if !source.is_empty() {
            self.pattern = Some(source);
        }
        let pattern = self.current_pattern()?;
        let command = match p.remainder() {
            command if command.is_empty() => String::from("p"),
            command => command,
        };
        let chosen: Vec<bool> = (0..self.buffer.len())
            .map(|at| range.contains(&at) && pattern.matches(self.buffer.line(at)) == matching)
            .collect();
        if !chosen.contains(&true) {
            return Err("the pattern was not found".into());
        }
        if command == "d" {
            let mut kept = self.buffer.lines(0..self.buffer.len()).to_vec();
            let mut each = chosen.iter();
            kept.retain(|_| !each.next().copied().unwrap_or(false));
            self.buffer.replace(0..self.buffer.len(), kept);
            self.settle();
            return Ok(());
        }
        self.buffer.choose(chosen);
        while let Some(line) = self.buffer.next_chosen() {
            self.go_to_line(line);
            if let Err(stop) = self.ex(&command) {
                self.buffer.choose(Vec::new());
                return Err(stop);
            }
        }
        Ok(())
    }

    fn set(&mut self, settings: &str) -> Outcome<()> {
        let flag = |on: bool, name: &str| format!("{}{name}", if on { "" } else { "no" });
        if settings.is_empty() || settings == "all" {
            let shown = [
                flag(self.options.auto_indent, "autoindent"),
                flag(self.options.ignore_case, "ignorecase"),
                flag(self.screen.numbers, "number"),
                format!("shiftwidth={}", self.options.shift),
                flag(self.options.wrap_search, "wrapscan"),
            ];
            return self.show(&shown);
        }
        for setting in settings.split_whitespace() {
            let (name, value) = match setting.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (setting, None),
            };
            if let (Some(value), "shiftwidth" | "sw") = (value, name) {
                self.options.shift = value
                    .parse()
                    .ok()
                    .filter(|n| (1..=64).contains(n))
                    .ok_or("a width from 1 to 64 is needed")?;
                continue;
            }
            let (on, name) = match name.strip_prefix("no") {
                Some(name) => (false, name),
                None => (true, name),
            };
            let option = match name {
                "autoindent" | "ai" => &mut self.options.auto_indent,
                "ignorecase" | "ic" => &mut self.options.ignore_case,
                "number" | "nu" => &mut self.screen.numbers,
                "wrapscan" | "ws" => &mut self.options.wrap_search,
                _ => return Err(format!("{setting}: no such option").into()),
            };
            *option = on;
        }
        self.screen.forget();
        Ok(())
    }
}

fn separate<'a>(name: &str, rest: &'a str) -> Option<(&'a str, &'a str)> {
    if matches!(name, "global" | "v" | "!" | "read" | "write") {
        return None;
    }
    let mut escaped = false;
    for (at, c) in rest.char_indices() {
        match c {
            '\\' if !escaped => {
                escaped = true;
                continue;
            }
            '|' if !escaped => return Some((&rest[..at], &rest[at + 1..])),
            _ => {}
        }
        escaped = false;
    }
    None
}
