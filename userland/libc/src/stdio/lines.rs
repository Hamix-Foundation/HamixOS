use alloc::vec::Vec;
use core::ffi::{c_char, c_int};

use super::{File, flush_stdout_for, with};

const FPARSELN_UNESCESC: c_int = 0x01;
const FPARSELN_UNESCCONT: c_int = 0x02;
const FPARSELN_UNESCCOMM: c_int = 0x04;
const FPARSELN_UNESCREST: c_int = 0x08;
const DEFAULT_MARKS: [c_char; 3] = [b'\\' as c_char, b'\\' as c_char, b'#' as c_char];

struct Marks {
    escape: u8,
    continuation: u8,
    comment: u8,
}

impl Marks {
    fn is_escaped(&self, line: &[u8], at: usize) -> bool {
        let before = line[..at].iter().rev().take_while(|&&b| b == self.escape).count();
        self.escape != 0 && before % 2 == 1
    }

    fn keeps(&self, next: u8, flags: c_int) -> bool {
        let unescapes = match next {
            b if b == self.comment => flags & FPARSELN_UNESCCOMM,
            b if b == self.continuation && b != self.escape => flags & FPARSELN_UNESCCONT,
            b if b == self.escape => flags & FPARSELN_UNESCESC,
            _ => flags & FPARSELN_UNESCREST,
        };
        unescapes == 0
    }

    fn unescape(&self, line: &[u8], flags: c_int) -> Vec<u8> {
        let mut out = Vec::with_capacity(line.len());
        let mut rest = line.iter().copied().peekable();
        while let Some(b) = rest.next() {
            match rest.peek().copied() {
                Some(next) if b == self.escape && b != 0 => {
                    if self.keeps(next, flags) {
                        out.push(b);
                    }
                    out.push(next);
                    rest.next();
                }
                _ => out.push(b),
            }
        }
        out
    }
}

fn physical_line(f: *mut File) -> Option<Vec<u8>> {
    let line = with(f, |s| {
        let mut line = Vec::new();
        while let Some(b) = s.next_byte() {
            line.push(b);
            if b == b'\n' {
                break;
            }
        }
        line
    });
    line.ok().filter(|line| !line.is_empty())
}

fn logical_line(f: *mut File, marks: &Marks, lines: &mut usize) -> Option<Vec<u8>> {
    let mut whole: Option<Vec<u8>> = None;
    loop {
        let Some(mut line) = physical_line(f) else {
            return whole;
        };
        *lines += 1;
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        let comment =
            (0..line.len()).find(|&i| marks.comment != 0 && line[i] == marks.comment && !marks.is_escaped(&line, i));
        let commented = comment.is_some();
        line.truncate(comment.unwrap_or(line.len()));
        let last = line.len().wrapping_sub(1);
        let continues = !commented
            && marks.continuation != 0
            && line.last() == Some(&marks.continuation)
            && !marks.is_escaped(&line, last);
        if continues {
            line.pop();
        }
        whole.get_or_insert_default().extend_from_slice(&line);
        let skipped = commented && whole.as_ref().is_some_and(Vec::is_empty);
        if !continues && !skipped {
            return whole;
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fparseln(
    f: *mut File,
    length: *mut usize,
    lines: *mut usize,
    marks: *const c_char,
    flags: c_int,
) -> *mut c_char {
    let marks = if marks.is_null() { DEFAULT_MARKS.as_ptr() } else { marks };
    let mark = |i: usize| unsafe { marks.cast::<u8>().add(i).read() };
    let marks = Marks {
        escape: mark(0),
        continuation: mark(1),
        comment: mark(2),
    };
    flush_stdout_for(f);
    let mut count = 0;
    let line = logical_line(f, &marks, &mut count);
    if let Some(lines) = unsafe { lines.as_mut() } {
        *lines += count;
    }
    let Some(line) = line else {
        return core::ptr::null_mut();
    };
    let line = marks.unescape(&line, flags);
    let copy = crate::malloc::malloc(line.len() + 1).cast::<u8>();
    if copy.is_null() {
        return core::ptr::null_mut();
    }
    unsafe {
        core::ptr::copy_nonoverlapping(line.as_ptr(), copy, line.len());
        copy.add(line.len()).write(0);
        if let Some(length) = length.as_mut() {
            *length = line.len();
        }
    }
    copy.cast()
}
