use std::io::{self, Read, Write};
use std::process::Command;

use crate::util::{Flags, Status, Tool, describe, finish, inputs, open_input, output};

const XARGS_USAGE: &str = "[-0t] [-I replstr] [-n number] [-s size] [utility [argument ...]]";
const DEFAULT_UTILITY: &str = "echo";
const COMMAND_SIZE: usize = 2048;
const NOT_FOUND: Status = 127;
const NOT_EXECUTABLE: Status = 126;
const FAILED_INVOCATION: Status = 123;
const STOPPED: Status = 124;
const STOP_STATUS: i32 = 255;
const KILLED: Status = 125;

fn words(data: &[u8], nul: bool) -> Result<Vec<String>, &'static str> {
    if nul {
        return Ok(data
            .split(|&b| b == 0)
            .filter(|w| !w.is_empty())
            .map(|w| String::from_utf8_lossy(w).into_owned())
            .collect());
    }
    let mut out = Vec::new();
    let mut word = Vec::new();
    let mut started = false;
    let mut quote: Option<u8> = None;
    let mut bytes = data.iter().copied();
    while let Some(b) = bytes.next() {
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (Some(_), b'\n') => return Err("unterminated quote"),
            (Some(_), _) => word.push(b),
            (None, b'\'' | b'"') => {
                quote = Some(b);
                started = true;
            }
            (None, b'\\') => {
                word.extend(bytes.next());
                started = true;
            }
            (None, b' ' | b'\t' | b'\n') => {
                if started {
                    out.push(String::from_utf8_lossy(&std::mem::take(&mut word)).into_owned());
                    started = false;
                }
            }
            (None, _) => {
                word.push(b);
                started = true;
            }
        }
    }
    if quote.is_some() {
        return Err("unterminated quote");
    }
    if started {
        out.push(String::from_utf8_lossy(&word).into_owned());
    }
    Ok(out)
}

fn invoke(tool: &mut Tool, trace: bool, argv: &[String]) -> Result<(), Status> {
    if trace {
        eprintln!("{}", argv.join(" "));
    }
    match Command::new(&argv[0]).args(&argv[1..]).status() {
        Ok(status) => match status.code() {
            Some(0) => Ok(()),
            Some(STOP_STATUS) => {
                tool.warn(format!("{} exited with status 255; aborting", argv[0]));
                Err(STOPPED)
            }
            Some(_) => {
                tool.status = FAILED_INVOCATION;
                Ok(())
            }
            None => {
                tool.warn(format!("{} terminated by a signal", argv[0]));
                Err(KILLED)
            }
        },
        Err(e) => {
            tool.warn(format!("{}: {}", argv[0], describe(&e)));
            Err(match e.kind() {
                io::ErrorKind::NotFound => NOT_FOUND,
                _ => NOT_EXECUTABLE,
            })
        }
    }
}

fn size_of(argv: &[String]) -> usize {
    argv.iter().map(|a| a.len() + 1).sum()
}

fn batches(base: &[String], items: Vec<String>, per_call: Option<usize>, limit: usize) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut current = base.to_vec();
    let mut taken = 0;
    for item in items {
        let full = per_call.is_some_and(|n| taken == n);
        if taken > 0 && (full || size_of(&current) + item.len() + 1 > limit) {
            out.push(std::mem::replace(&mut current, base.to_vec()));
            taken = 0;
        }
        current.push(item);
        taken += 1;
    }
    if taken > 0 || out.is_empty() {
        out.push(current);
    }
    out
}

fn replaced(base: &[String], pattern: &str, line: &str) -> Vec<String> {
    base.iter().map(|a| a.replace(pattern, line)).collect()
}

pub fn xargs(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "0tI:n:s:") {
        Ok(f) => f,
        Err(e) => {
            tool.warn(e);
            return tool.usage(XARGS_USAGE);
        }
    };
    let number = |c: char| flags.value(c).map(|v| v.parse::<usize>().ok().filter(|&n| n > 0));
    let (Some(per_call), Some(limit)) = (
        number('n').unwrap_or(Some(usize::MAX)),
        number('s').unwrap_or(Some(COMMAND_SIZE)),
    ) else {
        return tool.usage(XARGS_USAGE);
    };
    let base: Vec<String> = match flags.operands.is_empty() {
        true => vec![DEFAULT_UTILITY.to_string()],
        false => flags.operands.clone(),
    };
    let mut data = Vec::new();
    if let Err(e) = io::stdin().read_to_end(&mut data) {
        tool.fail("stdin", &e);
        return tool.status;
    }
    let trace = flags.has('t');
    let calls: Vec<Vec<String>> = match flags.value('I') {
        Some(pattern) => String::from_utf8_lossy(&data)
            .lines()
            .map(|l| l.trim_start())
            .filter(|l| !l.is_empty())
            .map(|l| replaced(&base, pattern, l))
            .collect(),
        None => match words(&data, flags.has('0')) {
            Ok(items) => batches(&base, items, (per_call != usize::MAX).then_some(per_call), limit),
            Err(e) => {
                tool.warn(e);
                return 1;
            }
        },
    };
    for call in calls {
        if let Err(code) = invoke(tool, trace, &call) {
            return code;
        }
    }
    tool.status
}

const OD_USAGE: &str = "[-bcdovx] [-A base] [-t type] [file ...]";
const LINE_BYTES: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Character,
    Number { size: usize, radix: u32, signed: bool },
}

impl Shape {
    fn width(self) -> usize {
        match self {
            Shape::Character => 4,
            Shape::Number { size, radix, signed } => {
                let max = match size {
                    8 => u64::MAX,
                    s => (1u64 << (s * 8)) - 1,
                };
                let digits = match radix {
                    8 => (64 - max.leading_zeros()).div_ceil(3) as usize,
                    16 => size * 2,
                    _ => max.to_string().len(),
                };
                digits + usize::from(signed) + 1
            }
        }
    }

    fn size(self) -> usize {
        match self {
            Shape::Character => 1,
            Shape::Number { size, .. } => size,
        }
    }

    fn render(self, chunk: &[u8]) -> String {
        let width = self.width();
        match self {
            Shape::Character => format!("{:>width$}", character(chunk[0])),
            Shape::Number { size, radix, signed } => {
                let mut bytes = [0u8; 8];
                bytes[..chunk.len()].copy_from_slice(chunk);
                let raw = u64::from_le_bytes(bytes);
                let text = match (radix, signed) {
                    (8, _) => format!("{raw:0w$o}", w = width - 1),
                    (16, _) => format!("{raw:0w$x}", w = width - 1),
                    (_, true) => {
                        let shift = 64 - size * 8;
                        (((raw << shift) as i64) >> shift).to_string()
                    }
                    _ => raw.to_string(),
                };
                format!("{text:>width$}")
            }
        }
    }
}

fn character(b: u8) -> String {
    match b {
        0 => "\\0".into(),
        7 => "\\a".into(),
        8 => "\\b".into(),
        9 => "\\t".into(),
        10 => "\\n".into(),
        11 => "\\v".into(),
        12 => "\\f".into(),
        13 => "\\r".into(),
        0x20..=0x7e => (b as char).to_string(),
        _ => format!("{b:03o}"),
    }
}

fn shape_of(text: &str) -> Option<Vec<Shape>> {
    let mut shapes = Vec::new();
    let mut rest = text;
    while let Some(kind) = rest.chars().next() {
        rest = &rest[1..];
        if kind == 'c' {
            shapes.push(Shape::Character);
            continue;
        }
        let (radix, signed) = match kind {
            'd' => (10, true),
            'u' => (10, false),
            'o' => (8, false),
            'x' => (16, false),
            _ => return None,
        };
        let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        let size = match &rest[..digits] {
            "" => 4,
            n => n.parse().ok().filter(|s| matches!(s, 1 | 2 | 4 | 8))?,
        };
        rest = &rest[digits..];
        shapes.push(Shape::Number { size, radix, signed });
    }
    Some(shapes)
}

fn offset_text(base: char, at: usize) -> Option<String> {
    match base {
        'o' => Some(format!("{at:07o}")),
        'd' => Some(format!("{at:07}")),
        'x' => Some(format!("{at:06x}")),
        _ => None,
    }
}

fn od_shapes(flags: &Flags) -> Option<Vec<Shape>> {
    let mut shapes = Vec::new();
    for (letter, shape) in [
        (
            'b',
            Shape::Number {
                size: 1,
                radix: 8,
                signed: false,
            },
        ),
        ('c', Shape::Character),
        (
            'd',
            Shape::Number {
                size: 2,
                radix: 10,
                signed: false,
            },
        ),
        (
            'o',
            Shape::Number {
                size: 2,
                radix: 8,
                signed: false,
            },
        ),
        (
            'x',
            Shape::Number {
                size: 2,
                radix: 16,
                signed: false,
            },
        ),
    ] {
        if flags.has(letter) {
            shapes.push(shape);
        }
    }
    for t in flags.values('t') {
        shapes.extend(shape_of(t)?);
    }
    if shapes.is_empty() {
        shapes.push(Shape::Number {
            size: 2,
            radix: 8,
            signed: false,
        });
    }
    Some(shapes)
}

pub fn od(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "A:bcdot:vx") {
        Ok(f) => f,
        Err(e) => {
            tool.warn(e);
            return tool.usage(OD_USAGE);
        }
    };
    let base = flags.value('A').map_or(Some('o'), |a| match a {
        "d" | "o" | "x" | "n" => a.chars().next(),
        _ => None,
    });
    let (Some(base), Some(shapes)) = (base, od_shapes(&flags)) else {
        return tool.usage(OD_USAGE);
    };
    let mut data = Vec::new();
    for path in inputs(&flags.operands) {
        if let Err(e) = open_input(&path).and_then(|mut r| r.read_to_end(&mut data)) {
            tool.fail(&path, &e);
        }
    }
    let mut out = output();
    let mut previous: Option<&[u8]> = None;
    let mut skipping = false;
    for (index, line) in data.chunks(LINE_BYTES).enumerate() {
        let at = index * LINE_BYTES;
        if !flags.has('v') && line.len() == LINE_BYTES && previous == Some(line) {
            if !skipping {
                let _ = writeln!(out, "*");
                skipping = true;
            }
            continue;
        }
        skipping = false;
        previous = Some(line);
        let prefix = offset_text(base, at);
        for (n, shape) in shapes.iter().enumerate() {
            let lead = match (&prefix, n) {
                (Some(p), 0) => p.clone(),
                (Some(p), _) => " ".repeat(p.len()),
                (None, _) => String::new(),
            };
            let fields: String = line.chunks(shape.size()).map(|c| shape.render(c)).collect();
            let _ = writeln!(out, "{lead}{fields}");
        }
    }
    if let Some(end) = offset_text(base, data.len()) {
        let _ = writeln!(out, "{end}");
    }
    finish(&mut out, tool)
}
