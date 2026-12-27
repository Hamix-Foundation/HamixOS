use alloc::string::String;
use alloc::vec::Vec;

use hxdraw::{Color, Rect};

#[derive(Default)]
pub struct Writer {
    pub bytes: Vec<u8>,
}

impl Writer {
    pub fn byte(&mut self, value: u8) {
        self.bytes.push(value);
    }

    pub fn flag(&mut self, value: bool) {
        self.byte(u8::from(value));
    }

    pub fn number(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub fn signed(&mut self, value: i32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub fn real(&mut self, value: f32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub fn block(&mut self, value: &[u8]) {
        self.number(value.len() as u32);
        self.bytes.extend_from_slice(value);
    }

    pub fn text(&mut self, value: &str) {
        self.block(value.as_bytes());
    }

    pub fn color(&mut self, value: Color) {
        self.number(value.0);
    }

    pub fn rect(&mut self, value: Rect) {
        self.signed(value.x);
        self.signed(value.y);
        self.number(value.width);
        self.number(value.height);
    }
}

pub struct Reader<'a> {
    bytes: &'a [u8],
}

const MAX_COORDINATE: i32 = 1 << 24;
const MAX_REAL: f32 = MAX_COORDINATE as f32;

impl<'a> Reader<'a> {
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    pub const fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub const fn remaining(&self) -> usize {
        self.bytes.len()
    }

    fn fixed<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, tail) = self.bytes.split_first_chunk::<N>()?;
        self.bytes = tail;
        Some(*head)
    }

    pub fn byte(&mut self) -> Option<u8> {
        self.fixed::<1>().map(|b| b[0])
    }

    pub fn flag(&mut self) -> Option<bool> {
        match self.byte()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub fn number(&mut self) -> Option<u32> {
        self.fixed().map(u32::from_le_bytes)
    }

    pub fn signed(&mut self) -> Option<i32> {
        self.fixed().map(i32::from_le_bytes)
    }

    pub fn coordinate(&mut self) -> Option<i32> {
        self.signed().filter(|v| (-MAX_COORDINATE..=MAX_COORDINATE).contains(v))
    }

    pub fn real(&mut self) -> Option<f32> {
        self.fixed()
            .map(f32::from_le_bytes)
            .filter(|v| (-MAX_REAL..=MAX_REAL).contains(v))
    }

    pub fn block(&mut self) -> Option<&'a [u8]> {
        let length = self.number()? as usize;
        let (head, tail) = self.bytes.split_at_checked(length)?;
        self.bytes = tail;
        Some(head)
    }

    pub fn text(&mut self) -> Option<String> {
        core::str::from_utf8(self.block()?).ok().map(String::from)
    }

    pub fn color(&mut self) -> Option<Color> {
        self.number().map(|v| {
            let alpha = v >> 24;
            let channel = |shift: u32| ((v >> shift) & 0xff).min(alpha) << shift;
            Color(alpha << 24 | channel(16) | channel(8) | channel(0))
        })
    }

    pub fn rect(&mut self) -> Option<Rect> {
        let (x, y) = (self.coordinate()?, self.coordinate()?);
        let (width, height) = (self.number()?, self.number()?);
        let limit = MAX_COORDINATE as u32;
        (width <= limit && height <= limit).then_some(Rect::new(x, y, width, height))
    }
}
