use super::buffer::Position;
use super::keys::{ENTER, ESC, Key, ctrl};
use super::motion::{self, Find, Motion, Reach};
use super::{Editor, Outcome, Repeat, Stop, text};

const LINE_END: usize = usize::MAX;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operator {
    Delete,
    Change,
    Yank,
    ShiftRight,
    ShiftLeft,
    Filter,
}

impl Operator {
    fn named(c: char) -> Option<Self> {
        Some(match c {
            'd' => Self::Delete,
            'c' => Self::Change,
            'y' => Self::Yank,
            '>' => Self::ShiftRight,
            '<' => Self::ShiftLeft,
            '!' => Self::Filter,
            _ => return None,
        })
    }

    const fn whole_lines(self) -> bool {
        matches!(self, Self::ShiftRight | Self::ShiftLeft | Self::Filter)
    }
}

const REPEATED: &str = "xXdcrRaAiIoOpPJ~<>!DCYsS";

impl Editor {
    fn char_key(&mut self) -> Outcome<char> {
        match self.key()? {
            ESC => Err(Stop::Refused(String::new())),
            ENTER => Ok('\n'),
            Key::Char(c) => Ok(c),
            _ => Err(Stop::Refused(String::new())),
        }
    }

    fn counted(&mut self, given: Option<usize>) -> Outcome<(Option<usize>, Key)> {
        let mut count = given;
        loop {
            match self.key()? {
                Key::Char(c) if c.is_ascii_digit() && (c != '0' || count.is_some()) => {
                    let digit = c as usize - '0' as usize;
                    count = Some(count.unwrap_or(0).saturating_mul(10).saturating_add(digit));
                }
                key => return Ok((count, key)),
            }
        }
    }

    pub fn command(&mut self, count: Option<usize>, register: Option<char>) -> Outcome<()> {
        let mut register = register;
        let (mut count, mut key) = self.counted(count)?;
        while key == Key::Char('"') {
            register = Some(self.char_key()?);
            (count, key) = self.counted(count)?;
        }
        self.message.clear();
        if !self.repeating {
            self.keys.forget_recorded();
        }
        let wanted_cell = self.wanted_cell.take();
        if let Some(cell) = self.vertical(key, count, wanted_cell) {
            self.wanted_cell = Some(cell);
            return Ok(());
        }
        self.dispatch(key, count, register)?;
        if let Key::Char(c) = key
            && REPEATED.contains(c)
            && !self.repeating
        {
            let mut keys = vec![key];
            keys.extend_from_slice(self.keys.recorded());
            self.last = Repeat { keys, count, register };
        }
        Ok(())
    }

    fn vertical(&mut self, key: Key, count: Option<usize>, wanted: Option<usize>) -> Option<usize> {
        let count = count.unwrap_or(1);
        let line = match key {
            Key::Char('j') | Key::Char('\n') | Key::Down => self.cursor.line.saturating_add(count),
            Key::Char('k') | Key::Up => self.cursor.line.saturating_sub(count),
            key if key == ctrl('n') => self.cursor.line.saturating_add(count),
            key if key == ctrl('p') => self.cursor.line.saturating_sub(count),
            _ => return None,
        };
        let line = line.min(self.buffer.last());
        let cell = wanted.unwrap_or_else(|| text::cell_of(self.line(), self.cursor.column));
        self.cursor = Position {
            line,
            column: text::column_at(self.buffer.line(line), cell),
        };
        Some(cell)
    }

    fn dispatch(&mut self, key: Key, count: Option<usize>, register: Option<char>) -> Outcome<()> {
        if let Key::Char(c) = key
            && let Some(operator) = Operator::named(c)
        {
            return self.operator(operator, c, count, register);
        }
        if let Some(motion) = self.motion(key, count, false)? {
            if matches!(key, Key::Char('$') | Key::End) {
                self.wanted_cell = Some(LINE_END);
            }
            self.move_to(motion.to);
            return Ok(());
        }
        if self.scroll(key, count) {
            return Ok(());
        }
        let times = count.unwrap_or(1).max(1);
        match key {
            Key::Char(c) => self.edit(c, count, times, register),
            Key::Delete => self.edit('x', count, times, register),
            _ => Ok(()),
        }
    }

    fn edit(&mut self, c: char, count: Option<usize>, times: usize, register: Option<char>) -> Outcome<()> {
        let short = |keys: &[Key], operator| (keys.to_vec(), operator);
        let alias = match c {
            'x' => Some(short(&[Key::Char('l')], Operator::Delete)),
            'X' => Some(short(&[Key::Char('h')], Operator::Delete)),
            'D' => Some(short(&[Key::Char('$')], Operator::Delete)),
            'C' => Some(short(&[Key::Char('$')], Operator::Change)),
            's' => Some(short(&[Key::Char('l')], Operator::Change)),
            _ => None,
        };
        if let Some((keys, operator)) = alias {
            if self.line().is_empty() && operator == Operator::Delete {
                return Err("the line is empty".into());
            }
            if let Some(motion) = self.motion(keys[0], count, true)? {
                return self.operate(operator, motion, register);
            }
            return Ok(());
        }
        match c {
            'i' => return self.insert(times, false),
            'a' => {
                self.cursor.column = text::after(self.line(), self.cursor.column);
                return self.insert(times, false);
            }
            'A' => {
                self.cursor.column = self.line().len();
                return self.insert(times, false);
            }
            'I' => {
                let line = self.line();
                self.cursor.column = match line.trim_ascii().is_empty() {
                    true => line.len(),
                    false => text::first_nonblank(line),
                };
                return self.insert(times, false);
            }
            'o' | 'O' => {
                self.open_line(c == 'o');
                return self.insert(times, true);
            }
            'R' => return self.overwrite(),
            'S' => return self.operate(Operator::Change, self.whole_lines(times), register),
            'Y' => return self.operate(Operator::Yank, self.whole_lines(times), register),
            'p' | 'P' => {
                let register = self.register(register)?;
                self.put(&register, times, c == 'p');
            }
            'r' => return self.replace_chars(times),
            'J' => self.join(self.cursor.line, times.max(2), true),
            '~' => self.swap_case(times),
            'u' => self.step_history(true)?,
            '\x12' => self.step_history(false)?,
            '.' => return self.repeat(count, register),
            'm' => {
                let name = self.char_key()?;
                self.marks.insert(name, self.cursor);
            }
            ':' => {
                if let Some(line) = self.ask(':')? {
                    return self.ex(&line);
                }
            }
            'Z' => match self.char_key()? {
                'Z' => return self.ex("x"),
                'Q' => return self.ex("q!"),
                _ => {}
            },
            'z' => self.place_view()?,
            'Q' => self.visual = false,
            '&' => return self.ex("s"),
            '\x07' => return self.ex("f"),
            '\x0c' => self.screen.forget(),
            '\x1b' => {}
            _ => return Err(format!("{:?} is not a command", c).into()),
        }
        Ok(())
    }

    fn whole_lines(&self, count: usize) -> Motion {
        let line = self.cursor.line.saturating_add(count - 1).min(self.buffer.last());
        Motion {
            to: Position { line, column: 0 },
            reach: Reach::Lines,
        }
    }

    fn step_history(&mut self, back: bool) -> Outcome<()> {
        let moved = match back {
            true => self.buffer.undo().ok_or("nothing to undo"),
            false => self.buffer.redo().ok_or("nothing to redo"),
        };
        self.move_to(moved?);
        Ok(())
    }

    fn repeat(&mut self, count: Option<usize>, register: Option<char>) -> Outcome<()> {
        let last = self.last.clone();
        if last.keys.is_empty() {
            return Err("nothing to repeat".into());
        }
        self.repeating = true;
        self.keys.replay(&last.keys);
        let result = self.command(count.or(last.count), register.or(last.register));
        self.keys.stop_replay();
        self.repeating = false;
        result
    }

    fn replace_chars(&mut self, count: usize) -> Outcome<()> {
        let with = self.char_key()?;
        let start = self.cursor;
        let mut end = start.column;
        for _ in 0..count {
            let next = text::after(self.line(), end);
            if next == end {
                return Err("the line is too short".into());
            }
            end = next;
        }
        self.cut(
            start,
            Position {
                line: start.line,
                column: end,
            },
        );
        let text: String = std::iter::repeat_n(with, if with == '\n' { 1 } else { count }).collect();
        let lines = text.split('\n').map(|l| l.as_bytes().to_vec()).collect();
        self.splice(start.line, start.column, lines);
        match with {
            '\n' => self.go_to_line(start.line + 1),
            _ => {
                self.cursor.column = text::before(self.line(), start.column + text.len());
            }
        }
        Ok(())
    }

    fn swap_case(&mut self, count: usize) {
        let mut line = self.line()[..self.cursor.column].to_vec();
        let mut at = self.cursor.column;
        for _ in 0..count {
            let next = text::after(self.line(), at);
            match text::char_at(self.line(), at) {
                Some(c) if c != char::REPLACEMENT_CHARACTER => {
                    let swapped: String = match c.is_lowercase() {
                        true => c.to_uppercase().collect(),
                        false => c.to_lowercase().collect(),
                    };
                    line.extend_from_slice(swapped.as_bytes());
                }
                _ => line.extend_from_slice(&self.line()[at..next]),
            }
            at = next;
        }
        let column = line.len();
        line.extend_from_slice(&self.line()[at..]);
        self.buffer.set_line(self.cursor.line, line);
        self.cursor.column = column;
        self.settle();
    }

    fn scroll(&mut self, key: Key, count: Option<usize>) -> bool {
        let height = self.screen.text_rows();
        let page = height.saturating_sub(2).max(1) * count.unwrap_or(1).max(1);
        let half = count.unwrap_or(height / 2).max(1);
        let last = self.buffer.last();
        let (by, forward, moves) = match key {
            Key::PageDown => (page, true, true),
            Key::PageUp => (page, false, true),
            key if key == ctrl('f') => (page, true, true),
            key if key == ctrl('b') => (page, false, true),
            key if key == ctrl('d') => (half, true, true),
            key if key == ctrl('u') => (half, false, true),
            key if key == ctrl('e') => (count.unwrap_or(1), true, false),
            key if key == ctrl('y') => (count.unwrap_or(1), false, false),
            _ => return false,
        };
        let shifted = |line: usize| match forward {
            true => line.saturating_add(by).min(last),
            false => line.saturating_sub(by),
        };
        self.screen.top = shifted(self.screen.top);
        match moves {
            true => self.go_to_line(shifted(self.cursor.line)),
            false => {
                let bottom = (self.screen.top + height - 1).min(last);
                self.cursor.line = self.cursor.line.clamp(self.screen.top.min(bottom), bottom);
                self.settle();
            }
        }
        true
    }

    fn place_view(&mut self) -> Outcome<()> {
        let height = self.screen.text_rows();
        let above = match self.char_key()? {
            't' | '\n' => 0,
            'z' | '.' => height / 2,
            'b' | '-' => height - 1,
            _ => return Ok(()),
        };
        self.screen.top = self.cursor.line.saturating_sub(above);
        Ok(())
    }

    fn operator(
        &mut self,
        operator: Operator,
        name: char,
        count: Option<usize>,
        register: Option<char>,
    ) -> Outcome<()> {
        let (inner, key) = self.counted(None)?;
        let total = match (count, inner) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(1).saturating_mul(b.unwrap_or(1))),
        };
        if key == Key::Char(name) {
            return self.operate(operator, self.whole_lines(total.unwrap_or(1).max(1)), register);
        }
        let times = total.unwrap_or(1);
        let vertical = match key {
            Key::Char('j') | Key::Down => Some(self.cursor.line.saturating_add(times).min(self.buffer.last())),
            Key::Char('k') | Key::Up => Some(self.cursor.line.saturating_sub(times)),
            _ => None,
        };
        if let Some(line) = vertical {
            let to = Position { line, column: 0 };
            let reach = Reach::Lines;
            return self.operate(operator, Motion { to, reach }, register);
        }
        let on_word = text::char_at(self.line(), self.cursor.column).is_some_and(|c| !c.is_whitespace());
        let key = match (operator, key) {
            (Operator::Change, Key::Char('w')) if on_word => Key::Char('e'),
            (Operator::Change, Key::Char('W')) if on_word => Key::Char('E'),
            (_, key) => key,
        };
        let mut motion = match self.motion(key, total, true)? {
            Some(motion) => motion,
            None => return Err("that is not a motion".into()),
        };
        if matches!(key, Key::Char('w' | 'W')) && motion.to.line > self.cursor.line {
            let indented = self.buffer.line(motion.to.line)[..motion.to.column]
                .trim_ascii()
                .is_empty();
            if indented {
                let line = motion.to.line - 1;
                let column = self.buffer.line(line).len();
                motion.to = Position { line, column };
            }
        }
        self.operate(operator, motion, register)
    }

    fn operate(&mut self, operator: Operator, motion: Motion, register: Option<char>) -> Outcome<()> {
        let (mut start, mut end) = (self.cursor.min(motion.to), self.cursor.max(motion.to));
        let mut reach = motion.reach;
        if reach == Reach::Inclusive {
            end.column = text::after(self.buffer.line(end.line), end.column);
        }
        if reach == Reach::Exclusive && end.column == 0 && end.line > start.line {
            end.line -= 1;
            end.column = self.buffer.line(end.line).len();
            if self.buffer.line(start.line)[..start.column].trim_ascii().is_empty() {
                reach = Reach::Lines;
            }
        }
        if operator.whole_lines() {
            reach = Reach::Lines;
        }
        let lines = start.line..end.line + 1;
        let whole = reach == Reach::Lines;
        let taken = |editor: &Self| match whole {
            true => editor.copied_lines(lines.clone()),
            false => editor.copied(start, end),
        };
        match operator {
            Operator::Yank => {
                self.store(register, taken(self));
                if whole {
                    start.column = self.cursor.column;
                }
                self.move_to(start);
            }
            Operator::Delete => {
                self.store(register, taken(self));
                match whole {
                    true => {
                        self.buffer.replace(lines, Vec::new());
                        self.go_to_line(start.line);
                    }
                    false => {
                        self.cut(start, end);
                        self.move_to(start);
                    }
                }
            }
            Operator::Change => {
                self.store(register, taken(self));
                match whole {
                    true => {
                        self.cursor = start;
                        self.buffer.replace(lines, vec![Vec::new()]);
                        self.cursor.column = 0;
                    }
                    false => {
                        self.cut(start, end);
                        self.cursor = start;
                    }
                }
                return self.insert(1, false);
            }
            Operator::ShiftRight | Operator::ShiftLeft => {
                self.shift(lines, operator == Operator::ShiftRight, 1);
                self.go_to_line(start.line);
            }
            Operator::Filter => {
                if let Some(command) = self.ask('!')? {
                    return self.filter(lines, &command);
                }
            }
        }
        Ok(())
    }

    fn motion(&mut self, key: Key, count: Option<usize>, operating: bool) -> Outcome<Option<Motion>> {
        let times = count.unwrap_or(1).max(1);
        let from = self.cursor;
        let here = |column: usize| Position {
            line: from.line,
            column,
        };
        let repeated = |step: &dyn Fn(Position) -> Position| (0..times).fold(from, |p, _| step(p));
        let last = self.buffer.last();
        let nonblank = |editor: &Self, line: usize| Position {
            line,
            column: text::first_nonblank(editor.buffer.line(line)),
        };
        let (to, reach) = match key {
            Key::Char('h' | '\x08' | '\x7f') | Key::Left => (
                repeated(&|p| here(text::before(self.line(), p.column))),
                Reach::Exclusive,
            ),
            Key::Char('l' | ' ') | Key::Right => (
                repeated(&|p| here(text::after(self.line(), p.column))),
                Reach::Exclusive,
            ),
            Key::Char('0') | Key::Home => (here(0), Reach::Exclusive),
            Key::Char('^') => (nonblank(self, from.line), Reach::Exclusive),
            Key::Char('|') => (here(text::column_at(self.line(), times - 1)), Reach::Exclusive),
            Key::Char('$') | Key::End => {
                let line = (from.line + times - 1).min(last);
                let column = self.buffer.line(line).len();
                (Position { line, column }, Reach::Exclusive)
            }
            Key::Char(c @ ('w' | 'W')) => (
                repeated(&|p| motion::word_forward(&self.buffer, p, c == 'W')),
                Reach::Exclusive,
            ),
            Key::Char(c @ ('e' | 'E')) => (
                repeated(&|p| motion::word_end(&self.buffer, p, c == 'E')),
                Reach::Inclusive,
            ),
            Key::Char(c @ ('b' | 'B')) => (
                repeated(&|p| motion::word_back(&self.buffer, p, c == 'B')),
                Reach::Exclusive,
            ),
            Key::Char('G') => (
                nonblank(self, count.map_or(last, |n| n.max(1) - 1).min(last)),
                Reach::Lines,
            ),
            Key::Char('g') => match self.char_key()? {
                'g' => (nonblank(self, (times - 1).min(last)), Reach::Lines),
                _ => return Err("only gg is known".into()),
            },
            ENTER | Key::Char('+') => (nonblank(self, (from.line + times).min(last)), Reach::Lines),
            Key::Char('-') => (nonblank(self, from.line.saturating_sub(times)), Reach::Lines),
            Key::Char('_') => (nonblank(self, (from.line + times - 1).min(last)), Reach::Lines),
            Key::Char('}') => (
                repeated(&|p| motion::paragraph_forward(&self.buffer, p.line)),
                Reach::Exclusive,
            ),
            Key::Char('{') => (
                repeated(&|p| motion::paragraph_back(&self.buffer, p.line)),
                Reach::Exclusive,
            ),
            Key::Char('H') => (nonblank(self, (self.screen.top + times - 1).min(last)), Reach::Lines),
            Key::Char('M') => (
                nonblank(self, (self.screen.top + self.screen.text_rows() / 2).min(last)),
                Reach::Lines,
            ),
            Key::Char('L') => {
                let bottom = (self.screen.top + self.screen.text_rows()).saturating_sub(times);
                (nonblank(self, bottom.min(last)), Reach::Lines)
            }
            Key::Char('%') => (
                motion::matching(&self.buffer, from).ok_or("no matching bracket")?,
                Reach::Inclusive,
            ),
            Key::Char(c @ ('f' | 'F' | 't' | 'T')) => {
                let find = Find {
                    wanted: self.char_key()?,
                    forward: c.is_ascii_lowercase(),
                    short: c.eq_ignore_ascii_case(&'t'),
                };
                self.found = Some(find);
                self.find(find, times, false)?
            }
            Key::Char(c @ (';' | ',')) => {
                let find = self.found.ok_or("no previous character search")?;
                self.find(if c == ';' { find } else { find.reversed() }, times, true)?
            }
            Key::Char(c @ ('/' | '?')) => {
                let Some(source) = self.ask(c)? else {
                    return Err(Stop::Refused(String::new()));
                };
                if !source.is_empty() {
                    self.pattern = Some(source);
                }
                self.search_forward = c == '/';
                (self.search(self.search_forward, times)?, Reach::Exclusive)
            }
            Key::Char(c @ ('n' | 'N')) => {
                let forward = self.search_forward == (c == 'n');
                (self.search(forward, times)?, Reach::Exclusive)
            }
            Key::Char(c @ ('\'' | '`')) => {
                let name = self.char_key()?;
                let name = if name == '`' { '\'' } else { name };
                let mark = *self.marks.get(&name).ok_or("the mark is not set")?;
                match c {
                    '`' => (mark, Reach::Exclusive),
                    _ => (nonblank(self, mark.line.min(last)), Reach::Lines),
                }
            }
            _ => return Ok(None),
        };
        if !operating && matches!(key, Key::Char('G' | '/' | '?' | 'n' | 'N' | '\'' | '`' | 'g')) {
            self.marks.insert('\'', from);
        }
        Ok(Some(Motion { to, reach }))
    }

    fn find(&self, find: Find, times: usize, again: bool) -> Outcome<(Position, Reach)> {
        let column = motion::find(self.line(), self.cursor.column, find, times, again).ok_or("not found")?;
        let line = self.cursor.line;
        let reach = if find.forward {
            Reach::Inclusive
        } else {
            Reach::Exclusive
        };
        Ok((Position { line, column }, reach))
    }

    fn search(&self, forward: bool, times: usize) -> Outcome<Position> {
        let pattern = self.current_pattern()?;
        let mut at = self.cursor;
        for _ in 0..times {
            at = pattern
                .search(&self.buffer, at, forward, self.options.wrap_search)
                .ok_or("the pattern was not found")?;
        }
        Ok(at)
    }
}
