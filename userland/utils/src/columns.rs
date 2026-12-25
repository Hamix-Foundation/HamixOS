use std::cmp::Ordering;
use std::io::{self, BufRead, Write};

use crate::util::{Flags, Status, Tool, finish, inputs, open_input, output};

const TAB_STOP: usize = 8;
const FOLD_WIDTH: usize = 80;
const NUMBER_WIDTH: usize = 6;

fn parse(tool: &mut Tool, args: &[String], spec: &str, usage: &str) -> Result<Flags, Status> {
    Flags::parse(args, spec).map_err(|e| {
        tool.warn(e);
        tool.usage(usage)
    })
}

fn number(tool: &mut Tool, flags: &Flags, option: char, default: usize) -> Result<usize, Status> {
    let Some(value) = flags.value(option) else {
        return Ok(default);
    };
    value.parse().ok().filter(|&n| n > 0).ok_or_else(|| {
        tool.warn(format!("{value}: illegal number"));
        tool.status
    })
}

struct Lines(Box<dyn BufRead>);

impl Lines {
    fn open(path: &str) -> io::Result<Self> {
        open_input(path).map(Self)
    }

    fn next(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut line = Vec::new();
        if self.0.read_until(b'\n', &mut line)? == 0 {
            return Ok(None);
        }
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        Ok(Some(line))
    }
}

type LineVisitor<'a> = dyn FnMut(&mut dyn Write, &[u8]) -> io::Result<()> + 'a;

fn each_line(tool: &mut Tool, operands: &[String], out: &mut impl Write, visit: &mut LineVisitor) {
    for path in inputs(operands) {
        let mut visit_all = || -> io::Result<()> {
            let mut lines = Lines::open(&path)?;
            while let Some(line) = lines.next()? {
                visit(out, &line)?;
            }
            Ok(())
        };
        if let Err(e) = visit_all() {
            tool.fail(&path, &e);
        }
    }
}

fn open_all(tool: &mut Tool, paths: &[String]) -> Vec<Lines> {
    let mut opened = Vec::new();
    for path in paths {
        match Lines::open(path) {
            Ok(lines) => opened.push(lines),
            Err(e) => tool.fail(path, &e),
        }
    }
    opened
}

fn delimiters(spec: &str) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut chars = spec.chars();
    while let Some(c) = chars.next() {
        let shown = match c {
            '\\' => match chars.next() {
                Some('n') => "\n".to_string(),
                Some('t') => "\t".to_string(),
                Some('0') => String::new(),
                Some(other) => other.to_string(),
                None => "\\".to_string(),
            },
            other => other.to_string(),
        };
        out.push(shown.into_bytes());
    }
    if out.is_empty() {
        out.push(Vec::new());
    }
    out
}

pub fn paste(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match parse(tool, args, "sd:", "[-s] [-d list] file ...") {
        Ok(flags) => flags,
        Err(status) => return status,
    };
    let between = delimiters(flags.value('d').unwrap_or("\t"));
    let mut files = open_all(tool, &inputs(&flags.operands));
    let mut out = output();
    let joined = match flags.has('s') {
        true => paste_serial(&mut files, &between, &mut out),
        false => paste_parallel(&mut files, &between, &mut out),
    };
    if let Err(e) = joined {
        tool.fail("read", &e);
    }
    finish(&mut out, tool)
}

fn paste_serial(files: &mut [Lines], between: &[Vec<u8>], out: &mut impl Write) -> io::Result<()> {
    for file in files {
        let mut count = 0;
        while let Some(line) = file.next()? {
            if count > 0 {
                out.write_all(&between[(count - 1) % between.len()])?;
            }
            out.write_all(&line)?;
            count += 1;
        }
        out.write_all(b"\n")?;
    }
    Ok(())
}

fn paste_parallel(files: &mut [Lines], between: &[Vec<u8>], out: &mut impl Write) -> io::Result<()> {
    loop {
        let row = files.iter_mut().map(Lines::next).collect::<io::Result<Vec<_>>>()?;
        if row.iter().all(Option::is_none) {
            return Ok(());
        }
        for (i, line) in row.iter().enumerate() {
            if i > 0 {
                out.write_all(&between[(i - 1) % between.len()])?;
            }
            out.write_all(line.as_deref().unwrap_or_default())?;
        }
        out.write_all(b"\n")?;
    }
}

pub fn nl(tool: &mut Tool, args: &[String]) -> Status {
    let usage = "[-b a|t|n] [-i step] [-s separator] [-v first] [-w width] [file]";
    let flags = match parse(tool, args, "b:i:s:v:w:", usage) {
        Ok(flags) => flags,
        Err(status) => return status,
    };
    let every = match flags.value('b') {
        None | Some("t") => false,
        Some("a") => true,
        Some("n") => return crate::text::cat(tool, &flags.operands),
        Some(_) => return tool.usage(usage),
    };
    let (step, width) = match (number(tool, &flags, 'i', 1), number(tool, &flags, 'w', NUMBER_WIDTH)) {
        (Ok(step), Ok(width)) => (step, width),
        (Err(status), _) | (_, Err(status)) => return status,
    };
    let mut current: usize = flags.value('v').and_then(|v| v.parse().ok()).unwrap_or(1);
    let separator = flags.value('s').unwrap_or("\t").to_string();
    let mut out = output();
    each_line(tool, &flags.operands, &mut out, &mut |out, line| {
        match every || !line.is_empty() {
            true => {
                write!(out, "{current:>width$}{separator}")?;
                current += step;
            }
            false => write!(out, "{:width$}", "")?,
        }
        out.write_all(line)?;
        out.write_all(b"\n")
    });
    finish(&mut out, tool)
}

const fn starts_character(byte: u8) -> bool {
    byte & 0xc0 != 0x80
}

fn advance(column: usize, byte: u8) -> usize {
    match byte {
        b'\t' => (column / TAB_STOP + 1) * TAB_STOP,
        8 => column.saturating_sub(1),
        b'\r' => 0,
        other => column + usize::from(starts_character(other)),
    }
}

fn fold_line(line: &[u8], width: usize, by_bytes: bool, at_blanks: bool, out: &mut dyn Write) -> io::Result<()> {
    let (mut start, mut column, mut blank) = (0, 0, None);
    let mut at = 0;
    while at < line.len() {
        let next = match by_bytes {
            true => column + 1,
            false => advance(column, line[at]),
        };
        if next > width && at > start {
            let cut = blank.filter(|_| at_blanks).unwrap_or(at);
            out.write_all(&line[start..cut])?;
            out.write_all(b"\n")?;
            (start, at, column, blank) = (cut, cut, 0, None);
            continue;
        }
        column = next;
        at += 1;
        if matches!(line[at - 1], b' ' | b'\t') {
            blank = Some(at);
        }
    }
    out.write_all(&line[start..])?;
    out.write_all(b"\n")
}

pub fn fold(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match parse(tool, args, "bsw:", "[-bs] [-w width] [file ...]") {
        Ok(flags) => flags,
        Err(status) => return status,
    };
    let width = match number(tool, &flags, 'w', FOLD_WIDTH) {
        Ok(width) => width,
        Err(status) => return status,
    };
    let mut out = output();
    each_line(tool, &flags.operands, &mut out, &mut |out, line| {
        fold_line(line, width, flags.has('b'), flags.has('s'), out)
    });
    finish(&mut out, tool)
}

fn stops(tool: &mut Tool, flags: &Flags) -> Result<Vec<usize>, Status> {
    let Some(list) = flags.value('t') else {
        return Ok(vec![TAB_STOP]);
    };
    let parsed: Option<Vec<usize>> = list.split([',', ' ']).map(|n| n.parse().ok()).collect();
    parsed
        .filter(|stops| stops[0] > 0 && stops.is_sorted_by(|a, b| a < b))
        .ok_or_else(|| {
            tool.warn(format!("{list}: illegal tab stops"));
            tool.status
        })
}

fn next_stop(stops: &[usize], column: usize) -> usize {
    match stops {
        [every] => (column / every + 1) * every,
        listed => listed.iter().copied().find(|&stop| stop > column).unwrap_or(column + 1),
    }
}

pub fn expand(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match parse(tool, args, "t:", "[-t tablist] [file ...]") {
        Ok(flags) => flags,
        Err(status) => return status,
    };
    let stops = match stops(tool, &flags) {
        Ok(stops) => stops,
        Err(status) => return status,
    };
    let mut out = output();
    each_line(tool, &flags.operands, &mut out, &mut |out, line| {
        let mut column = 0;
        for &byte in line {
            match byte {
                b'\t' => {
                    let stop = next_stop(&stops, column);
                    write!(out, "{:1$}", "", stop - column)?;
                    column = stop;
                }
                other => {
                    out.write_all(&[other])?;
                    column = advance(column, other);
                }
            }
        }
        out.write_all(b"\n")
    });
    finish(&mut out, tool)
}

fn unexpand_line(line: &[u8], stops: &[usize], every: bool, out: &mut dyn Write) -> io::Result<()> {
    let (mut column, mut blank_from) = (0, 0);
    let mut converting = true;
    for (i, &byte) in line.iter().enumerate() {
        if converting && matches!(byte, b' ' | b'\t') {
            let stop = next_stop(stops, column);
            column = if byte == b'\t' { stop } else { column + 1 };
            if column == stop && (byte == b'\t' || column - blank_from > 1) {
                out.write_all(b"\t")?;
                blank_from = column;
            } else if column == stop {
                out.write_all(b" ")?;
                blank_from = column;
            }
            continue;
        }
        write!(out, "{:1$}", "", column - blank_from)?;
        if !every {
            return out.write_all(&line[i..]);
        }
        out.write_all(&[byte])?;
        column = advance(column, byte);
        blank_from = column;
        converting = every;
    }
    write!(out, "{:1$}", "", column - blank_from)
}

pub fn unexpand(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match parse(tool, args, "at:", "[-a | -t tablist] [file ...]") {
        Ok(flags) => flags,
        Err(status) => return status,
    };
    let stops = match stops(tool, &flags) {
        Ok(stops) => stops,
        Err(status) => return status,
    };
    let every = flags.has('a') || flags.has('t');
    let mut out = output();
    each_line(tool, &flags.operands, &mut out, &mut |out, line| {
        unexpand_line(line, &stops, every, out)?;
        out.write_all(b"\n")
    });
    finish(&mut out, tool)
}

pub fn rev(tool: &mut Tool, args: &[String]) -> Status {
    let mut out = output();
    each_line(tool, args, &mut out, &mut |out, line| {
        let shown: String = String::from_utf8_lossy(line).chars().rev().collect();
        writeln!(out, "{shown}")
    });
    finish(&mut out, tool)
}

pub fn comm(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match parse(tool, args, "123", "[-123] file1 file2") {
        Ok(flags) if flags.operands.len() == 2 => flags,
        Ok(_) => return tool.usage("[-123] file1 file2"),
        Err(status) => return status,
    };
    let mut files = open_all(tool, &flags.operands);
    let [left, right] = files.as_mut_slice() else {
        return tool.status;
    };
    let shown = [!flags.has('1'), !flags.has('2'), !flags.has('3')];
    let mut out = output();
    if let Err(e) = compare_sorted(left, right, shown, &mut out) {
        tool.fail("read", &e);
    }
    finish(&mut out, tool)
}

fn compare_sorted(left: &mut Lines, right: &mut Lines, shown: [bool; 3], out: &mut impl Write) -> io::Result<()> {
    let (mut a, mut b) = (left.next()?, right.next()?);
    loop {
        let order = match (&a, &b) {
            (None, None) => return Ok(()),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(x), Some(y)) => x.cmp(y),
        };
        let column = match order {
            Ordering::Less => 0,
            Ordering::Greater => 1,
            Ordering::Equal => 2,
        };
        let line = if order == Ordering::Greater { &b } else { &a };
        if let (true, Some(line)) = (shown[column], line) {
            let tabs = shown[..column].iter().filter(|&&s| s).count();
            out.write_all(&b"\t\t"[..tabs])?;
            out.write_all(line)?;
            out.write_all(b"\n")?;
        }
        if order != Ordering::Greater {
            a = left.next()?;
        }
        if order != Ordering::Less {
            b = right.next()?;
        }
    }
}

struct Join {
    keys: [usize; 2],
    separator: Option<u8>,
    unpaired: [bool; 2],
    paired: bool,
    empty: String,
    fields: Vec<(usize, usize)>,
}

type Row = Vec<Vec<u8>>;

impl Join {
    fn row(&self, line: &[u8]) -> Row {
        match self.separator {
            Some(byte) => line.split(|&b| b == byte).map(<[u8]>::to_vec).collect(),
            None => line
                .split(|b| matches!(b, b' ' | b'\t'))
                .filter(|part| !part.is_empty())
                .map(<[u8]>::to_vec)
                .collect(),
        }
    }

    fn key<'r>(&self, row: &'r Row, side: usize) -> &'r [u8] {
        row.get(self.keys[side]).map_or(b"", Vec::as_slice)
    }

    fn emit(&self, rows: [Option<&Row>; 2], out: &mut impl Write) -> io::Result<()> {
        let mut parts: Vec<&[u8]> = Vec::new();
        let key = (0..2).find_map(|side| rows[side].map(|row| self.key(row, side)));
        if self.fields.is_empty() {
            parts.extend(key);
            for (side, row) in rows.iter().enumerate() {
                let others = row.iter().flat_map(|row| row.iter().enumerate());
                parts.extend(others.filter(|(i, _)| *i != self.keys[side]).map(|(_, f)| f.as_slice()));
            }
        }
        for &(side, field) in &self.fields {
            let found = match side {
                0 => key,
                side => rows[side - 1].and_then(|row| row.get(field)).map(Vec::as_slice),
            };
            parts.push(found.filter(|f| !f.is_empty()).unwrap_or(self.empty.as_bytes()));
        }
        out.write_all(&parts.join(&[self.separator.unwrap_or(b' ')][..]))?;
        out.write_all(b"\n")
    }

    fn group(&self, lines: &mut Lines, side: usize, next: &mut Option<Row>) -> io::Result<Vec<Row>> {
        let Some(first) = next.take() else {
            return Ok(Vec::new());
        };
        let mut rows = vec![first];
        while let Some(line) = lines.next()? {
            let row = self.row(&line);
            if self.key(&row, side) != self.key(&rows[0], side) {
                *next = Some(row);
                break;
            }
            rows.push(row);
        }
        Ok(rows)
    }

    fn run(&self, files: &mut [Lines; 2], out: &mut impl Write) -> io::Result<()> {
        let [left, right] = files;
        let mut next = [
            left.next()?.map(|line| self.row(&line)),
            right.next()?.map(|line| self.row(&line)),
        ];
        loop {
            let order = match (&next[0], &next[1]) {
                (None, None) => return Ok(()),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(a), Some(b)) => self.key(a, 0).cmp(self.key(b, 1)),
            };
            let [next_left, next_right] = &mut next;
            let lefts = match order {
                Ordering::Greater => Vec::new(),
                _ => self.group(left, 0, next_left)?,
            };
            let rights = match order {
                Ordering::Less => Vec::new(),
                _ => self.group(right, 1, next_right)?,
            };
            match order {
                Ordering::Less if self.unpaired[0] => {
                    lefts.iter().try_for_each(|row| self.emit([Some(row), None], out))?;
                }
                Ordering::Greater if self.unpaired[1] => {
                    rights.iter().try_for_each(|row| self.emit([None, Some(row)], out))?;
                }
                Ordering::Equal if self.paired => {
                    for a in &lefts {
                        rights.iter().try_for_each(|b| self.emit([Some(a), Some(b)], out))?;
                    }
                }
                _ => {}
            }
        }
    }
}

fn join_fields(lists: &[String]) -> Option<Vec<(usize, usize)>> {
    let names = lists.iter().flat_map(|list| list.split([',', ' ']));
    names
        .map(|name| match name.split_once('.') {
            None => (name == "0").then_some((0, 0)),
            Some((side, field)) => {
                let side = side.parse().ok().filter(|side| (1..=2).contains(side))?;
                Some((side, field.parse::<usize>().ok()?.checked_sub(1)?))
            }
        })
        .collect()
}

fn sides(values: &[String]) -> [bool; 2] {
    ["1", "2"].map(|side| values.iter().any(|value| value == side))
}

pub fn join(tool: &mut Tool, args: &[String]) -> Status {
    const USAGE: &str = "[-a file | -v file] [-e string] [-o list] [-t char] [-1 field] [-2 field] file1 file2";
    let flags = match parse(tool, args, "a:v:e:o:t:1:2:j:", USAGE) {
        Ok(flags) if flags.operands.len() == 2 => flags,
        Ok(_) => return tool.usage(USAGE),
        Err(status) => return status,
    };
    let common = match number(tool, &flags, 'j', 1) {
        Ok(common) => common,
        Err(status) => return status,
    };
    let (Ok(left), Ok(right)) = (number(tool, &flags, '1', common), number(tool, &flags, '2', common)) else {
        return tool.status;
    };
    let Some(fields) = join_fields(flags.values('o')) else {
        return tool.usage(USAGE);
    };
    let (also, only) = (sides(flags.values('a')), sides(flags.values('v')));
    let join = Join {
        keys: [left - 1, right - 1],
        separator: flags.value('t').and_then(|t| t.bytes().next()),
        unpaired: [also[0] || only[0], also[1] || only[1]],
        paired: !flags.has('v'),
        empty: flags.value('e').unwrap_or_default().to_string(),
        fields,
    };
    let Ok(mut files) = <[Lines; 2]>::try_from(open_all(tool, &flags.operands)) else {
        return tool.status;
    };
    let mut out = output();
    if let Err(e) = join.run(&mut files, &mut out) {
        tool.fail("read", &e);
    }
    finish(&mut out, tool)
}
