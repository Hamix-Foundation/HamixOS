use std::io::{self, BufRead, Read, Write};

use hxsign::{Sha256, Sha512, equal_in_constant_time, to_hex};

use crate::util::{Flags, Status, Tool, finish, open_input, output};

const MISMATCH: Status = 2;
const LONGEST_HEX: usize = 128;

#[derive(Clone, Copy)]
pub enum Kind {
    Sha256,
    Sha512,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Sha256 => "SHA256",
            Self::Sha512 => "SHA512",
        }
    }

    fn of_input(self, input: &mut dyn Read) -> io::Result<String> {
        match self {
            Self::Sha256 => {
                let mut state = Sha256::new();
                feed(input, |data| state.update(data))?;
                Ok(hexadecimal(&state.finish()))
            }
            Self::Sha512 => {
                let mut state = Sha512::new();
                feed(input, |data| state.update(data))?;
                Ok(hexadecimal(&state.finish()))
            }
        }
    }

    fn of_file(self, path: &str) -> io::Result<String> {
        self.of_input(&mut open_input(path)?)
    }
}

fn feed(input: &mut dyn Read, mut accept: impl FnMut(&[u8])) -> io::Result<()> {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match input.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(got) => accept(&buffer[..got]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

fn hexadecimal(digest: &[u8]) -> String {
    let mut text = [0; LONGEST_HEX];
    let length = to_hex(digest, &mut text).unwrap_or(0);
    String::from_utf8_lossy(&text[..length]).into_owned()
}

fn expected(line: &str) -> Option<(&str, &str)> {
    match line.split_once(") = ") {
        Some((head, digest)) => head.split_once(" (").map(|(_, path)| (path, digest)),
        None => {
            let (digest, path) = line.split_once(' ')?;
            Some((path.strip_prefix([' ', '*'])?, digest))
        }
    }
}

fn check_list(tool: &mut Tool, kind: Kind, list: &str, quiet: bool, out: &mut impl Write) -> io::Result<()> {
    for line in open_input(list)?.lines() {
        let line = line?;
        let Some((path, digest)) = expected(&line) else {
            tool.warn(format!("{list}: malformed line"));
            continue;
        };
        match kind.of_file(path) {
            Ok(found) if equal_in_constant_time(found.as_bytes(), digest.trim().to_ascii_lowercase().as_bytes()) => {
                if !quiet {
                    writeln!(out, "{path}: OK")?;
                }
            }
            Ok(_) => {
                writeln!(out, "{path}: FAILED")?;
                tool.status = MISMATCH;
            }
            Err(e) => tool.fail(path, &e),
        }
    }
    Ok(())
}

fn print(out: &mut impl Write, kind: Kind, path: &str, digest: &str, flags: &Flags, coreutils: bool) -> io::Result<()> {
    match (flags.has('q'), coreutils, flags.has('r')) {
        (true, _, _) => writeln!(out, "{digest}"),
        (_, true, _) => writeln!(out, "{digest}  {path}"),
        (_, _, true) => writeln!(out, "{digest} {path}"),
        _ => writeln!(out, "{} ({path}) = {digest}", kind.name()),
    }
}

pub fn digest(tool: &mut Tool, args: &[String], kind: Kind, coreutils: bool) -> Status {
    let flags = match Flags::parse(args, "cqrs:") {
        Ok(flags) => flags,
        Err(_) => return tool.usage("[-qr] [-s string] [file ...] | -c [list ...]"),
    };
    let mut out = output();
    if let Some(text) = flags.value('s') {
        let made = kind.of_input(&mut text.as_bytes());
        let _ = made.and_then(|digest| print(&mut out, kind, &format!("\"{text}\""), &digest, &flags, coreutils));
        return finish(&mut out, tool);
    }
    for path in crate::util::inputs(&flags.operands) {
        let done = match flags.has('c') {
            true => check_list(tool, kind, &path, flags.has('q'), &mut out),
            false => kind.of_file(&path).and_then(|digest| match path == "-" && !coreutils {
                true => writeln!(out, "{digest}"),
                false => print(&mut out, kind, &path, &digest, &flags, coreutils),
            }),
        };
        if let Err(e) = done {
            tool.fail(&path, &e);
        }
    }
    finish(&mut out, tool)
}
