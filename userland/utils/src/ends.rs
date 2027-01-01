use std::fs::File;
use std::io::{self, BufRead, ErrorKind, Read, Seek, SeekFrom, Write};
use std::time::Duration;

use crate::util::{Flags, Output, Status, Tool, finish, inputs, open_input, output};

const HEAD_USAGE: &str = "[-count | -n lines | -c bytes] [file ...]";
const TAIL_USAGE: &str = "[-f] [-count | -n [+]lines | -c [+]bytes] [file ...]";
const TYPICAL_COUNT: u64 = 10;
const BLOCK: usize = 64 * 1024;
const FOLLOW_PAUSE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Lines,
    Bytes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Amount {
    unit: Unit,
    count: u64,
    from_start: bool,
}

fn modern(args: &[String], takes_value: &str) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len() + 1);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let Some(letters) = arg.strip_prefix('-').filter(|l| !l.is_empty() && *l != "-") else {
            out.push(arg.clone());
            break;
        };
        let digits = letters.len() - letters.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 {
            out.push(arg.clone());
            let wants_value = letters.chars().last().is_some_and(|c| takes_value.contains(c));
            let is_attached = letters.chars().position(|c| takes_value.contains(c)) != Some(letters.len() - 1);
            if wants_value && !is_attached {
                out.extend(rest.next().cloned());
            }
            continue;
        }
        out.extend([String::from("-n"), letters[..digits].to_string()]);
        if digits < letters.len() {
            out.push(format!("-{}", &letters[digits..]));
        }
    }
    out.extend(rest.cloned());
    out
}

fn amount(flags: &Flags) -> Result<Amount, String> {
    let (unit, text) = match (flags.value('c'), flags.value('n')) {
        (Some(_), Some(_)) => return Err("-c and -n cannot be used together".into()),
        (Some(text), None) => (Unit::Bytes, text),
        (None, Some(text)) => (Unit::Lines, text),
        (None, None) => {
            return Ok(Amount {
                unit: Unit::Lines,
                count: TYPICAL_COUNT,
                from_start: false,
            });
        }
    };
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    let count = match digits.bytes().all(|b| b.is_ascii_digit()) {
        true => digits.parse().ok(),
        false => None,
    };
    Ok(Amount {
        unit,
        count: count.ok_or_else(|| format!("{text}: illegal count"))?,
        from_start: text.starts_with('+'),
    })
}

fn options(tool: &mut Tool, args: &[String], spec: &str, usage: &str) -> Option<(Flags, Amount)> {
    let parsed = Flags::parse(&modern(args, "cn"), spec).and_then(|flags| amount(&flags).map(|amount| (flags, amount)));
    parsed
        .inspect_err(|e| {
            tool.warn(e);
            tool.usage(usage);
        })
        .ok()
}

fn copy_lines(input: &mut dyn BufRead, out: &mut dyn Write, count: u64) -> io::Result<()> {
    for _ in 0..count {
        loop {
            let data = match input.fill_buf() {
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                data => data?,
            };
            if data.is_empty() {
                return Ok(());
            }
            let end = data.iter().position(|&b| b == b'\n').map(|at| at + 1);
            let taken = end.unwrap_or(data.len());
            out.write_all(&data[..taken])?;
            input.consume(taken);
            if end.is_some() {
                break;
            }
        }
    }
    Ok(())
}

fn copy_start(input: &mut dyn BufRead, out: &mut dyn Write, amount: Amount) -> io::Result<()> {
    match amount.unit {
        Unit::Lines => copy_lines(input, out, amount.count),
        Unit::Bytes => io::copy(&mut input.take(amount.count), out).map(drop),
    }
}

fn kept_from(data: &[u8], amount: Amount) -> usize {
    let count = usize::try_from(amount.count).unwrap_or(usize::MAX);
    if count == 0 {
        return data.len();
    }
    match amount.unit {
        Unit::Bytes => data.len().saturating_sub(count),
        Unit::Lines => {
            let searched = data.strip_suffix(b"\n").unwrap_or(data);
            let ends = searched.iter().enumerate().rev().filter(|&(_, &byte)| byte == b'\n');
            ends.map(|(at, _)| at + 1).nth(count - 1).unwrap_or(0)
        }
    }
}

fn last_of_stream(input: &mut dyn Read, amount: Amount) -> io::Result<Vec<u8>> {
    let mut kept = Vec::new();
    let mut trim_at = 2 * BLOCK;
    while input.take(BLOCK as u64).read_to_end(&mut kept)? != 0 {
        if kept.len() >= trim_at {
            kept.drain(..kept_from(&kept, amount));
            trim_at = 2 * kept.len().max(BLOCK);
        }
    }
    kept.drain(..kept_from(&kept, amount));
    Ok(kept)
}

fn start_in_file(file: &mut File, size: u64, amount: Amount) -> io::Result<u64> {
    if amount.unit == Unit::Bytes || amount.count == 0 {
        return Ok(size.saturating_sub(amount.count));
    }
    let mut block = vec![0; BLOCK];
    let mut end = size;
    let mut left = amount.count;
    while end != 0 {
        let length = end.min(BLOCK as u64) as usize;
        let start = end - length as u64;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut block[..length])?;
        let searched = match end == size && block[length - 1] == b'\n' {
            true => &block[..length - 1],
            false => &block[..length],
        };
        for (at, _) in searched.iter().enumerate().rev().filter(|&(_, &byte)| byte == b'\n') {
            left -= 1;
            if left == 0 {
                return Ok(start + at as u64 + 1);
            }
        }
        end = start;
    }
    Ok(0)
}

fn copy_end(input: &mut dyn BufRead, out: &mut dyn Write, amount: Amount) -> io::Result<()> {
    if !amount.from_start {
        return out.write_all(&last_of_stream(input, amount)?);
    }
    let skipped = Amount {
        count: amount.count.saturating_sub(1),
        ..amount
    };
    copy_start(input, &mut io::sink(), skipped)?;
    io::copy(input, out).map(drop)
}

fn copy_file_end(file: &mut File, out: &mut dyn Write, amount: Amount) -> io::Result<()> {
    let about = file.metadata()?;
    if about.is_file() && about.len() != 0 && !amount.from_start {
        let start = start_in_file(file, about.len(), amount)?;
        file.seek(SeekFrom::Start(start))?;
        return io::copy(file, out).map(drop);
    }
    copy_end(&mut io::BufReader::new(file), out, amount)
}

fn title(out: &mut dyn Write, path: &str, is_first: bool) -> io::Result<()> {
    writeln!(out, "{}==> {path} <==", if is_first { "" } else { "\n" })
}

pub fn head(tool: &mut Tool, args: &[String]) -> Status {
    let Some((flags, amount)) = options(tool, args, "n:c:", HEAD_USAGE) else {
        return 2;
    };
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
            let _ = title(&mut out, path, i == 0);
        }
        if let Err(e) = copy_start(&mut *input, &mut out, amount) {
            tool.fail(path, &e);
        }
    }
    finish(&mut out, tool)
}

struct Followed<'a> {
    path: &'a str,
    file: File,
}

impl Followed<'_> {
    fn is_cut(&mut self) -> io::Result<bool> {
        let about = self.file.metadata()?;
        Ok(about.is_file() && about.len() < self.file.stream_position()?)
    }

    fn has_news(&mut self) -> io::Result<bool> {
        let about = self.file.metadata()?;
        Ok(!about.is_file() || about.len() != self.file.stream_position()?)
    }
}

fn follow(tool: &mut Tool, out: &mut Output, mut files: Vec<Followed>, has_titles: bool) {
    let mut shown = files.len().checked_sub(1);
    while !files.is_empty() && out.flush().is_ok() {
        std::thread::sleep(FOLLOW_PAUSE);
        for (i, followed) in files.iter_mut().enumerate() {
            let copied = followed.is_cut().and_then(|is_cut| {
                if is_cut {
                    tool.warn(format!("{}: file truncated", followed.path));
                    followed.file.seek(SeekFrom::Start(0))?;
                }
                if !followed.has_news()? {
                    return Ok(());
                }
                if has_titles && shown != Some(i) {
                    title(out, followed.path, false)?;
                    shown = Some(i);
                }
                io::copy(&mut followed.file, out).map(drop)
            });
            if let Err(e) = copied {
                tool.fail(followed.path, &e);
                return;
            }
        }
    }
}

pub fn tail(tool: &mut Tool, args: &[String]) -> Status {
    let Some((flags, amount)) = options(tool, args, "fn:c:", TAIL_USAGE) else {
        return 2;
    };
    let mut out = output();
    let paths = inputs(&flags.operands);
    let has_titles = paths.len() > 1;
    let mut files = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        if has_titles {
            let _ = title(&mut out, path, i == 0);
        }
        let copied = match path.as_str() {
            "-" => open_input(path).and_then(|mut input| copy_end(&mut *input, &mut out, amount)),
            _ => File::open(path).and_then(|mut file| {
                copy_file_end(&mut file, &mut out, amount)?;
                files.push(Followed { path, file });
                Ok(())
            }),
        };
        if let Err(e) = copied {
            tool.fail(path, &e);
        }
    }
    if flags.has('f') {
        follow(tool, &mut out, files, has_titles);
    }
    finish(&mut out, tool)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn last(unit: Unit, count: u64) -> Amount {
        Amount {
            unit,
            count,
            from_start: false,
        }
    }

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(String::from).collect()
    }

    #[test]
    fn old_counts_mean_lines() {
        for (old, new) in [
            ("-3 a", "-n 3 a"),
            ("-3f a", "-n 3 -f a"),
            ("-n 5 -3", "-n 5 -n 3"),
            ("-n5 -2", "-n5 -n 2"),
            ("-f -2 a -7", "-f -n 2 a -7"),
            ("-- -3", "-- -3"),
            ("- -3", "- -3"),
        ] {
            assert_eq!(modern(&words(old), "cn"), words(new), "{old}");
        }
    }

    #[test]
    fn the_end_of_a_stream_is_kept() {
        let text = b"one\ntwo\n\nfour";
        let end = |amount| &text[kept_from(text, amount)..];
        assert_eq!(end(last(Unit::Lines, 1)), b"four");
        assert_eq!(end(last(Unit::Lines, 3)), b"two\n\nfour");
        assert_eq!(end(last(Unit::Lines, 9)), text);
        assert_eq!(end(last(Unit::Lines, 0)), b"");
        assert_eq!(end(last(Unit::Bytes, 2)), b"ur");
        assert_eq!(kept_from(b"one\ntwo\n", last(Unit::Lines, 1)), 4);
    }

    #[test]
    fn a_long_stream_and_a_long_file_end_alike() {
        let text: Vec<u8> = (0..60_000).flat_map(|i| format!("line {i}\n").into_bytes()).collect();
        let path = std::env::temp_dir().join(format!("hx-tail-{}", std::process::id()));
        std::fs::write(&path, &text).unwrap();
        for amount in [
            last(Unit::Lines, 1),
            last(Unit::Lines, 20_000),
            last(Unit::Bytes, 200_000),
        ] {
            let expected = &text[kept_from(&text, amount)..];
            assert_eq!(last_of_stream(&mut text.as_slice(), amount).unwrap(), expected);
            let mut copied = Vec::new();
            copy_file_end(&mut File::open(&path).unwrap(), &mut copied, amount).unwrap();
            assert_eq!(copied, expected);
        }
        std::fs::remove_file(&path).unwrap();
    }
}
