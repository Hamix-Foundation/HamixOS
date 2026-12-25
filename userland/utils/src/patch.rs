use std::fs;
use std::io;
use std::path::{Component, Path};

use crate::util::{Flags, Status, Tool, read_all};

const REJECTED: Status = 1;
const TROUBLE: Status = 2;
const DEFAULT_FUZZ: usize = 2;
const NO_FILE: &str = "/dev/null";
const NO_NEWLINE: &[u8] = b"\\ No newline at end of file\n";

type Line = Vec<u8>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Both,
    Old,
    New,
}

struct Hunk {
    old_start: usize,
    new_start: usize,
    lines: Vec<(Side, Line)>,
}

impl Hunk {
    fn side(&self, side: Side) -> Vec<&Line> {
        let wanted = |(of, line)| (of == Side::Both || of == side).then_some(line);
        self.lines.iter().filter_map(|(of, line)| wanted((*of, line))).collect()
    }

    fn reversed(self) -> Self {
        let swapped = |side| match side {
            Side::Both => Side::Both,
            Side::Old => Side::New,
            Side::New => Side::Old,
        };
        Self {
            old_start: self.new_start,
            new_start: self.old_start,
            lines: self
                .lines
                .into_iter()
                .map(|(side, line)| (swapped(side), line))
                .collect(),
        }
    }

    fn context(&self) -> (usize, usize) {
        let both = |entry: &&(Side, Line)| entry.0 == Side::Both;
        let before = self.lines.iter().take_while(both).count();
        let after = self.lines.iter().rev().take_while(both).count();
        (before, after)
    }

    fn print(&self, out: &mut Vec<u8>) {
        let (old, new) = (self.side(Side::Old).len(), self.side(Side::New).len());
        out.extend(format!("@@ -{},{old} +{},{new} @@\n", self.old_start, self.new_start).into_bytes());
        for (side, line) in &self.lines {
            out.push(match side {
                Side::Both => b' ',
                Side::Old => b'-',
                Side::New => b'+',
            });
            out.extend(line);
            if !line.ends_with(b"\n") {
                out.push(b'\n');
                out.extend(NO_NEWLINE);
            }
        }
    }
}

struct Change {
    old: String,
    new: String,
    hunks: Vec<Hunk>,
}

fn header_path(line: &[u8]) -> String {
    let text = String::from_utf8_lossy(line);
    text.split('\t').next().unwrap_or_default().trim_end().to_string()
}

fn range(text: &str) -> Option<(usize, usize)> {
    match text.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

fn hunk_ranges(line: &[u8]) -> Option<((usize, usize), (usize, usize))> {
    let text = std::str::from_utf8(line).ok()?.strip_prefix("@@ -")?;
    let (old, rest) = text.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    Some((range(old)?, range(new)?))
}

struct Reader<'a> {
    lines: Vec<&'a [u8]>,
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            lines: data.split_inclusive(|&b| b == b'\n').collect(),
            at: 0,
        }
    }

    fn peek(&self) -> Option<&'a [u8]> {
        self.lines.get(self.at).copied()
    }

    fn hunk(&mut self) -> Result<Option<Hunk>, String> {
        let Some(((old_start, mut old), (new_start, mut new))) = self.peek().and_then(hunk_ranges) else {
            return Ok(None);
        };
        self.at += 1;
        let mut lines: Vec<(Side, Line)> = Vec::new();
        while old > 0 || new > 0 {
            let malformed = || format!("malformed patch at line {}", self.at + 1);
            let line = self.peek().ok_or_else(malformed)?;
            let (side, text) = match line[0] {
                b' ' => (Side::Both, &line[1..]),
                b'-' => (Side::Old, &line[1..]),
                b'+' => (Side::New, &line[1..]),
                b'\n' => (Side::Both, line),
                b'\\' => {
                    self.trim_last(&mut lines);
                    continue;
                }
                _ => return Err(malformed()),
            };
            let take = |left: &mut usize, wanted: bool| match (wanted, *left) {
                (false, _) => Some(()),
                (true, 0) => None,
                (true, _) => {
                    *left -= 1;
                    Some(())
                }
            };
            take(&mut old, side != Side::New)
                .and_then(|()| take(&mut new, side != Side::Old))
                .ok_or_else(malformed)?;
            lines.push((side, text.to_vec()));
            self.at += 1;
        }
        if self.peek().is_some_and(|line| line.starts_with(b"\\")) {
            self.trim_last(&mut lines);
        }
        Ok(Some(Hunk {
            old_start,
            new_start,
            lines,
        }))
    }

    fn trim_last(&mut self, lines: &mut [(Side, Line)]) {
        if let Some((_, line)) = lines.last_mut()
            && line.ends_with(b"\n")
        {
            line.pop();
        }
        self.at += 1;
    }

    fn change(&mut self) -> Result<Option<Change>, String> {
        while let Some(line) = self.peek() {
            let next = self.lines.get(self.at + 1).copied().unwrap_or_default();
            let (Some(old), Some(new)) = (line.strip_prefix(b"--- "), next.strip_prefix(b"+++ ")) else {
                self.at += 1;
                continue;
            };
            self.at += 2;
            let mut hunks = Vec::new();
            while let Some(hunk) = self.hunk()? {
                hunks.push(hunk);
            }
            return Ok(Some(Change {
                old: header_path(old),
                new: header_path(new),
                hunks,
            }));
        }
        Ok(None)
    }
}

fn stripped(path: &str, count: Option<usize>) -> Option<String> {
    let kept = match count {
        None => Path::new(path).file_name()?.to_str()?.to_string(),
        Some(count) => path
            .splitn(count + 1, '/')
            .nth(count)?
            .trim_start_matches('/')
            .to_string(),
    };
    let inside = Path::new(&kept)
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    (inside && !kept.is_empty()).then_some(kept)
}

struct Options {
    strip: Option<usize>,
    fuzz: usize,
    reverse: bool,
    dry: bool,
    backup: bool,
    forward: bool,
    quiet: bool,
}

struct Target {
    lines: Vec<Line>,
    shift: isize,
    settled: usize,
}

impl Target {
    fn fits(&self, old: &[&Line], at: usize) -> bool {
        self.lines
            .get(at..at + old.len())
            .is_some_and(|here| here.iter().zip(old).all(|(a, b)| a == *b))
    }

    fn find(&self, old: &[&Line], wanted: usize, anchored: bool) -> Option<usize> {
        let last = self
            .lines
            .len()
            .checked_sub(old.len())
            .filter(|&last| last >= self.settled)?;
        let start = wanted.clamp(self.settled, last);
        if anchored {
            return self.fits(old, start).then_some(start);
        }
        let reach = (last - self.settled) + 1;
        (0..reach)
            .flat_map(|distance| [start.checked_add(distance), start.checked_sub(distance)])
            .flatten()
            .find(|&at| (self.settled..=last).contains(&at) && self.fits(old, at))
    }

    fn apply(&mut self, hunk: &Hunk, fuzz: usize) -> Option<(usize, usize)> {
        let (before, after) = hunk.context();
        let old = hunk.side(Side::Old);
        let new = hunk.side(Side::New);
        let first = hunk.old_start.saturating_sub(usize::from(!old.is_empty()));
        for allowed in 0..=fuzz.min(before.max(after)) {
            let head = allowed.min(before);
            let tail = allowed.min(after).min(old.len() - head);
            let trimmed = &old[head..old.len() - tail];
            let wanted = first.saturating_add_signed(self.shift) + head;
            let Some(at) = self.find(trimmed, wanted, old.is_empty()) else {
                continue;
            };
            let replacement: Vec<Line> = new[head..new.len() - tail].iter().map(|line| (*line).clone()).collect();
            let written = replacement.len();
            self.lines.splice(at..at + trimmed.len(), replacement);
            self.settled = at + written;
            self.shift += at as isize - wanted as isize + written as isize - trimmed.len() as isize;
            return Some((at + 1, allowed));
        }
        None
    }
}

fn read_target(path: &str) -> io::Result<Vec<Line>> {
    match fs::read(path) {
        Ok(data) => Ok(data.split_inclusive(|&b| b == b'\n').map(<[u8]>::to_vec).collect()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn already_applied(target: &Target, change: &[Hunk]) -> bool {
    change.first().is_some_and(|hunk| {
        let (old, new) = (hunk.side(Side::Old), hunk.side(Side::New));
        let start = hunk.new_start.saturating_sub(1);
        !target.fits(&old, hunk.old_start.saturating_sub(1)) && !new.is_empty() && target.fits(&new, start)
    })
}

fn choose(change: &Change, options: &Options) -> Option<String> {
    let names = match options.reverse {
        true => [&change.new, &change.old],
        false => [&change.old, &change.new],
    };
    let usable: Vec<String> = names
        .into_iter()
        .filter(|name| *name != NO_FILE)
        .filter_map(|name| stripped(name, options.strip))
        .collect();
    let existing = usable.iter().find(|path| Path::new(path).is_file());
    existing.or(usable.last()).cloned()
}

fn save(path: &str, contents: &[u8], removes: bool, options: &Options) -> io::Result<()> {
    if options.backup && Path::new(path).exists() {
        fs::copy(path, format!("{path}.orig"))?;
    }
    if removes && contents.is_empty() {
        return fs::remove_file(path);
    }
    if let Some(parent) = Path::new(path).parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, contents)
}

fn patch_file(tool: &mut Tool, change: Change, given: Option<&str>, options: &Options) {
    let Some(path) = given.map(str::to_string).or_else(|| choose(&change, options)) else {
        tool.warn(format!("{}: no usable file name", change.new));
        tool.status = TROUBLE;
        return;
    };
    let removes = match options.reverse {
        true => change.old == NO_FILE,
        false => change.new == NO_FILE,
    };
    let lines = match read_target(&path) {
        Ok(lines) => lines,
        Err(e) => {
            tool.fail(&path, &e);
            tool.status = TROUBLE;
            return;
        }
    };
    let hunks: Vec<Hunk> = match options.reverse {
        true => change.hunks.into_iter().map(Hunk::reversed).collect(),
        false => change.hunks,
    };
    let mut target = Target {
        lines,
        shift: 0,
        settled: 0,
    };
    if !options.quiet {
        println!("patching file {path}");
    }
    if already_applied(&target, &hunks) {
        tool.warn(format!("{path}: patch already applied or reversed"));
        if options.forward {
            return;
        }
    }
    let total = hunks.len();
    let mut rejected = Vec::new();
    for (at, hunk) in hunks.iter().enumerate() {
        match target.apply(hunk, options.fuzz) {
            Some((_, 0)) => {}
            Some((line, fuzz)) if !options.quiet => {
                println!("hunk #{} succeeded at {line} with fuzz {fuzz}", at + 1);
            }
            Some(_) => {}
            None => {
                println!("hunk #{} failed at {}", at + 1, hunk.old_start);
                hunk.print(&mut rejected);
                tool.status = tool.status.max(REJECTED);
            }
        }
    }
    if options.dry {
        return;
    }
    let saved = save(&path, &target.lines.concat(), removes && rejected.is_empty(), options).and_then(|()| {
        if rejected.is_empty() {
            return Ok(());
        }
        let mut text = format!("--- {path}\n+++ {path}\n").into_bytes();
        text.append(&mut rejected);
        println!("some of {total} hunks failed -- saving rejects to {path}.rej");
        fs::write(format!("{path}.rej"), text)
    });
    if let Err(e) = saved {
        tool.fail(&path, &e);
        tool.status = TROUBLE;
    }
}

fn number(flags: &Flags, option: char) -> Result<Option<usize>, ()> {
    flags.value(option).map(str::parse).transpose().map_err(drop)
}

pub fn patch(tool: &mut Tool, args: &[String]) -> Status {
    const USAGE: &str = "[-bCNRsu] [-d directory] [-F fuzz] [-i patch] [-p strip] [file [patch]]";
    let parsed = Flags::parse(args, "bCNRsud:F:i:p:").ok();
    let Some(flags) = parsed.filter(|flags| flags.operands.len() <= 2) else {
        return tool.usage(USAGE);
    };
    let (Ok(strip), Ok(fuzz)) = (number(&flags, 'p'), number(&flags, 'F')) else {
        return tool.usage(USAGE);
    };
    let options = Options {
        strip,
        fuzz: fuzz.unwrap_or(DEFAULT_FUZZ),
        reverse: flags.has('R'),
        dry: flags.has('C'),
        backup: flags.has('b'),
        forward: flags.has('N'),
        quiet: flags.has('s'),
    };
    let source = flags
        .value('i')
        .or(flags.operands.get(1).map(String::as_str))
        .unwrap_or("-");
    let data = match read_all(source) {
        Ok(data) => data,
        Err(e) => {
            tool.fail(source, &e);
            return TROUBLE;
        }
    };
    if let Some(directory) = flags.value('d')
        && let Err(e) = std::env::set_current_dir(directory)
    {
        tool.fail(directory, &e);
        return TROUBLE;
    }
    let mut reader = Reader::new(&data);
    let mut found = false;
    loop {
        match reader.change() {
            Ok(Some(change)) => {
                found = true;
                patch_file(tool, change, flags.operands.first().map(String::as_str), &options);
            }
            Ok(None) => break,
            Err(e) => {
                tool.warn(e);
                return TROUBLE;
            }
        }
    }
    if !found {
        tool.warn("no unified diff in the input");
        return TROUBLE;
    }
    tool.status
}
