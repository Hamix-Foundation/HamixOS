#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod gif;
mod ico;
mod jpeg;
mod png;
mod reader;
mod scale;
mod webp;

use alloc::vec::Vec;

pub const MAX_PIXELS: usize = 24 << 20;
const MAX_EDGE: u32 = 1 << 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageError {
    UnknownFormat,
    Truncated,
    Malformed,
    Unsupported,
    TooLarge,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

fn scaled(value: u8, alpha: u8) -> u32 {
    let product = u32::from(value) * u32::from(alpha) + 0x80;
    (product + (product >> 8)) >> 8
}

pub(crate) const fn opaque(r: u8, g: u8, b: u8) -> u32 {
    0xff00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}

pub(crate) fn premultiplied(r: u8, g: u8, b: u8, a: u8) -> u32 {
    match a {
        0xff => opaque(r, g, b),
        0 => 0,
        _ => u32::from(a) << 24 | scaled(r, a) << 16 | scaled(g, a) << 8 | scaled(b, a),
    }
}

pub(crate) fn area(width: u32, height: u32) -> Result<usize, ImageError> {
    let pixels = width as usize * height as usize;
    match width {
        _ if pixels == 0 => Err(ImageError::Malformed),
        _ if width > MAX_EDGE || height > MAX_EDGE || pixels > MAX_PIXELS => Err(ImageError::TooLarge),
        _ => Ok(pixels),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Png,
    Jpeg,
    Gif,
    Icon,
    WebP,
}

fn format_of(data: &[u8]) -> Option<Format> {
    match data {
        [0x89, b'P', b'N', b'G', ..] => Some(Format::Png),
        [0xff, 0xd8, 0xff, ..] => Some(Format::Jpeg),
        [b'G', b'I', b'F', b'8', ..] => Some(Format::Gif),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(Format::WebP),
        [0, 0, 1, 0, ..] => Some(Format::Icon),
        _ => None,
    }
}

pub fn decode(data: &[u8]) -> Result<Bitmap, ImageError> {
    match format_of(data).ok_or(ImageError::UnknownFormat)? {
        Format::Png => png::decode(data),
        Format::Jpeg => jpeg::decode(data),
        Format::Gif => gif::decode(data),
        Format::Icon => ico::decode(data),
        Format::WebP => webp::decode(data),
    }
}

pub fn size(data: &[u8]) -> Result<(u32, u32), ImageError> {
    match format_of(data).ok_or(ImageError::UnknownFormat)? {
        Format::Png => png::size(data),
        Format::Jpeg => jpeg::size(data),
        Format::Gif => gif::size(data),
        Format::Icon => ico::size(data),
        Format::WebP => webp::size(data),
    }
}

#[cfg(test)]
mod tests;
