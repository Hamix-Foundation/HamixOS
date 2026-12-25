use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int, c_long};

use crate::fcntl::{AT_FDCWD, O_CLOEXEC, O_WRONLY};

const MM_PRINT: c_long = 0x100;
const MM_CONSOLE: c_long = 0x200;
const MM_OK: c_int = 0;
const MM_NOTOK: c_int = -1;
const MM_NOMSG: c_int = 1;
const MM_NOCON: c_int = 4;
const SEVERITIES: [&[u8]; 5] = [b"", b"HALT", b"ERROR", b"WARNING", b"INFO"];
const VERBOSITY: &CStr = c"MSGVERB";
const STDERR: c_int = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Label,
    Severity,
    Text,
    Action,
    Tag,
}

const PARTS: [(Part, &[u8]); 5] = [
    (Part::Label, b"label"),
    (Part::Severity, b"severity"),
    (Part::Text, b"text"),
    (Part::Action, b"action"),
    (Part::Tag, b"tag"),
];

struct Message<'a> {
    label: &'a [u8],
    severity: &'a [u8],
    text: &'a [u8],
    action: &'a [u8],
    tag: &'a [u8],
}

fn text_of<'a>(text: *const c_char) -> &'a [u8] {
    match text.is_null() {
        true => b"",
        false => unsafe { CStr::from_ptr(text) }.to_bytes(),
    }
}

impl Message<'_> {
    fn part(&self, part: Part) -> &[u8] {
        match part {
            Part::Label => self.label,
            Part::Severity => self.severity,
            Part::Text => self.text,
            Part::Action => self.action,
            Part::Tag => self.tag,
        }
    }

    fn format(&self, wanted: &[Part]) -> Vec<u8> {
        let shown = |part: Part| match wanted.contains(&part) {
            true => self.part(part),
            false => b"",
        };
        let mut out = Vec::new();
        for (part, before) in [
            (Part::Label, &b""[..]),
            (Part::Severity, b": "),
            (Part::Text, b": "),
            (Part::Action, b"\nTO FIX: "),
            (Part::Tag, b"  "),
        ] {
            let text = shown(part);
            if !text.is_empty() {
                out.extend_from_slice(if out.is_empty() { b"" } else { before });
                out.extend_from_slice(text);
            }
        }
        out.push(b'\n');
        out
    }
}

fn wanted_parts() -> Vec<Part> {
    let every = || PARTS.iter().map(|&(part, _)| part).collect();
    let chosen = text_of(unsafe { crate::env::getenv(VERBOSITY.as_ptr()) });
    if chosen.is_empty() {
        return every();
    }
    let named = |word: &[u8]| PARTS.iter().find(|&&(_, name)| name == word).map(|&(part, _)| part);
    chosen
        .split(|&b| b == b':')
        .map(named)
        .collect::<Option<Vec<Part>>>()
        .unwrap_or_else(every)
}

fn write_whole(fd: c_int, bytes: &[u8]) -> bool {
    unsafe { crate::unistd::write(fd, bytes.as_ptr().cast(), bytes.len()) == bytes.len() as isize }
}

fn to_console(bytes: &[u8]) -> bool {
    let path = c"/dev/console".as_ptr();
    let Ok(fd) = crate::fcntl::open_at(AT_FDCWD, path, O_WRONLY | O_CLOEXEC, 0) else {
        return false;
    };
    let written = write_whole(fd, bytes);
    crate::unistd::close(fd);
    written
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fmtmsg(
    classification: c_long,
    label: *const c_char,
    severity: c_int,
    text: *const c_char,
    action: *const c_char,
    tag: *const c_char,
) -> c_int {
    let Some(&severity) = usize::try_from(severity).ok().and_then(|s| SEVERITIES.get(s)) else {
        return MM_NOTOK;
    };
    let message = Message {
        label: text_of(label),
        severity,
        text: text_of(text),
        action: text_of(action),
        tag: text_of(tag),
    };
    let printed = classification & MM_PRINT == 0 || write_whole(STDERR, &message.format(&wanted_parts()));
    let every = PARTS.map(|(part, _)| part);
    let shown = classification & MM_CONSOLE == 0 || to_console(&message.format(&every));
    match (printed, shown) {
        (true, true) => MM_OK,
        (false, true) => MM_NOMSG,
        (true, false) => MM_NOCON,
        (false, false) => MM_NOTOK,
    }
}
