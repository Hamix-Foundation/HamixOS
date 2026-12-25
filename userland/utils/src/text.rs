use std::fs::File;
use std::io::{self, BufRead, Read, Write};

use crate::regex::Regex;
use crate::util::{Flags, Status, Tool, finish, inputs, lines, open_input, output, read_all};

fn parse(tool: &mut Tool, args: &[String], spec: &str, usage: &str) -> Option<Flags> {
    match Flags::parse(args, spec) {
        Ok(f) => Some(f),
        Err(e) => {
            tool.warn(e);
            tool.usage(usage);
            None
        }
    }
}

fn count_option(tool: &mut Tool, value: Option<&str>, default: usize) -> Option<usize> {
    match value {
        None => Some(default),
        Some(v) => match v.trim_start_matches('+').parse() {
            Ok(n) => Some(n),
            Err(_) => {
                tool.warn(format!("{v}: illegal line count"));
                None
            }
        },
    }
}

pub fn cat(tool: &mut Tool, args: &[String]) -> Status {
    let Some(flags) = parse(tool, args, "nub", "[-bnu] [file ...]") else {
        return 2;
    };
    let mut out = output();
    let number = flags.has('n') || flags.has('b');
    let mut line_number = 0u64;
    let mut at_start = true;
    for path in inputs(&flags.operands) {
        let mut input = match open_input(&path) {
            Ok(i) => i,
            Err(e) => {
                tool.fail(&path, &e);
                continue;
            }
        };
        if !number {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                match input.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if out.write_all(&buf[..n]).is_err() {
                            return finish(&mut out, tool);
                        }
                        if flags.has('u') {
                            let _ = out.flush();
                        }
                    }
                    Err(e) => {
                        tool.fail(&path, &e);
                        break;
                    }
                }
            }
            continue;
        }
        let mut line = Vec::new();
        while let Ok(n) = input.read_until(b'\n', &mut line) {
            if n == 0 {
                break;
            }
            let blank = line == b"\n";
            if at_start && !(flags.has('b') && blank) {
                line_number += 1;
                let _ = write!(out, "{line_number:>6}\t");
            }
            at_start = line.ends_with(b"\n");
            if out.write_all(&line).is_err() {
                return finish(&mut out, tool);
            }
            line.clear();
        }
    }
    finish(&mut out, tool)
}

pub fn head(tool: &mut Tool, args: &[String]) -> Status {
    let Some(flags) = parse(tool, args, "n:c:", "[-n lines | -c bytes] [file ...]") else {
        return 2;
    };
    let Some(count) = count_option(tool, flags.value('n'), 10) else {
        return 1;
    };
    let bytes = flags.value('c').and_then(|c| c.parse::<usize>().ok());
    let mut out = output();
    let files = inputs(&flags.operands);
    for (i, path) in files.iter().enumerate() {
        let mut input = match open_input(path) {
            Ok(input) => input,
            Err(e) => {
                tool.fail(path, &e);
                continue;
            }
        };
        if files.len() > 1 {
            let _ = writeln!(out, "{}==> {path} <==", if i > 0 { "\n" } else { "" });
        }
        if let Some(limit) = bytes {
            let mut data = Vec::new();
            let _ = input.take(limit as u64).read_to_end(&mut data);
            let _ = out.write_all(&data);
            continue;
        }
        let mut line = Vec::new();
        for _ in 0..count {
            line.clear();
            match input.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if out.write_all(&line).is_err() {
                        return finish(&mut out, tool);
                    }
                }
            }
        }
    }
    finish(&mut out, tool)
}

pub fn tail(tool: &mut Tool, args: &[String]) -> Status {
    let Some(flags) = parse(tool, args, "n:c:", "[-n lines | -c bytes] [file ...]") else {
        return 2;
    };
    let from_start = flags.value('n').is_some_and(|v| v.starts_with('+'));
    let Some(count) = count_option(tool, flags.value('n'), 10) else {
        return 1;
    };
    let mut out = output();
    let files = inputs(&flags.operands);
    for (i, path) in files.iter().enumerate() {
        let data = match read_all(path) {
            Ok(d) => d,
            Err(e) => {
                tool.fail(path, &e);
                continue;
            }
        };
        if files.len() > 1 {
            let _ = writeln!(out, "{}==> {path} <==", if i > 0 { "\n" } else { "" });
        }
        if let Some(c) = flags.value('c').and_then(|c| c.parse::<usize>().ok()) {
            let _ = out.write_all(&data[data.len().saturating_sub(c)..]);
            continue;
        }
        let all = lines(&data);
        let start = match from_start {
            true => count.saturating_sub(1).min(all.len()),
            false => all.len().saturating_sub(count),
        };
        for line in &all[start..] {
            let _ = out.write_all(line);
            let _ = out.write_all(b"\n");
        }
    }
    finish(&mut out, tool)
}

pub fn wc(tool: &mut Tool, args: &[String]) -> Status {
    let Some(flags) = parse(tool, args, "lwcm", "[-clmw] [file ...]") else {
        return 2;
    };
    let none = !(flags.has('l') || flags.has('w') || flags.has('c') || flags.has('m'));
    let mut out = output();
    let mut totals = [0usize; 3];
    let files = inputs(&flags.operands);
    for path in &files {
        let data = match read_all(path) {
            Ok(d) => d,
            Err(e) => {
                tool.fail(path, &e);
                continue;
            }
        };
        let counts = [
            data.iter().filter(|&&b| b == b'\n').count(),
            data.split(|b| b.is_ascii_whitespace())
                .filter(|w| !w.is_empty())
                .count(),
            match flags.has('m') {
                true => String::from_utf8_lossy(&data).chars().count(),
                false => data.len(),
            },
        ];
        for (t, c) in totals.iter_mut().zip(counts) {
            *t += c;
        }
        let _ = writeln!(out, "{}", wc_line(&flags, none, counts, path));
    }
    if files.len() > 1 {
        let _ = writeln!(out, "{}", wc_line(&flags, none, totals, "total"));
    }
    finish(&mut out, tool)
}

fn wc_line(flags: &Flags, none: bool, counts: [usize; 3], path: &str) -> String {
    let mut line = String::new();
    for (letter, count) in [('l', counts[0]), ('w', counts[1]), ('c', counts[2])] {
        let shown = none || flags.has(letter) || (letter == 'c' && flags.has('m'));
        if shown {
            line.push_str(&format!(" {count:>7}"));
        }
    }
    if path != "-" {
        line.push(' ');
        line.push_str(path);
    }
    line
}

fn sort_key(line: &[u8], flags: &Flags) -> Vec<u8> {
    let mut key = line.to_vec();
    if let Some(field) = flags
        .value('k')
        .and_then(|k| k.split(',').next())
        .and_then(|f| f.parse::<usize>().ok())
    {
        let separator = flags.value('t').and_then(|t| t.bytes().next());
        let fields: Vec<&[u8]> = match separator {
            Some(s) => line.split(|&b| b == s).collect(),
            None => line
                .split(|b| b.is_ascii_whitespace())
                .filter(|f| !f.is_empty())
                .collect(),
        };
        key = fields
            .get(field.saturating_sub(1))
            .map_or_else(Vec::new, |f| f.to_vec());
    }
    if flags.has('b') {
        let skip = key.iter().take_while(|b| b.is_ascii_whitespace()).count();
        key.drain(..skip);
    }
    if flags.has('f') {
        key.make_ascii_lowercase();
    }
    key
}

fn numeric(key: &[u8]) -> f64 {
    let text = String::from_utf8_lossy(key);
    let text = text.trim();
    let end = text
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || (i == 0 && c == '-')))
        .map_or(text.len(), |(i, _)| i);
    text[..end].parse().unwrap_or(0.0)
}

pub fn sort(tool: &mut Tool, args: &[String]) -> Status {
    let Some(flags) = parse(
        tool,
        args,
        "nrufbk:t:o:",
        "[-bfnru] [-k field] [-t char] [-o output] [file ...]",
    ) else {
        return 2;
    };
    let mut data = Vec::new();
    for path in inputs(&flags.operands) {
        match read_all(&path) {
            Ok(d) => {
                data.extend_from_slice(&d);
                if !data.is_empty() && !data.ends_with(b"\n") {
                    data.push(b'\n');
                }
            }
            Err(e) => tool.fail(&path, &e),
        }
    }
    let mut all: Vec<(Vec<u8>, &[u8])> = lines(&data).into_iter().map(|l| (sort_key(l, &flags), l)).collect();
    match flags.has('n') {
        true => all.sort_by(|a, b| numeric(&a.0).total_cmp(&numeric(&b.0)).then_with(|| a.1.cmp(b.1))),
        false => all.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1))),
    }
    if flags.has('r') {
        all.reverse();
    }
    if flags.has('u') {
        all.dedup_by(|a, b| a.0 == b.0);
    }
    let mut text = Vec::new();
    for (_, line) in all {
        text.extend_from_slice(line);
        text.push(b'\n');
    }
    match flags.value('o') {
        Some(path) => {
            if let Err(e) = std::fs::write(path, &text) {
                tool.fail(path, &e);
            }
            tool.status
        }
        None => {
            let mut out = output();
            let _ = out.write_all(&text);
            finish(&mut out, tool)
        }
    }
}

pub fn uniq(tool: &mut Tool, args: &[String]) -> Status {
    let Some(flags) = parse(tool, args, "cdui", "[-cdiu] [input [output]]") else {
        return 2;
    };
    let input = flags.operands.first().cloned().unwrap_or_else(|| "-".into());
    let data = match read_all(&input) {
        Ok(d) => d,
        Err(e) => {
            tool.fail(&input, &e);
            return 1;
        }
    };
    let same = |a: &[u8], b: &[u8]| match flags.has('i') {
        true => a.eq_ignore_ascii_case(b),
        false => a == b,
    };
    let mut groups: Vec<(&[u8], usize)> = Vec::new();
    for line in lines(&data) {
        match groups.last_mut() {
            Some((last, n)) if same(last, line) => *n += 1,
            _ => groups.push((line, 1)),
        }
    }
    let mut text = Vec::new();
    for (line, n) in groups {
        if (flags.has('d') && n < 2) || (flags.has('u') && n > 1) {
            continue;
        }
        if flags.has('c') {
            text.extend_from_slice(format!("{n:>4} ").as_bytes());
        }
        text.extend_from_slice(line);
        text.push(b'\n');
    }
    match flags.operands.get(1) {
        Some(path) => {
            if let Err(e) = std::fs::write(path, &text) {
                tool.fail(path, &e);
            }
            tool.status
        }
        None => {
            let mut out = output();
            let _ = out.write_all(&text);
            finish(&mut out, tool)
        }
    }
}

fn ranges(spec: &str) -> Option<Vec<(usize, usize)>> {
    spec.split(',')
        .map(|part| {
            let (lo, hi) = match part.split_once('-') {
                Some((lo, hi)) => (
                    if lo.is_empty() { 1 } else { lo.parse().ok()? },
                    if hi.is_empty() { usize::MAX } else { hi.parse().ok()? },
                ),
                None => {
                    let n = part.parse().ok()?;
                    (n, n)
                }
            };
            (lo > 0 && lo <= hi).then_some((lo, hi))
        })
        .collect()
}

pub fn cut(tool: &mut Tool, args: &[String]) -> Status {
    let Some(flags) = parse(
        tool,
        args,
        "b:c:f:d:s",
        "-b list | -c list | -f list [-d delim] [-s] [file ...]",
    ) else {
        return 2;
    };
    let (spec, by_field) = match (flags.value('f'), flags.value('c').or(flags.value('b'))) {
        (Some(f), _) => (f, true),
        (None, Some(c)) => (c, false),
        _ => return tool.usage("-b list | -c list | -f list [-d delim] [-s] [file ...]"),
    };
    let Some(wanted) = ranges(spec) else {
        tool.warn(format!("{spec}: bad list"));
        return 1;
    };
    let keep = |i: usize| wanted.iter().any(|&(lo, hi)| (lo..=hi).contains(&i));
    let delimiter = flags.value('d').and_then(|d| d.chars().next()).unwrap_or('\t');
    let mut out = output();
    for path in inputs(&flags.operands) {
        let data = match read_all(&path) {
            Ok(d) => d,
            Err(e) => {
                tool.fail(&path, &e);
                continue;
            }
        };
        for line in lines(&data) {
            let text = String::from_utf8_lossy(line);
            let result: String = match by_field {
                true if !text.contains(delimiter) => match flags.has('s') {
                    true => continue,
                    false => text.into_owned(),
                },
                true => text
                    .split(delimiter)
                    .enumerate()
                    .filter(|(i, _)| keep(i + 1))
                    .map(|(_, f)| f)
                    .collect::<Vec<_>>()
                    .join(&delimiter.to_string()),
                false => text
                    .chars()
                    .enumerate()
                    .filter(|(i, _)| keep(i + 1))
                    .map(|(_, c)| c)
                    .collect(),
            };
            let _ = writeln!(out, "{result}");
        }
    }
    finish(&mut out, tool)
}

fn expand_set(spec: &str) -> Vec<char> {
    let mut raw = Vec::new();
    let mut chars = spec.chars().peekable();
    while let Some(c) = chars.next() {
        raw.push(match c {
            '\\' => match chars.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some('\\') | None => '\\',
                Some(other) => other,
            },
            c => c,
        });
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == '[' && raw.get(i + 1) == Some(&':') {
            let rest: String = raw[i + 2..].iter().collect();
            if let Some(end) = rest.find(":]") {
                let name = &rest[..end];
                out.extend((0u8..128).map(char::from).filter(|&c| match name {
                    "lower" => c.is_ascii_lowercase(),
                    "upper" => c.is_ascii_uppercase(),
                    "digit" => c.is_ascii_digit(),
                    "alpha" => c.is_ascii_alphabetic(),
                    "alnum" => c.is_ascii_alphanumeric(),
                    "space" => c.is_ascii_whitespace(),
                    "punct" => c.is_ascii_punctuation(),
                    _ => false,
                }));
                i += 2 + name.chars().count() + 2;
                continue;
            }
        }
        if raw.get(i + 1) == Some(&'-') && i + 2 < raw.len() {
            out.extend(raw[i]..=raw[i + 2]);
            i += 3;
            continue;
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

pub fn tr(tool: &mut Tool, args: &[String]) -> Status {
    let Some(flags) = parse(tool, args, "dsc", "[-cds] set1 [set2]") else {
        return 2;
    };
    let Some(first) = flags.operands.first() else {
        return tool.usage("[-cds] set1 [set2]");
    };
    let set1 = expand_set(first);
    let set2 = flags.operands.get(1).map(|s| expand_set(s)).unwrap_or_default();
    let in_set1 = |c: char| set1.contains(&c) != flags.has('c');
    let mut data = String::new();
    if let Err(e) = io::stdin().read_to_string(&mut data) {
        tool.fail("stdin", &e);
        return 1;
    }
    let mut out = String::with_capacity(data.len());
    let mut last: Option<char> = None;
    for c in data.chars() {
        let mapped = if flags.has('d') {
            if in_set1(c) {
                continue;
            }
            c
        } else if !set2.is_empty() && in_set1(c) {
            let at = set1.iter().position(|&s| s == c).unwrap_or(set1.len());
            *set2.get(at).or(set2.last()).unwrap_or(&c)
        } else {
            c
        };
        let squeeze_set = if flags.has('d') || set2.is_empty() {
            &set1
        } else {
            &set2
        };
        if flags.has('s') && last == Some(mapped) && squeeze_set.contains(&mapped) {
            continue;
        }
        last = Some(mapped);
        out.push(mapped);
    }
    let mut writer = output();
    let _ = writer.write_all(out.as_bytes());
    finish(&mut writer, tool)
}

pub fn tee(tool: &mut Tool, args: &[String]) -> Status {
    let Some(flags) = parse(tool, args, "ai", "[-ai] [file ...]") else {
        return 2;
    };
    let mut files: Vec<(String, File)> = Vec::new();
    for path in &flags.operands {
        let opened = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .append(flags.has('a'))
            .truncate(!flags.has('a'))
            .open(path);
        match opened {
            Ok(f) => files.push((path.clone(), f)),
            Err(e) => tool.fail(path, &e),
        }
    }
    let mut buf = vec![0u8; 16 * 1024];
    let mut stdin = io::stdin();
    let mut stdout = io::stdout();
    loop {
        let n = match stdin.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                tool.fail("stdin", &e);
                break;
            }
        };
        let _ = stdout.write_all(&buf[..n]);
        let _ = stdout.flush();
        for (path, f) in &mut files {
            if let Err(e) = f.write_all(&buf[..n]) {
                eprintln!("tee: {path}: {}", crate::util::describe(&e));
            }
        }
    }
    tool.status
}

type Matcher = Box<dyn Fn(&str) -> bool>;

pub fn grep(tool: &mut Tool, args: &[String]) -> Status {
    let Some(flags) = parse(
        tool,
        args,
        "EFivcxlnqshHe:",
        "[-EFHchilnqsvx] [-e pattern] [pattern] [file ...]",
    ) else {
        return 2;
    };
    let mut operands = flags.operands.clone();
    let patterns: Vec<String> = match flags.values('e') {
        [] if operands.is_empty() => return tool.usage("[-EFHchilnqsvx] [-e pattern] [pattern] [file ...]"),
        [] => operands.remove(0).split('\n').map(str::to_string).collect(),
        given => given.iter().flat_map(|p| p.split('\n').map(str::to_string)).collect(),
    };
    let fold = flags.has('i');
    let whole = flags.has('x');
    let matchers: Vec<Matcher> = match flags.has('F') {
        true => patterns
            .iter()
            .map(|p| {
                let p = if fold { p.to_lowercase() } else { p.clone() };
                Box::new(move |line: &str| {
                    let line = if fold { line.to_lowercase() } else { line.to_string() };
                    if whole { line == p } else { line.contains(&p) }
                }) as Matcher
            })
            .collect(),
        false => {
            let mut compiled = Vec::new();
            for p in &patterns {
                match Regex::new(p, flags.has('E'), fold) {
                    Ok(r) => compiled.push(Box::new(move |line: &str| r.find(line, whole)) as Matcher),
                    Err(e) => {
                        tool.warn(format!("{p}: {e}"));
                        return 2;
                    }
                }
            }
            compiled
        }
    };
    let files = inputs(&operands);
    let names = (files.len() > 1 || flags.has('H')) && !flags.has('h');
    let mut out = output();
    let mut found = false;
    for path in &files {
        let data = match read_all(path) {
            Ok(d) => d,
            Err(e) => {
                if !flags.has('s') {
                    tool.fail(path, &e);
                }
                tool.status = 2;
                continue;
            }
        };
        let shown = if path == "-" { "(standard input)" } else { path.as_str() };
        let mut count = 0;
        for (number, line) in lines(&data).into_iter().enumerate() {
            let text = String::from_utf8_lossy(line);
            if matchers.iter().any(|m| m(&text)) == flags.has('v') {
                continue;
            }
            count += 1;
            found = true;
            if flags.has('q') {
                return 0;
            }
            if flags.has('l') {
                let _ = writeln!(out, "{shown}");
                break;
            }
            if flags.has('c') {
                continue;
            }
            if names {
                let _ = write!(out, "{shown}:");
            }
            if flags.has('n') {
                let _ = write!(out, "{}:", number + 1);
            }
            let _ = out.write_all(line);
            let _ = out.write_all(b"\n");
        }
        if flags.has('c') {
            match names {
                true => {
                    let _ = writeln!(out, "{shown}:{count}");
                }
                false => {
                    let _ = writeln!(out, "{count}");
                }
            }
        }
    }
    let flushed = finish(&mut out, tool);
    match (tool.status, found) {
        (2, _) => 2,
        (_, true) if flushed == 0 => 0,
        _ => 1,
    }
}
