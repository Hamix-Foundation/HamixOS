use alloc::vec::Vec;
use core::ffi::{CStr, c_char, c_int};
use core::ptr;

use crate::glob::{GLOB_NOCHECK, Glob, glob, globfree};
use crate::malloc::{free, malloc};
use crate::stdio::{EOF, getc, pclose, popen};

const WRDE_APPEND: c_int = 0x1;
const WRDE_DOOFFS: c_int = 0x2;
const WRDE_NOCMD: c_int = 0x4;
const WRDE_REUSE: c_int = 0x8;
const WRDE_UNDEF: c_int = 0x20;

const WRDE_BADCHAR: c_int = 1;
const WRDE_BADVAL: c_int = 2;
const WRDE_CMDSUB: c_int = 3;
const WRDE_NOSPACE: c_int = 4;
const WRDE_SYNTAX: c_int = 6;

const SPECIAL: &[u8] = b"|&;<>(){}\n";
const MAGIC: &[u8] = b"*?[\\";

#[repr(C)]
pub struct WordExp {
    we_wordc: usize,
    we_wordv: *mut *mut c_char,
    we_offs: usize,
}

#[derive(Default)]
struct Word {
    pattern: Vec<u8>,
    plain: Vec<u8>,
    globs: bool,
    started: bool,
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
    flags: c_int,
    words: Vec<Word>,
    word: Word,
}

impl Word {
    fn literal(&mut self, b: u8) {
        if MAGIC.contains(&b) {
            self.pattern.push(b'\\');
        }
        self.pattern.push(b);
        self.plain.push(b);
        self.started = true;
    }

    fn bare(&mut self, b: u8) {
        match b {
            b'*' | b'?' | b'[' => {
                self.globs = true;
                self.pattern.push(b);
                self.plain.push(b);
                self.started = true;
            }
            _ => self.literal(b),
        }
    }
}

fn is_name(b: u8) -> bool {
    b == b'_' || b.is_ascii_alphanumeric()
}

fn output_of(command: &[u8]) -> Result<Vec<u8>, c_int> {
    let command = [command, b"\0"].concat();
    let stream = unsafe { popen(command.as_ptr().cast(), c"r".as_ptr()) };
    if stream.is_null() {
        return Err(WRDE_NOSPACE);
    }
    let mut out = Vec::new();
    loop {
        match unsafe { getc(stream) } {
            EOF => break,
            b => out.push(b as u8),
        }
    }
    unsafe { pclose(stream) };
    while out.last() == Some(&b'\n') {
        out.pop();
    }
    Ok(out)
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.at += 1;
        Some(b)
    }

    fn end_word(&mut self) {
        let word = core::mem::take(&mut self.word);
        if word.started {
            self.words.push(word);
        }
    }

    fn insert(&mut self, value: &[u8], quoted: bool) {
        for &b in value {
            match quoted {
                true => self.word.literal(b),
                false if b.is_ascii_whitespace() => self.end_word(),
                false => self.word.bare(b),
            }
        }
    }

    fn until(&mut self, open: u8, close: u8) -> Result<Vec<u8>, c_int> {
        let mut depth = 1;
        let mut inside = Vec::new();
        while let Some(b) = self.next() {
            match b {
                b if b == close => depth -= 1,
                b if b == open => depth += 1,
                _ => {}
            }
            if depth == 0 {
                return Ok(inside);
            }
            inside.push(b);
        }
        Err(WRDE_SYNTAX)
    }

    fn command(&mut self, command: &[u8], quoted: bool) -> Result<(), c_int> {
        if self.flags & WRDE_NOCMD != 0 {
            return Err(WRDE_CMDSUB);
        }
        let output = output_of(command)?;
        self.insert(&output, quoted);
        Ok(())
    }

    fn braced(&mut self, quoted: bool) -> Result<(), c_int> {
        let inside = self.until(b'{', b'}')?;
        let length = inside.iter().take_while(|&&b| is_name(b)).count();
        let (name, rest) = inside.split_at(length);
        if name.is_empty() {
            return Err(WRDE_SYNTAX);
        }
        let value = crate::env::value(name);
        let filled = value.filter(|v| !v.is_empty());
        let chosen: &[u8] = match rest {
            [] => return self.variable(name, quoted),
            [b':', b'-', word @ ..] => filled.unwrap_or(word),
            [b'-', word @ ..] => value.unwrap_or(word),
            [b':', b'+', word @ ..] => filled.map_or(&[], |_| word),
            [b'+', word @ ..] => value.map_or(&[], |_| word),
            _ => return Err(WRDE_SYNTAX),
        };
        self.insert(chosen, quoted);
        Ok(())
    }

    fn variable(&mut self, name: &[u8], quoted: bool) -> Result<(), c_int> {
        match crate::env::value(name) {
            Some(value) => self.insert(value, quoted),
            None if self.flags & WRDE_UNDEF != 0 => return Err(WRDE_BADVAL),
            None => {}
        }
        Ok(())
    }

    fn dollar(&mut self, quoted: bool) -> Result<(), c_int> {
        match self.peek() {
            Some(b'{') => {
                self.at += 1;
                self.braced(quoted)
            }
            Some(b'(') => {
                self.at += 1;
                let command = self.until(b'(', b')')?;
                self.command(&command, quoted)
            }
            Some(b) if is_name(b) && !b.is_ascii_digit() => {
                let text = self.text;
                let length = text[self.at..].iter().take_while(|&&b| is_name(b)).count();
                let name = &text[self.at..self.at + length];
                self.at += length;
                self.variable(name, quoted)
            }
            _ => {
                self.word.literal(b'$');
                Ok(())
            }
        }
    }

    fn backquoted(&mut self, quoted: bool) -> Result<(), c_int> {
        let mut command = Vec::new();
        loop {
            match self.next().ok_or(WRDE_SYNTAX)? {
                b'`' => return self.command(&command, quoted),
                b'\\' => command.push(self.next().ok_or(WRDE_SYNTAX)?),
                b => command.push(b),
            }
        }
    }

    fn double_quoted(&mut self) -> Result<(), c_int> {
        self.word.started = true;
        loop {
            match self.next().ok_or(WRDE_SYNTAX)? {
                b'"' => return Ok(()),
                b'$' => self.dollar(true)?,
                b'`' => self.backquoted(true)?,
                b'\\' => match self.next().ok_or(WRDE_SYNTAX)? {
                    b'\n' => {}
                    b @ (b'"' | b'$' | b'`' | b'\\') => self.word.literal(b),
                    b => {
                        self.word.literal(b'\\');
                        self.word.literal(b);
                    }
                },
                b => self.word.literal(b),
            }
        }
    }

    fn single_quoted(&mut self) -> Result<(), c_int> {
        self.word.started = true;
        loop {
            match self.next().ok_or(WRDE_SYNTAX)? {
                b'\'' => return Ok(()),
                b => self.word.literal(b),
            }
        }
    }

    fn tilde(&mut self) {
        let rest = &self.text[self.at..];
        let length = rest
            .iter()
            .position(|&b| b == b'/' || b.is_ascii_whitespace())
            .unwrap_or(rest.len());
        match crate::glob::home_of(&rest[..length]) {
            Some(home) => {
                self.at += length;
                self.insert(&home, true);
            }
            None => self.word.literal(b'~'),
        }
    }

    fn read(&mut self) -> Result<(), c_int> {
        while let Some(b) = self.next() {
            match b {
                b' ' | b'\t' => self.end_word(),
                b if SPECIAL.contains(&b) => return Err(WRDE_BADCHAR),
                b'\\' => match self.next().ok_or(WRDE_SYNTAX)? {
                    b'\n' => {}
                    b => self.word.literal(b),
                },
                b'\'' => self.single_quoted()?,
                b'"' => self.double_quoted()?,
                b'$' => self.dollar(false)?,
                b'`' => self.backquoted(false)?,
                b'~' if !self.word.started => self.tilde(),
                b => self.word.bare(b),
            }
        }
        self.end_word();
        Ok(())
    }
}

fn matches(word: &Word) -> Result<Vec<Vec<u8>>, c_int> {
    if !word.globs {
        return Ok(alloc::vec![word.plain.clone()]);
    }
    let pattern = [&word.pattern[..], b"\0"].concat();
    let mut found = Glob::empty();
    let status = unsafe { glob(pattern.as_ptr().cast(), GLOB_NOCHECK, None, &raw mut found) };
    if status != 0 {
        return Err(WRDE_NOSPACE);
    }
    let mut names: Vec<Vec<u8>> = found.paths().map(|p| p.to_bytes().to_vec()).collect();
    unsafe { globfree(&raw mut found) };
    if names == [word.pattern.clone()] {
        names = alloc::vec![word.plain.clone()];
    }
    Ok(names)
}

fn copied(text: &[u8]) -> Result<*mut c_char, c_int> {
    let copy = malloc(text.len() + 1).cast::<u8>();
    if copy.is_null() {
        return Err(WRDE_NOSPACE);
    }
    unsafe {
        ptr::copy_nonoverlapping(text.as_ptr(), copy, text.len());
        copy.add(text.len()).write(0);
    }
    Ok(copy.cast())
}

fn old_words(out: &WordExp) -> Vec<*mut c_char> {
    if out.we_wordv.is_null() {
        return Vec::new();
    }
    (0..out.we_wordc)
        .map(|i| unsafe { *out.we_wordv.add(out.we_offs + i) })
        .collect()
}

fn expand(text: &[u8], out: &mut WordExp, flags: c_int) -> Result<(), c_int> {
    let mut reader = Reader {
        text,
        at: 0,
        flags,
        words: Vec::new(),
        word: Word::default(),
    };
    reader.read()?;
    let mut names = Vec::new();
    for word in &reader.words {
        names.extend(matches(word)?);
    }
    let reserved = if flags & WRDE_DOOFFS != 0 { out.we_offs } else { 0 };
    let mut words = match flags & WRDE_APPEND {
        0 => Vec::new(),
        _ => old_words(out),
    };
    let kept = words.len();
    let table = malloc((reserved + kept + names.len() + 1) * size_of::<*mut c_char>()).cast::<*mut c_char>();
    if table.is_null() {
        return Err(WRDE_NOSPACE);
    }
    for name in &names {
        match copied(name) {
            Ok(word) => words.push(word),
            Err(e) => {
                words[kept..].iter().for_each(|&w| unsafe { free(w.cast()) });
                unsafe { free(table.cast()) };
                return Err(e);
            }
        }
    }
    let nothing = core::iter::repeat_n(ptr::null_mut(), reserved);
    let entries = nothing.chain(words.iter().copied()).chain([ptr::null_mut()]);
    entries
        .enumerate()
        .for_each(|(i, entry)| unsafe { table.add(i).write(entry) });
    if flags & WRDE_APPEND != 0 {
        unsafe { free(out.we_wordv.cast()) };
    }
    *out = WordExp {
        we_wordc: words.len(),
        we_wordv: table,
        we_offs: reserved,
    };
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wordexp(text: *const c_char, out: *mut WordExp, flags: c_int) -> c_int {
    let Some(out) = (unsafe { out.as_mut() }) else {
        return WRDE_NOSPACE;
    };
    if text.is_null() {
        return WRDE_SYNTAX;
    }
    if flags & WRDE_REUSE != 0 {
        unsafe { wordfree(out) };
    }
    if flags & WRDE_APPEND == 0 {
        out.we_wordc = 0;
        out.we_wordv = ptr::null_mut();
    }
    expand(unsafe { CStr::from_ptr(text) }.to_bytes(), out, flags)
        .err()
        .unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wordfree(out: *mut WordExp) {
    if let Some(out) = unsafe { out.as_mut() } {
        old_words(out).into_iter().for_each(|w| unsafe { free(w.cast()) });
        unsafe { free(out.we_wordv.cast()) };
        out.we_wordv = ptr::null_mut();
        out.we_wordc = 0;
    }
}
