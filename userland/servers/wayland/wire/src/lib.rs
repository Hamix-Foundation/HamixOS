#![no_std]

extern crate alloc;

use alloc::vec::Vec;

pub const HEADER_BYTES: usize = 8;
pub const MAX_MESSAGE: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    Truncated,
    BadSize,
    BadString,
    NullObject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub object: u32,
    pub opcode: u16,
    pub size: usize,
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    let b = bytes.get(at..at + 4)?;
    Some(u32::from_ne_bytes([b[0], b[1], b[2], b[3]]))
}

const fn padded(length: usize) -> usize {
    (length + 3) & !3
}

pub fn header(bytes: &[u8]) -> Result<Option<Header>, WireError> {
    let (Some(object), Some(packed)) = (word(bytes, 0), word(bytes, 4)) else {
        return Ok(None);
    };
    let size = (packed >> 16) as usize;
    if !(HEADER_BYTES..=MAX_MESSAGE).contains(&size) || !size.is_multiple_of(4) {
        return Err(WireError::BadSize);
    }
    Ok(Some(Header {
        object,
        opcode: (packed & 0xffff) as u16,
        size,
    }))
}

pub struct Args<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Args<'a> {
    pub const fn new(body: &'a [u8]) -> Self {
        Self { data: body, at: 0 }
    }

    pub fn uint(&mut self) -> Result<u32, WireError> {
        let value = word(self.data, self.at).ok_or(WireError::Truncated)?;
        self.at += 4;
        Ok(value)
    }

    pub fn int(&mut self) -> Result<i32, WireError> {
        self.uint().map(|v| v as i32)
    }

    pub fn object(&mut self) -> Result<Option<u32>, WireError> {
        self.uint().map(|v| (v != 0).then_some(v))
    }

    pub fn new_id(&mut self) -> Result<u32, WireError> {
        self.object()?.ok_or(WireError::NullObject)
    }

    pub fn array(&mut self) -> Result<&'a [u8], WireError> {
        let length = self.uint()? as usize;
        let bytes = self.data.get(self.at..self.at + length).ok_or(WireError::Truncated)?;
        self.at += padded(length);
        if self.at > self.data.len() {
            return Err(WireError::Truncated);
        }
        Ok(bytes)
    }

    pub fn string(&mut self) -> Result<Option<&'a str>, WireError> {
        let bytes = self.array()?;
        match bytes.split_last() {
            None => Ok(None),
            Some((0, text)) => core::str::from_utf8(text).map(Some).map_err(|_| WireError::BadString),
            Some(_) => Err(WireError::BadString),
        }
    }
}

#[derive(Default)]
pub struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn consume(&mut self, count: usize) {
        self.bytes.drain(..count.min(self.bytes.len()));
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn message(&mut self, object: u32, opcode: u16) -> Message<'_> {
        let start = self.bytes.len();
        self.bytes.extend_from_slice(&object.to_ne_bytes());
        self.bytes.extend_from_slice(&u32::from(opcode).to_ne_bytes());
        Message { writer: self, start }
    }
}

pub struct Message<'w> {
    writer: &'w mut Writer,
    start: usize,
}

impl Message<'_> {
    pub fn uint(self, value: u32) -> Self {
        self.writer.bytes.extend_from_slice(&value.to_ne_bytes());
        self
    }

    pub fn int(self, value: i32) -> Self {
        self.uint(value as u32)
    }

    pub fn fixed(self, value: f32) -> Self {
        self.int((value * 256.0) as i32)
    }

    pub fn array(self, data: &[u8]) -> Self {
        let message = self.uint(data.len() as u32);
        message.writer.bytes.extend_from_slice(data);
        let pad = padded(data.len()) - data.len();
        message.writer.bytes.extend(core::iter::repeat_n(0, pad));
        message
    }

    pub fn string(self, text: &str) -> Self {
        let length = text.len() + 1;
        let message = self.uint(length as u32);
        message.writer.bytes.extend_from_slice(text.as_bytes());
        message
            .writer
            .bytes
            .extend(core::iter::repeat_n(0, padded(length) - text.len()));
        message
    }
}

impl Drop for Message<'_> {
    fn drop(&mut self) {
        let size = (self.writer.bytes.len() - self.start) as u32;
        let at = self.start + 4;
        let opcode = word(&self.writer.bytes, at).unwrap_or(0);
        self.writer.bytes[at..at + 4].copy_from_slice(&(size << 16 | opcode).to_ne_bytes());
    }
}
