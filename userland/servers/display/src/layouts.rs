use alloc::vec::Vec;

use hxkeymap::{LayoutNumber, MAX_GROUPS, Pass, Shortcut, Switch};
use hxproto::Bytes;
use hxproto::window::{Error, Keyboard, MAX_LAYOUTS};

const _: () = assert!(MAX_LAYOUTS == MAX_GROUPS);

pub struct Layouts {
    chosen: Vec<LayoutNumber>,
    current: usize,
    switch: Switch,
}

impl Default for Layouts {
    fn default() -> Self {
        Self {
            chosen: Vec::from([LayoutNumber::default()]),
            current: 0,
            switch: Switch::default(),
        }
    }
}

impl Layouts {
    pub fn current(&self) -> u8 {
        self.chosen.get(self.current).copied().unwrap_or_default().number()
    }

    pub fn key(&mut self, code: u16, action: u8) -> Pass {
        match self.chosen.len() {
            0 | 1 => Pass::On,
            _ => self.switch.key(code, action),
        }
    }

    pub fn advance(&mut self) -> bool {
        let before = self.current;
        self.current = (before + 1) % self.chosen.len().max(1);
        self.current != before
    }

    pub fn choose(&mut self, number: u8) -> Result<bool, Error> {
        let place = self.chosen.iter().position(|l| l.number() == number);
        let place = place.ok_or(Error::BadLayout)?;
        Ok(core::mem::replace(&mut self.current, place) != place)
    }

    pub fn set(&mut self, numbers: &[u8], shortcut: u8) -> Result<(), Error> {
        let shortcut = Shortcut::from_number(shortcut).ok_or(Error::BadLayout)?;
        let known = numbers.iter().map(|&n| LayoutNumber::new(n));
        let chosen: Vec<LayoutNumber> = known.collect::<Option<_>>().ok_or(Error::BadLayout)?;
        if chosen.is_empty() {
            return Err(Error::BadLayout);
        }
        let current = self.current();
        self.current = chosen.iter().position(|l| l.number() == current).unwrap_or(0);
        self.chosen = chosen;
        self.switch.set(shortcut);
        Ok(())
    }

    pub fn describe(&self) -> Keyboard {
        let numbers: Vec<u8> = self.chosen.iter().map(|l| l.number()).collect();
        Keyboard {
            layouts: Bytes::from_slice(&numbers).unwrap_or_default(),
            current: self.current(),
            shortcut: self.switch.shortcut().number(),
        }
    }
}
