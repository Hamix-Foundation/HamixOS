use std::fs::{self, File};
use std::io::{self, Read, Write};

use hxregex::{Options, Regex, Syntax};

use crate::util::{Flags, Status, Tool, finish, inputs, open_input, output, read_all};

const DEFAULT_LETTERS: usize = 2;
const LONGEST_SUFFIX: usize = 9;
const SHORTEST_STRING: usize = 4;

enum Cut {
    Line(usize),
    Match {
        pattern: Regex,
        offset: isize,
        written: bool,
    },
}

struct Step {
    cut: Cut,
    repeats: usize,
    forever: bool,
}

fn step(text: &str) -> Option<Step> {
    let once = |cut| {
        Some(Step {
            cut,
            repeats: 0,
            forever: false,
        })
    };
    let Some(mark @ ('/' | '%')) = text.chars().next() else {
        return text
            .parse()
            .ok()
            .filter(|&line| line > 0)
            .and_then(|line| once(Cut::Line(line)));
    };
    let end = text.rfind(mark).filter(|&end| end > 0)?;
    let offset = match &text[end + 1..] {
        "" => 0,
        rest => rest.parse().ok()?,
    };
    let pattern = Regex::new(&text.as_bytes()[1..end], Syntax::default()).ok()?;
    once(Cut::Match {
        pattern,
        offset,
        written: mark == '/',
    })
}

fn steps(args: &[String]) -> Result<Vec<Step>, String> {
    let mut steps: Vec<Step> = Vec::new();
    for arg in args {
        let bad = || format!("{arg}: bad pattern");
        match arg.strip_prefix('{').and_then(|rest| rest.strip_suffix('}')) {
            Some(count) => {
                let last = steps.last_mut().ok_or_else(bad)?;
                match count {
                    "*" => last.forever = true,
                    _ => last.repeats = count.parse().map_err(|_| bad())?,
                }
            }
            None => steps.push(step(arg).ok_or_else(bad)?),
        }
    }
    Ok(steps)
}

struct Splitter<'a> {
    lines: Vec<&'a [u8]>,
    at: usize,
    searched: usize,
    prefix: &'a str,
    letters: usize,
    quiet: bool,
    made: Vec<String>,
}

impl Splitter<'_> {
    fn write_to(&mut self, end: usize) -> io::Result<()> {
        let path = format!("{}{:0width$}", self.prefix, self.made.len(), width = self.letters);
        let mut file = File::create(&path)?;
        self.made.push(path);
        let piece = self.lines[self.at..end].concat();
        file.write_all(&piece)?;
        if !self.quiet {
            println!("{}", piece.len());
        }
        Ok(())
    }

    fn target(&self, cut: &Cut, round: usize) -> Option<usize> {
        match cut {
            Cut::Line(line) => {
                let end = line.checked_mul(round + 1)?.checked_sub(1)?;
                (end >= self.at && end < self.lines.len()).then_some(end)
            }
            Cut::Match { pattern, offset, .. } => {
                let found = (self.searched..self.lines.len()).find(|&i| {
                    let line = self.lines[i].strip_suffix(b"\n").unwrap_or(self.lines[i]);
                    matches!(pattern.find(line, Options::default()), Ok(Some(_)))
                })?;
                let end = found.checked_add_signed(*offset)?;
                (end >= self.at && end <= self.lines.len()).then_some(end)
            }
        }
    }

    fn take(&mut self, step: &Step) -> Result<(), String> {
        let mut round = 0;
        while step.forever || round <= step.repeats {
            let Some(end) = self.target(&step.cut, round) else {
                return match step.forever {
                    true => Ok(()),
                    false => Err("pattern not found or line out of range".to_string()),
                };
            };
            if !matches!(step.cut, Cut::Match { written: false, .. }) {
                self.write_to(end).map_err(|e| crate::util::describe(&e))?;
            }
            self.at = end;
            self.searched = match step.cut {
                Cut::Line(_) => end,
                Cut::Match { offset, .. } => end.saturating_add_signed(-offset) + 1,
            };
            round += 1;
        }
        Ok(())
    }
}

pub fn csplit(tool: &mut Tool, args: &[String]) -> Status {
    const USAGE: &str = "[-ks] [-f prefix] [-n number] file pattern ...";
    let flags = match Flags::parse(args, "ksf:n:") {
        Ok(flags) if flags.operands.len() > 1 => flags,
        _ => return tool.usage(USAGE),
    };
    let letters = match flags.value('n').map(str::parse::<usize>) {
        None => DEFAULT_LETTERS,
        Some(Ok(count)) if (1..=LONGEST_SUFFIX).contains(&count) => count,
        Some(_) => return tool.usage(USAGE),
    };
    let steps = match steps(&flags.operands[1..]) {
        Ok(steps) => steps,
        Err(e) => {
            tool.warn(e);
            return tool.status;
        }
    };
    let data = match read_all(&flags.operands[0]) {
        Ok(data) => data,
        Err(e) => {
            tool.fail(&flags.operands[0], &e);
            return tool.status;
        }
    };
    let mut splitter = Splitter {
        lines: data.split_inclusive(|&b| b == b'\n').collect(),
        at: 0,
        searched: 0,
        prefix: flags.value('f').unwrap_or("xx"),
        letters,
        quiet: flags.has('s'),
        made: Vec::new(),
    };
    let cut = steps.iter().try_for_each(|step| splitter.take(step));
    let end = splitter.lines.len();
    let done = match flags.has('k') || cut.is_ok() {
        true => splitter.write_to(end).map_err(|e| crate::util::describe(&e)).and(cut),
        false => cut,
    };
    if let Err(e) = done {
        tool.warn(e);
        if !flags.has('k') {
            for path in &splitter.made {
                let _ = fs::remove_file(path);
            }
        }
    }
    tool.status
}

#[derive(Clone, Copy)]
enum Radix {
    Decimal,
    Octal,
    Hexadecimal,
}

struct Printer<'a> {
    prefix: Option<&'a str>,
    radix: Option<Radix>,
}

impl Printer<'_> {
    fn print(&self, out: &mut impl Write, at: u64, text: &[u8]) -> io::Result<()> {
        if let Some(prefix) = self.prefix {
            write!(out, "{prefix}: ")?;
        }
        match self.radix {
            None => {}
            Some(Radix::Decimal) => write!(out, "{at:7} ")?,
            Some(Radix::Octal) => write!(out, "{at:7o} ")?,
            Some(Radix::Hexadecimal) => write!(out, "{at:7x} ")?,
        }
        out.write_all(text)?;
        out.write_all(b"\n")
    }
}

fn scan(input: &mut dyn Read, shortest: usize, printer: &Printer, out: &mut impl Write) -> io::Result<()> {
    let mut buffer = vec![0; 64 * 1024];
    let mut run = Vec::new();
    let mut at = 0u64;
    loop {
        let got = input.read(&mut buffer)?;
        for &byte in &buffer[..got] {
            if byte == b'\t' || (b' '..=b'~').contains(&byte) {
                run.push(byte);
            } else if !run.is_empty() {
                if run.len() >= shortest {
                    printer.print(out, at - run.len() as u64, &run)?;
                }
                run.clear();
            }
            at += 1;
        }
        if got == 0 {
            break;
        }
    }
    match run.len() >= shortest {
        true => printer.print(out, at - run.len() as u64, &run),
        false => Ok(()),
    }
}

pub fn strings(tool: &mut Tool, args: &[String]) -> Status {
    const USAGE: &str = "[-af] [-n number] [-t d | o | x] [file ...]";
    let Ok(flags) = Flags::parse(args, "afn:t:") else {
        return tool.usage(USAGE);
    };
    let shortest = match flags.value('n').map(str::parse::<usize>) {
        None => SHORTEST_STRING,
        Some(Ok(count)) if count > 0 => count,
        Some(_) => return tool.usage(USAGE),
    };
    let radix = match flags.value('t') {
        None => None,
        Some("d") => Some(Radix::Decimal),
        Some("o") => Some(Radix::Octal),
        Some("x") => Some(Radix::Hexadecimal),
        Some(_) => return tool.usage(USAGE),
    };
    let mut out = output();
    for path in inputs(&flags.operands) {
        let printer = Printer {
            prefix: flags.has('f').then_some(path.as_str()),
            radix,
        };
        if let Err(e) = open_input(&path).and_then(|mut input| scan(&mut input, shortest, &printer, &mut out)) {
            tool.fail(&path, &e);
        }
    }
    finish(&mut out, tool)
}
