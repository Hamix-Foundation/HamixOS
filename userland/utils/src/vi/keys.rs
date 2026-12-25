use std::collections::VecDeque;

use hxposix::fd::{self, Fd};

const ESCAPE: u8 = 0x1b;
const SEQUENCE_WAIT_MS: i32 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
}

pub const fn ctrl(letter: char) -> Key {
    Key::Char((letter as u8 & 0x1f) as char)
}

pub const ESC: Key = Key::Char(ESCAPE as char);
pub const ENTER: Key = Key::Char('\r');

pub struct Keys {
    input: Fd,
    unread: VecDeque<u8>,
    replayed: VecDeque<Key>,
    recorded: Vec<Key>,
}

impl Keys {
    pub fn new(input: Fd) -> Self {
        Self {
            input,
            unread: VecDeque::new(),
            replayed: VecDeque::new(),
            recorded: Vec::new(),
        }
    }

    pub fn waiting(&self) -> bool {
        self.replayed.is_empty() && self.unread.is_empty() && !matches!(fd::readable_within(self.input, 0), Ok(true))
    }

    pub fn replay(&mut self, keys: &[Key]) {
        self.replayed = keys.iter().copied().collect();
    }

    pub fn stop_replay(&mut self) {
        self.replayed.clear();
    }

    pub fn forget_recorded(&mut self) {
        self.recorded.clear();
    }

    pub fn recorded(&self) -> &[Key] {
        &self.recorded
    }

    fn byte(&mut self) -> Option<u8> {
        if let Some(b) = self.unread.pop_front() {
            return Some(b);
        }
        let mut block = [0u8; 256];
        match fd::read(self.input, &mut block) {
            Ok(n) if n > 0 => {
                self.unread.extend(&block[1..n]);
                Some(block[0])
            }
            _ => None,
        }
    }

    fn byte_soon(&mut self) -> Option<u8> {
        let ready = !self.unread.is_empty() || matches!(fd::readable_within(self.input, SEQUENCE_WAIT_MS), Ok(true));
        ready.then(|| self.byte()).flatten()
    }

    pub fn next(&mut self) -> Option<Key> {
        let key = match self.replayed.pop_front() {
            Some(key) => key,
            None => self.read()?,
        };
        self.recorded.push(key);
        Some(key)
    }

    fn read(&mut self) -> Option<Key> {
        let first = self.byte()?;
        match first {
            ESCAPE => Some(self.sequence()),
            b if b.is_ascii() => Some(Key::Char(char::from(b))),
            b => Some(Key::Char(self.wide(b))),
        }
    }

    fn wide(&mut self, first: u8) -> char {
        let len = match first {
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => return char::REPLACEMENT_CHARACTER,
        };
        let mut bytes = vec![first];
        while bytes.len() < len {
            match self.byte_soon() {
                Some(b) if b & 0xc0 == 0x80 => bytes.push(b),
                Some(b) => {
                    self.unread.push_front(b);
                    break;
                }
                None => break,
            }
        }
        std::str::from_utf8(&bytes)
            .ok()
            .and_then(|s| s.chars().next())
            .unwrap_or(char::REPLACEMENT_CHARACTER)
    }

    fn sequence(&mut self) -> Key {
        let introducer = match self.byte_soon() {
            Some(b @ (b'[' | b'O')) => b,
            Some(b) => {
                self.unread.push_front(b);
                return ESC;
            }
            None => return ESC,
        };
        let mut parameters = Vec::new();
        loop {
            match self.byte_soon() {
                Some(b) if introducer == b'[' && (b.is_ascii_digit() || b == b';') => parameters.push(b),
                Some(b) => return named(&parameters, b).unwrap_or(ESC),
                None => return ESC,
            }
        }
    }
}

fn named(parameters: &[u8], last: u8) -> Option<Key> {
    Some(match (last, parameters) {
        (b'A', _) => Key::Up,
        (b'B', _) => Key::Down,
        (b'C', _) => Key::Right,
        (b'D', _) => Key::Left,
        (b'H', _) | (b'~', b"1" | b"7") => Key::Home,
        (b'F', _) | (b'~', b"4" | b"8") => Key::End,
        (b'~', b"3") => Key::Delete,
        (b'~', b"5") => Key::PageUp,
        (b'~', b"6") => Key::PageDown,
        _ => return None,
    })
}
