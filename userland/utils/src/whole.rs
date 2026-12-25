use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::util::{Flags, Status, Tool, finish, inputs, open_input, output, read_all};

const DIFFERENT: Status = 1;
const TROUBLE: Status = 2;
const SPLIT_LINES: usize = 1000;
const CRC_POLYNOMIAL: u32 = 0x04c1_1db7;
const STAT_BLOCK: u64 = 512;

const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < table.len() {
        let mut value = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            let carry = value >> 31 != 0;
            value <<= 1;
            if carry {
                value ^= CRC_POLYNOMIAL;
            }
            bit += 1;
        }
        table[i] = value;
        i += 1;
    }
    table
};

fn crc_step(crc: u32, byte: u8) -> u32 {
    crc << 8 ^ CRC_TABLE[usize::from((crc >> 24) as u8 ^ byte)]
}

fn checksum(input: &mut dyn Read) -> io::Result<(u32, u64)> {
    let mut buffer = vec![0; 16 * 1024];
    let (mut crc, mut total) = (0, 0u64);
    loop {
        let got = input.read(&mut buffer)?;
        if got == 0 {
            break;
        }
        crc = buffer[..got].iter().fold(crc, |crc, &byte| crc_step(crc, byte));
        total += got as u64;
    }
    let mut left = total;
    while left > 0 {
        crc = crc_step(crc, left as u8);
        left >>= 8;
    }
    Ok((!crc, total))
}

pub fn cksum(tool: &mut Tool, args: &[String]) -> Status {
    let mut out = output();
    for path in inputs(args) {
        let summed = open_input(&path).and_then(|mut input| checksum(&mut input));
        let _ = match summed {
            Ok((crc, total)) if args.is_empty() => writeln!(out, "{crc} {total}"),
            Ok((crc, total)) => writeln!(out, "{crc} {total} {path}"),
            Err(e) => {
                tool.fail(&path, &e);
                Ok(())
            }
        };
    }
    finish(&mut out, tool)
}

pub fn cmp(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "ls") {
        Ok(flags) if flags.operands.len() == 2 => flags,
        _ => return tool.usage("[-l | -s] file1 file2"),
    };
    let mut contents = Vec::new();
    for path in &flags.operands {
        match read_all(path) {
            Ok(data) => contents.push(data),
            Err(e) => {
                if !flags.has('s') {
                    tool.fail(path, &e);
                }
                return TROUBLE;
            }
        }
    }
    let [left, right] = [&contents[0], &contents[1]];
    let [first, second] = [&flags.operands[0], &flags.operands[1]];
    let mut differing = left.iter().zip(right).enumerate().filter(|(_, (a, b))| a != b);
    let mut out = output();
    if flags.has('l') {
        let mut found = false;
        for (at, (a, b)) in differing.by_ref() {
            let _ = writeln!(out, "{} {a:o} {b:o}", at + 1);
            found = true;
        }
        if found && left.len() == right.len() {
            finish(&mut out, tool);
            return DIFFERENT;
        }
    } else if let Some((at, _)) = differing.next() {
        if !flags.has('s') {
            let line = left[..at].iter().filter(|&&b| b == b'\n').count() + 1;
            let _ = writeln!(out, "{first} {second} differ: char {}, line {line}", at + 1);
        }
        finish(&mut out, tool);
        return DIFFERENT;
    }
    finish(&mut out, tool);
    if left.len() == right.len() {
        return 0;
    }
    if !flags.has('s') {
        let shorter = if left.len() < right.len() { first } else { second };
        eprintln!("cmp: EOF on {shorter}");
    }
    DIFFERENT
}

fn suffix(mut index: usize, letters: usize) -> Option<String> {
    let mut out = vec![b'a'; letters];
    for letter in out.iter_mut().rev() {
        *letter = b'a' + (index % 26) as u8;
        index /= 26;
    }
    (index == 0).then(|| String::from_utf8_lossy(&out).into_owned())
}

fn size(text: &str) -> Option<usize> {
    let (digits, unit) = match text.as_bytes().last()? {
        b'k' | b'K' => (&text[..text.len() - 1], 1 << 10),
        b'm' | b'M' => (&text[..text.len() - 1], 1 << 20),
        _ => (text, 1),
    };
    digits.parse::<usize>().ok()?.checked_mul(unit).filter(|&n| n > 0)
}

struct Pieces<'a> {
    prefix: &'a str,
    letters: usize,
    made: usize,
}

impl Pieces<'_> {
    fn next(&mut self) -> io::Result<BufWriter<File>> {
        let ending = suffix(self.made, self.letters).ok_or(io::ErrorKind::QuotaExceeded)?;
        self.made += 1;
        File::create(format!("{}{ending}", self.prefix)).map(BufWriter::new)
    }
}

fn split_lines(input: &mut impl io::BufRead, lines: usize, pieces: &mut Pieces) -> io::Result<()> {
    let mut line = Vec::new();
    let mut piece = None;
    let mut written = 0;
    while input.read_until(b'\n', &mut line)? > 0 {
        if written % lines == 0 {
            piece.replace(pieces.next()?).map_or(Ok(()), |mut done| done.flush())?;
        }
        if let Some(piece) = &mut piece {
            piece.write_all(&line)?;
        }
        written += 1;
        line.clear();
    }
    piece.map_or(Ok(()), |mut last| last.flush())
}

fn split_bytes(input: &mut impl io::BufRead, bytes: usize, pieces: &mut Pieces) -> io::Result<()> {
    while !input.fill_buf()?.is_empty() {
        let mut piece = pieces.next()?;
        io::copy(&mut input.by_ref().take(bytes as u64), &mut piece)?;
        piece.flush()?;
    }
    Ok(())
}

pub fn split(tool: &mut Tool, args: &[String]) -> Status {
    const USAGE: &str = "[-a letters] [-b bytes[k|m] | -l lines] [file [prefix]]";
    let flags = match Flags::parse(args, "a:b:l:") {
        Ok(flags) if flags.operands.len() <= 2 => flags,
        _ => return tool.usage(USAGE),
    };
    let given = |option, default| flags.value(option).map_or(Some(default), size);
    let (Some(letters), Some(lines), Some(bytes)) = (given('a', 2), given('l', SPLIT_LINES), given('b', 1)) else {
        return tool.usage(USAGE);
    };
    let path = flags.operands.first().map_or("-", String::as_str);
    let mut pieces = Pieces {
        prefix: flags.operands.get(1).map_or("x", String::as_str),
        letters,
        made: 0,
    };
    let done = open_input(path).and_then(|mut input| match flags.has('b') {
        true => split_bytes(&mut input, bytes, &mut pieces),
        false => split_lines(&mut input, lines, &mut pieces),
    });
    if let Err(e) = done {
        tool.fail(path, &e);
    }
    tool.status
}

pub fn tsort(tool: &mut Tool, args: &[String]) -> Status {
    let path = args.first().map_or("-", String::as_str);
    let data = match read_all(path) {
        Ok(data) => String::from_utf8_lossy(&data).into_owned(),
        Err(e) => {
            tool.fail(path, &e);
            return tool.status;
        }
    };
    let words: Vec<&str> = data.split_whitespace().collect();
    if !words.len().is_multiple_of(2) {
        tool.warn("odd number of items");
        return tool.status;
    }
    let mut waiting: BTreeMap<&str, usize> = BTreeMap::new();
    let mut after: BTreeMap<&str, HashSet<&str>> = BTreeMap::new();
    for &[first, second] in words.as_chunks().0 {
        waiting.entry(first).or_default();
        waiting.entry(second).or_default();
        if first != second && after.entry(first).or_default().insert(second) {
            *waiting.entry(second).or_default() += 1;
        }
    }
    let mut out = output();
    while !waiting.is_empty() {
        let free = waiting.iter().find(|(_, count)| **count == 0).map(|(name, _)| *name);
        let next = free.or_else(|| {
            tool.warn("cycle in data");
            waiting.keys().next().copied()
        });
        let Some(next) = next else { break };
        waiting.remove(next);
        for follower in after.remove(next).into_iter().flatten() {
            if let Some(count) = waiting.get_mut(follower) {
                *count = count.saturating_sub(1);
            }
        }
        let _ = writeln!(out, "{next}");
    }
    finish(&mut out, tool)
}

struct Usage<'a, W: Write> {
    flags: &'a Flags,
    seen: HashSet<(u64, u64)>,
    out: W,
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    match unit > 0 && value < 10.0 {
        true => format!("{value:.1}{}", UNITS[unit]),
        false => format!("{value:.0}{}", UNITS[unit]),
    }
}

impl<W: Write> Usage<'_, W> {
    fn report(&mut self, blocks: u64, path: &Path) {
        let shown = match (self.flags.has('h'), self.flags.has('k')) {
            (true, _) => human(blocks * STAT_BLOCK),
            (_, true) => blocks.div_ceil(1024 / STAT_BLOCK).to_string(),
            _ => blocks.to_string(),
        };
        let _ = writeln!(self.out, "{shown}\t{}", path.display());
    }

    fn measure(&mut self, tool: &mut Tool, path: &Path, named: bool) -> u64 {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) => {
                tool.fail(&path.to_string_lossy(), &e);
                return 0;
            }
        };
        if meta.nlink() > 1 && !meta.is_dir() && !self.seen.insert((meta.dev(), meta.ino())) {
            return 0;
        }
        let mut blocks = meta.blocks();
        if meta.is_dir() {
            match fs::read_dir(path) {
                Ok(entries) => {
                    for entry in entries.flatten() {
                        blocks += self.measure(tool, &entry.path(), false);
                    }
                }
                Err(e) => tool.fail(&path.to_string_lossy(), &e),
            }
        }
        if named || (!self.flags.has('s') && (meta.is_dir() || self.flags.has('a'))) {
            self.report(blocks, path);
        }
        blocks
    }
}

pub fn du(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "ahks") {
        Ok(flags) if !(flags.has('a') && flags.has('s')) => flags,
        _ => return tool.usage("[-a | -s] [-h | -k] [file ...]"),
    };
    let mut usage = Usage {
        flags: &flags,
        seen: HashSet::new(),
        out: output(),
    };
    match flags.operands.is_empty() {
        true => {
            usage.measure(tool, Path::new("."), true);
        }
        false => {
            for path in &flags.operands {
                usage.measure(tool, Path::new(path), true);
            }
        }
    }
    finish(&mut usage.out, tool)
}
