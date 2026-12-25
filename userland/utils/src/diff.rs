use std::io::Write;

use crate::util::{Flags, Status, Tool, describe, output, read_all};

const SAME: Status = 0;
const DIFFERENT: Status = 1;
const TROUBLE: Status = 2;
const NO_NEWLINE: &[u8] = b"\n\\ No newline at end of file\n";
const DEFAULT_CONTEXT: usize = 3;
const USAGE: &str = "[-bqr] [-c | -C n | -e | -u | -U n] file1 file2";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Normal,
    Unified(usize),
    Context(usize),
    Ed,
    Brief,
}

#[derive(Clone, Copy)]
struct Change {
    old_start: usize,
    old_end: usize,
    new_start: usize,
    new_end: usize,
}

struct Options {
    style: Style,
    ignore_blanks: bool,
    recursive: bool,
}

fn squeezed(line: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len());
    let mut blank = false;
    for &b in line.strip_suffix(b"\n").unwrap_or(line) {
        match b == b' ' || b == b'\t' {
            true => blank = true,
            false => {
                if blank && !out.is_empty() {
                    out.push(b' ');
                }
                blank = false;
                out.push(b);
            }
        }
    }
    out
}

struct Round {
    first_k: isize,
    ends: Vec<usize>,
}

impl Round {
    fn end(&self, k: isize) -> usize {
        self.ends[(k - self.first_k) as usize]
    }
}

fn came_down(round: &Round, k: isize, d: isize) -> bool {
    k == -d || (k != d && round.end(k - 1) < round.end(k + 1))
}

fn shortest_edit(old: &[Vec<u8>], new: &[Vec<u8>]) -> Vec<(usize, usize)> {
    let (n, m) = (old.len(), new.len());
    let max = (n + m) as isize;
    let offset = max + 1;
    let mut ends = vec![0usize; 2 * max as usize + 3];
    let mut rounds: Vec<Round> = Vec::new();
    for d in 0..=max {
        let round = Round {
            first_k: -d - 1,
            ends: ends[(offset - d - 1) as usize..=(offset + d + 1) as usize].to_vec(),
        };
        let mut finished = false;
        for k in (-d..=d).step_by(2) {
            let mut x = match came_down(&round, k, d) {
                true => round.end(k + 1),
                false => round.end(k - 1) + 1,
            };
            let mut y = (x as isize - k) as usize;
            while x < n && y < m && old[x] == new[y] {
                x += 1;
                y += 1;
            }
            ends[(k + offset) as usize] = x;
            if x >= n && y >= m {
                finished = true;
                break;
            }
        }
        rounds.push(round);
        if finished {
            break;
        }
    }
    let mut matches = Vec::new();
    let (mut x, mut y) = (n as isize, m as isize);
    for (d, round) in rounds.iter().enumerate().rev() {
        let d = d as isize;
        let k = x - y;
        let previous_k = match came_down(round, k, d) {
            true => k + 1,
            false => k - 1,
        };
        let previous_x = round.end(previous_k) as isize;
        let previous_y = previous_x - previous_k;
        while x > previous_x && y > previous_y {
            x -= 1;
            y -= 1;
            matches.push((x as usize, y as usize));
        }
        x = previous_x;
        y = previous_y;
    }
    matches.reverse();
    matches
}

fn changes(old: &[Vec<u8>], new: &[Vec<u8>]) -> Vec<Change> {
    let mut out = Vec::new();
    let (mut x, mut y) = (0, 0);
    for (mx, my) in shortest_edit(old, new).into_iter().chain([(old.len(), new.len())]) {
        if mx > x || my > y {
            out.push(Change {
                old_start: x,
                old_end: mx,
                new_start: y,
                new_end: my,
            });
        }
        x = mx + 1;
        y = my + 1;
    }
    out
}

fn range(start: usize, end: usize) -> String {
    match end - start {
        0 => start.to_string(),
        1 => (start + 1).to_string(),
        _ => format!("{},{}", start + 1, end),
    }
}

fn whole_lines(data: &[u8]) -> Vec<&[u8]> {
    data.split_inclusive(|&b| b == b'\n').collect()
}

fn emit(out: &mut impl Write, marker: &str, line: &[u8]) {
    let _ = out.write_all(marker.as_bytes());
    let _ = out.write_all(line);
    if !line.ends_with(b"\n") {
        let _ = out.write_all(NO_NEWLINE);
    }
}

fn normal(out: &mut impl Write, all: &[Change], old: &[&[u8]], new: &[&[u8]]) {
    for c in all {
        let letter = match (c.old_start == c.old_end, c.new_start == c.new_end) {
            (true, _) => 'a',
            (_, true) => 'd',
            _ => 'c',
        };
        let left = match letter {
            'a' => c.old_start.to_string(),
            _ => range(c.old_start, c.old_end),
        };
        let right = match letter {
            'd' => c.new_start.to_string(),
            _ => range(c.new_start, c.new_end),
        };
        let _ = writeln!(out, "{left}{letter}{right}");
        old[c.old_start..c.old_end].iter().for_each(|l| emit(out, "< ", l));
        if letter == 'c' {
            let _ = writeln!(out, "---");
        }
        new[c.new_start..c.new_end].iter().for_each(|l| emit(out, "> ", l));
    }
}

fn ed_script(out: &mut impl Write, all: &[Change], new: &[&[u8]]) {
    for c in all.iter().rev() {
        match (c.old_start == c.old_end, c.new_start == c.new_end) {
            (true, _) => {
                let _ = writeln!(out, "{}a", c.old_start);
            }
            (_, true) => {
                let _ = writeln!(out, "{}d", range(c.old_start, c.old_end));
                continue;
            }
            _ => {
                let _ = writeln!(out, "{}c", range(c.old_start, c.old_end));
            }
        }
        for line in &new[c.new_start..c.new_end] {
            match *line == b".\n" {
                true => emit(out, "", b"..\n"),
                false => emit(out, "", line),
            }
        }
        let _ = writeln!(out, ".");
    }
}

fn hunks(all: &[Change], context: usize) -> Vec<Vec<Change>> {
    let mut groups: Vec<Vec<Change>> = Vec::new();
    for &c in all {
        match groups.last_mut() {
            Some(group) if c.old_start - group.last().map_or(0, |l| l.old_end) <= 2 * context => group.push(c),
            _ => groups.push(vec![c]),
        }
    }
    groups
}

fn hunk_bounds(group: &[Change], context: usize, old_len: usize, new_len: usize) -> (usize, usize, usize, usize) {
    let (first, last) = (group[0], group[group.len() - 1]);
    (
        first.old_start.saturating_sub(context),
        (last.old_end + context).min(old_len),
        first.new_start.saturating_sub(context),
        (last.new_end + context).min(new_len),
    )
}

fn unified_range(start: usize, end: usize) -> String {
    match end - start {
        0 => format!("{start},0"),
        1 => (start + 1).to_string(),
        n => format!("{},{n}", start + 1),
    }
}

fn unified(out: &mut impl Write, all: &[Change], old: &[&[u8]], new: &[&[u8]], context: usize) {
    for group in hunks(all, context) {
        let (old_from, old_to, new_from, new_to) = hunk_bounds(&group, context, old.len(), new.len());
        let _ = writeln!(
            out,
            "@@ -{} +{} @@",
            unified_range(old_from, old_to),
            unified_range(new_from, new_to)
        );
        let mut at = old_from;
        for c in &group {
            old[at..c.old_start].iter().for_each(|l| emit(out, " ", l));
            old[c.old_start..c.old_end].iter().for_each(|l| emit(out, "-", l));
            new[c.new_start..c.new_end].iter().for_each(|l| emit(out, "+", l));
            at = c.old_end;
        }
        old[at..old_to].iter().for_each(|l| emit(out, " ", l));
    }
}

fn context_side(out: &mut impl Write, group: &[Change], lines: &[&[u8]], from: usize, to: usize, old_side: bool) {
    let span = |c: &Change| match old_side {
        true => (c.old_start, c.old_end, c.new_start == c.new_end),
        false => (c.new_start, c.new_end, c.old_start == c.old_end),
    };
    if group.iter().all(|c| span(c).0 == span(c).1) {
        return;
    }
    let mut at = from;
    for c in group {
        let (start, end, alone) = span(c);
        lines[at..start].iter().for_each(|l| emit(out, "  ", l));
        let marker = match (alone, old_side) {
            (true, true) => "- ",
            (true, false) => "+ ",
            _ => "! ",
        };
        lines[start..end].iter().for_each(|l| emit(out, marker, l));
        at = end;
    }
    lines[at..to].iter().for_each(|l| emit(out, "  ", l));
}

fn context_range(start: usize, end: usize) -> String {
    match end.saturating_sub(start) {
        0 => start.to_string(),
        1 => end.to_string(),
        _ => format!("{},{}", start + 1, end),
    }
}

fn context(out: &mut impl Write, all: &[Change], old: &[&[u8]], new: &[&[u8]], lines_around: usize) {
    for group in hunks(all, lines_around) {
        let (old_from, old_to, new_from, new_to) = hunk_bounds(&group, lines_around, old.len(), new.len());
        let _ = writeln!(out, "***************");
        let _ = writeln!(out, "*** {} ****", context_range(old_from, old_to));
        context_side(out, &group, old, old_from, old_to, true);
        let _ = writeln!(out, "--- {} ----", context_range(new_from, new_to));
        context_side(out, &group, new, new_from, new_to, false);
    }
}

fn header(out: &mut impl Write, style: Style, first: &str, second: &str) {
    let (old_mark, new_mark) = match style {
        Style::Unified(_) => ("---", "+++"),
        Style::Context(_) => ("***", "---"),
        _ => return,
    };
    let _ = writeln!(out, "{old_mark} {first}");
    let _ = writeln!(out, "{new_mark} {second}");
}

fn compare_files(tool: &mut Tool, options: &Options, first: &str, second: &str, out: &mut impl Write) -> Status {
    let (a, b) = match (read_all(first), read_all(second)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(e), _) | (_, Err(e)) => {
            let path = if read_all(first).is_err() { first } else { second };
            eprintln!("{}: {path}: {}", tool.name, describe(&e));
            return TROUBLE;
        }
    };
    if a == b {
        return SAME;
    }
    let (old, new) = (whole_lines(&a), whole_lines(&b));
    let key = |l: &&[u8]| match options.ignore_blanks {
        true => squeezed(l),
        false => l.to_vec(),
    };
    let old_keys: Vec<Vec<u8>> = old.iter().map(key).collect();
    let new_keys: Vec<Vec<u8>> = new.iter().map(key).collect();
    let all = changes(&old_keys, &new_keys);
    if all.is_empty() {
        return SAME;
    }
    match options.style {
        Style::Brief => {
            let _ = writeln!(out, "Files {first} and {second} differ");
        }
        Style::Normal => normal(out, &all, &old, &new),
        Style::Ed => ed_script(out, &all, &new),
        Style::Unified(n) => {
            header(out, options.style, first, second);
            unified(out, &all, &old, &new, n);
        }
        Style::Context(n) => {
            header(out, options.style, first, second);
            context(out, &all, &old, &new, n);
        }
    }
    DIFFERENT
}

fn names_in(path: &str) -> std::io::Result<Vec<String>> {
    let mut names: Vec<String> = std::fs::read_dir(path)?
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect();
    names.sort();
    Ok(names)
}

fn compare_directories(tool: &mut Tool, options: &Options, first: &str, second: &str, out: &mut impl Write) -> Status {
    let (left, right) = match (names_in(first), names_in(second)) {
        (Ok(l), Ok(r)) => (l, r),
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("{}: {}", tool.name, describe(&e));
            return TROUBLE;
        }
    };
    let mut status = SAME;
    let mut all: Vec<&String> = left.iter().chain(right.iter()).collect();
    all.sort();
    all.dedup();
    for name in all {
        let (a, b) = (format!("{first}/{name}"), format!("{second}/{name}"));
        let found = (left.contains(name), right.contains(name));
        let result = match found {
            (true, false) => {
                let _ = writeln!(out, "Only in {first}: {name}");
                DIFFERENT
            }
            (false, _) => {
                let _ = writeln!(out, "Only in {second}: {name}");
                DIFFERENT
            }
            _ => compare(tool, options, &a, &b, out, true),
        };
        status = status.max(result);
    }
    status
}

fn compare(
    tool: &mut Tool,
    options: &Options,
    first: &str,
    second: &str,
    out: &mut impl Write,
    nested: bool,
) -> Status {
    let is_dir = |p: &str| std::fs::metadata(p).is_ok_and(|m| m.is_dir());
    match (is_dir(first), is_dir(second)) {
        (true, true) if options.recursive || !nested => compare_directories(tool, options, first, second, out),
        (true, true) => {
            let _ = writeln!(out, "Common subdirectories: {first} and {second}");
            SAME
        }
        (true, false) | (false, true) if nested => {
            let _ = writeln!(out, "File {first} and {second} are of different kinds");
            DIFFERENT
        }
        (true, false) => {
            let name = second.rsplit('/').next().unwrap_or(second);
            compare(tool, options, &format!("{first}/{name}"), second, out, nested)
        }
        (false, true) => {
            let name = first.rsplit('/').next().unwrap_or(first);
            compare(tool, options, first, &format!("{second}/{name}"), out, nested)
        }
        (false, false) => {
            let mut found = Vec::new();
            let status = compare_files(tool, options, first, second, &mut found);
            if nested && status == DIFFERENT && options.style != Style::Brief {
                let _ = writeln!(out, "diff {first} {second}");
            }
            let _ = out.write_all(&found);
            status
        }
    }
}

fn lines_option(tool: &mut Tool, value: Option<&str>) -> Option<usize> {
    match value.map(str::parse::<usize>) {
        None => Some(DEFAULT_CONTEXT),
        Some(Ok(n)) => Some(n),
        Some(Err(_)) => {
            tool.usage(USAGE);
            None
        }
    }
}

pub fn diff(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "bcC:equU:r") {
        Ok(f) if f.operands.len() == 2 => f,
        Ok(_) => return tool.usage(USAGE),
        Err(e) => {
            tool.warn(e);
            return tool.usage(USAGE);
        }
    };
    let style = if flags.has('q') {
        Style::Brief
    } else if flags.has('u') || flags.has('U') {
        let Some(n) = lines_option(tool, flags.value('U')) else {
            return TROUBLE;
        };
        Style::Unified(n)
    } else if flags.has('c') || flags.has('C') {
        let Some(n) = lines_option(tool, flags.value('C')) else {
            return TROUBLE;
        };
        Style::Context(n)
    } else if flags.has('e') {
        Style::Ed
    } else {
        Style::Normal
    };
    let options = Options {
        style,
        ignore_blanks: flags.has('b'),
        recursive: flags.has('r'),
    };
    let mut out = output();
    let status = compare(tool, &options, &flags.operands[0], &flags.operands[1], &mut out, false);
    let _ = out.flush();
    status
}
