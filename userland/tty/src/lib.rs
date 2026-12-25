#![no_std]
#![cfg(target_os = "hamixos")]

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use hxproto::proc::signal::{SIGINT, SIGQUIT, SIGTSTP};
use hxproto::vfs::{
    DISABLED, ECHOE, ECHOK, ECHONL, Error, ICRNL, IEXTEN, IGNCR, INLCR, IO_BYTES, ISIG, ISTRIP, Termios, VEOF, VEOL,
    VERASE, VERASE2, VINTR, VKILL, VLNEXT, VMIN, VQUIT, VSUSP, VWERASE, msg,
};
use hxproto::waiters::Waiters;
use hxproto::{Bytes, Deferred};

const LINE_LIMIT: usize = 4096;
const ESC: u8 = 0x1b;
const ERASE: &[u8] = b"\x08 \x08";
const HIGH_BIT: u8 = 0x80;
const CONTINUATION_MASK: u8 = 0xc0;
const CONTINUATION: u8 = 0x80;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Escape {
    None,
    Start,
    Csi,
}

pub struct Discipline {
    attributes: Termios,
    line: Vec<u8>,
    ready: VecDeque<u8>,
    end: bool,
    hung: bool,
    escape: Escape,
    literal: bool,
    readers: Waiters<(Deferred, usize)>,
}

fn special(attributes: &Termios, index: usize, b: u8) -> bool {
    let c = attributes.cc[index];
    c != DISABLED && c == b
}

impl Default for Discipline {
    fn default() -> Self {
        Self::new()
    }
}

impl Discipline {
    pub const fn new() -> Self {
        Self {
            attributes: Termios::sane(),
            line: Vec::new(),
            ready: VecDeque::new(),
            end: false,
            hung: false,
            escape: Escape::None,
            literal: false,
            readers: Waiters::new(),
        }
    }

    pub const fn attributes(&self) -> Termios {
        self.attributes
    }

    pub fn configure(&mut self, attributes: Termios, flush: bool) -> Result<(), Error> {
        if flush {
            self.line.clear();
            self.ready.clear();
            self.end = false;
        }
        if !attributes.canonical() {
            self.ready.extend(self.line.drain(..));
            self.escape = Escape::None;
        }
        self.attributes = attributes;
        Ok(())
    }

    pub fn signal_for(&self, raw: u8) -> Option<u8> {
        let attributes = self.attributes;
        let b = self.translate(raw)?;
        if attributes.lflag & ISIG == 0 {
            return None;
        }
        match () {
            () if special(&attributes, VINTR, b) => Some(SIGINT),
            () if special(&attributes, VQUIT, b) => Some(SIGQUIT),
            () if special(&attributes, VSUSP, b) => Some(SIGTSTP),
            () => None,
        }
    }

    pub fn flush_input(&mut self, echo: &mut impl FnMut(&[u8]), shown: &[u8]) {
        if self.attributes.echoes() {
            echo(shown);
        }
        self.line.clear();
        self.ready.clear();
        self.escape = Escape::None;
    }

    pub const fn is_timed(&self) -> bool {
        self.attributes.is_timed()
    }

    pub fn wait(&mut self, reader: Deferred, count: usize) {
        self.readers.push_back((reader, count.min(IO_BYTES)));
    }

    pub fn waiting(&self) -> bool {
        !self.readers.is_empty()
    }

    pub fn reset(&mut self) {
        self.readers.clear();
        self.line.clear();
        self.ready.clear();
        self.end = false;
        self.escape = Escape::None;
    }

    pub fn hang_up(&mut self) {
        self.hung = true;
        while self.deliver() {}
    }

    pub const fn hung_up(&self) -> bool {
        self.hung
    }

    fn available(&self, count: usize) -> Option<usize> {
        if self.hung && self.ready.is_empty() {
            return Some(0);
        }
        if self.attributes.canonical() {
            let line = self
                .ready
                .iter()
                .position(|&b| b == b'\n')
                .map_or(self.ready.len(), |i| i + 1);
            return (line > 0 || self.end).then_some(line.min(count));
        }
        let minimum = match self.is_timed() {
            true => 1,
            false => usize::from(self.attributes.cc[VMIN]),
        };
        (self.ready.len() >= minimum.min(count)).then_some(self.ready.len().min(count))
    }

    pub fn pending(&self) -> usize {
        self.available(usize::MAX).unwrap_or_default()
    }

    pub fn readable(&self) -> bool {
        self.available(1).is_some()
    }

    pub fn deliver(&mut self) -> bool {
        let Some(&(_, count)) = self.readers.front() else {
            return false;
        };
        let Some(n) = self.available(count) else {
            return false;
        };
        let Some((reader, _)) = self.readers.pop_front() else {
            return false;
        };
        reader.reply::<msg::read>(self.take(n));
        true
    }

    pub fn take_now(&mut self, count: usize) -> Result<Bytes<IO_BYTES>, Error> {
        match self.available(count) {
            Some(n) if self.readers.is_empty() => self.take(n),
            _ => Err(Error::WouldBlock),
        }
    }

    fn take(&mut self, n: usize) -> Result<Bytes<IO_BYTES>, Error> {
        let data: Vec<u8> = self.ready.drain(..n).collect();
        if n == 0 {
            self.end = false;
        }
        Bytes::from_slice(&data).ok_or(Error::Io)
    }

    fn translate(&self, b: u8) -> Option<u8> {
        let flags = self.attributes.iflag;
        let b = if flags & ISTRIP != 0 { b & !HIGH_BIT } else { b };
        match b {
            b'\r' if flags & IGNCR != 0 => None,
            b'\r' if flags & ICRNL != 0 => Some(b'\n'),
            b'\n' if flags & INLCR != 0 => Some(b'\r'),
            b => Some(b),
        }
    }

    pub fn feed(&mut self, raw: u8, echo: &mut impl FnMut(&[u8])) {
        if core::mem::take(&mut self.literal) {
            self.append(raw, echo);
            return;
        }
        if let Some(number) = self.signal_for(raw) {
            self.interrupt(echo, shown_for(number));
            return;
        }
        let Some(b) = self.translate(raw) else { return };
        let attributes = self.attributes;
        if !attributes.canonical() {
            if attributes.echoes() {
                echo(&[b]);
            }
            self.ready.push_back(b);
            return;
        }
        if self.skip_escape(b) {
            return;
        }
        self.edit(b, echo);
    }

    fn interrupt(&mut self, echo: &mut impl FnMut(&[u8]), shown: &[u8]) {
        if self.attributes.echoes() {
            echo(shown);
        }
        self.line.clear();
        self.ready.clear();
        self.end = true;
    }

    fn skip_escape(&mut self, b: u8) -> bool {
        match self.escape {
            Escape::Start => {
                self.escape = if b == b'[' { Escape::Csi } else { Escape::None };
                true
            }
            Escape::Csi => {
                if (0x40..=0x7e).contains(&b) {
                    self.escape = Escape::None;
                }
                true
            }
            Escape::None if b == ESC => {
                self.escape = Escape::Start;
                true
            }
            Escape::None => false,
        }
    }

    fn append(&mut self, b: u8, echo: &mut impl FnMut(&[u8])) {
        if self.line.len() >= LINE_LIMIT {
            return;
        }
        self.line.push(b);
        if self.attributes.echoes() {
            echo(&[b]);
        }
    }

    fn erase_character(&mut self) -> bool {
        while let Some(b) = self.line.pop() {
            if b & CONTINUATION_MASK != CONTINUATION {
                return true;
            }
        }
        false
    }

    fn erase_word(&mut self) -> usize {
        let is_blank = |line: &[u8]| line.last().is_some_and(|b| matches!(b, b' ' | b'\t'));
        let mut erased = 0;
        while is_blank(&self.line) && self.erase_character() {
            erased += 1;
        }
        while !is_blank(&self.line) && self.erase_character() {
            erased += 1;
        }
        erased
    }

    fn edit(&mut self, b: u8, echo: &mut impl FnMut(&[u8])) {
        let attributes = self.attributes;
        let shown = attributes.echoes();
        let extended = attributes.lflag & IEXTEN != 0;
        if b == b'\n' || special(&attributes, VEOL, b) {
            self.line.push(b);
            if shown || attributes.lflag & ECHONL != 0 {
                echo(&[b]);
            }
            self.ready.extend(self.line.drain(..));
        } else if special(&attributes, VERASE, b) || special(&attributes, VERASE2, b) {
            if self.erase_character() && shown && attributes.lflag & ECHOE != 0 {
                echo(ERASE);
            }
        } else if extended && special(&attributes, VLNEXT, b) {
            self.literal = true;
        } else if extended && special(&attributes, VWERASE, b) {
            let erased = self.erase_word();
            if shown && attributes.lflag & ECHOE != 0 {
                (0..erased).for_each(|_| echo(ERASE));
            }
        } else if special(&attributes, VKILL, b) {
            let mut erased = 0;
            while self.erase_character() {
                erased += 1;
            }
            if shown && attributes.lflag & ECHOK != 0 {
                (0..erased).for_each(|_| echo(ERASE));
            }
        } else if special(&attributes, VEOF, b) {
            match self.line.is_empty() {
                true => self.end = true,
                false => self.ready.extend(self.line.drain(..)),
            }
        } else if (b == b'\t' || b >= 0x20) && b != 0x7f {
            self.append(b, echo);
        }
    }
}

pub fn shown_for(number: u8) -> &'static [u8] {
    match number {
        SIGINT => b"^C\n",
        SIGQUIT => b"^\\\n",
        _ => b"^Z\n",
    }
}
