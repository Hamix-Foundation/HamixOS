mod bits;
mod lossless;
mod lossy;
mod tables;

use alloc::vec;
use alloc::vec::Vec;

use crate::reader::Reader;
use crate::{Bitmap, ImageError, area, premultiplied};

const RIFF_HEADER: usize = 12;
const FRAME_HEADER: usize = 16;
const EXTENDED_HEADER: usize = 10;

struct Chunk<'a> {
    name: [u8; 4],
    data: &'a [u8],
}

struct Chunks<'a> {
    rest: &'a [u8],
}

impl<'a> Iterator for Chunks<'a> {
    type Item = Chunk<'a>;

    fn next(&mut self) -> Option<Chunk<'a>> {
        let (head, body) = self.rest.split_first_chunk::<8>()?;
        let [a, b, c, d, length @ ..] = *head;
        let length = u32::from_le_bytes(length) as usize;
        let data = &body[..length.min(body.len())];
        self.rest = body.get(length.saturating_add(length & 1)..).unwrap_or_default();
        Some(Chunk {
            name: [a, b, c, d],
            data,
        })
    }
}

fn chunks(data: &[u8]) -> Chunks<'_> {
    Chunks {
        rest: data.get(RIFF_HEADER..).unwrap_or_default(),
    }
}

fn little24(reader: &mut Reader) -> Result<u32, ImageError> {
    Ok(u32::from(reader.little16()?) | u32::from(reader.byte()?) << 16)
}

fn canvas(data: &[u8]) -> Result<(u32, u32), ImageError> {
    let mut reader = Reader::new(data.get(4..EXTENDED_HEADER).ok_or(ImageError::Truncated)?);
    Ok((little24(&mut reader)? + 1, little24(&mut reader)? + 1))
}

pub fn size(data: &[u8]) -> Result<(u32, u32), ImageError> {
    for chunk in chunks(data) {
        let size = match &chunk.name {
            b"VP8X" => canvas(chunk.data)?,
            b"VP8 " => lossy::size(chunk.data)?,
            b"VP8L" => lossless::size(chunk.data)?,
            _ => continue,
        };
        area(size.0, size.1)?;
        return Ok(size);
    }
    Err(ImageError::Truncated)
}

fn unfilter(alpha: &mut [u8], width: usize, filter: u8) {
    for at in 1..alpha.len() {
        let (x, y) = (at % width, at / width);
        let guess = match (filter, x, y) {
            (0, ..) => return,
            (_, _, 0) => alpha[at - 1],
            (_, 0, _) | (2, ..) => alpha[at - width],
            (1, ..) => alpha[at - 1],
            _ => {
                let (left, above) = (i16::from(alpha[at - 1]), i16::from(alpha[at - width]));
                (left + above - i16::from(alpha[at - width - 1])).clamp(0, 255) as u8
            }
        };
        alpha[at] = alpha[at].wrapping_add(guess);
    }
}

fn alpha_plane(data: &[u8], width: u32, height: u32) -> Result<Vec<u8>, ImageError> {
    let (flags, data) = data.split_first().ok_or(ImageError::Truncated)?;
    let count = area(width, height)?;
    let mut alpha = match flags & 3 {
        0 => data.get(..count).ok_or(ImageError::Truncated)?.to_vec(),
        1 => {
            let pixels = lossless::decode_plain(data, width, height)?;
            pixels.into_iter().map(|p| (p >> 8) as u8).collect()
        }
        _ => return Err(ImageError::Unsupported),
    };
    unfilter(&mut alpha, width as usize, flags >> 2 & 3);
    Ok(alpha)
}

fn still<'a>(chunks: impl Iterator<Item = Chunk<'a>>) -> Result<Bitmap, ImageError> {
    let mut alpha = None;
    for chunk in chunks {
        match &chunk.name {
            b"ALPH" => alpha = Some(chunk.data),
            b"VP8L" => return lossless::decode(chunk.data),
            b"VP8 " => {
                let mut bitmap = lossy::decode(chunk.data)?;
                let alpha = alpha.and_then(|a| alpha_plane(a, bitmap.width, bitmap.height).ok());
                for (pixel, alpha) in bitmap.pixels.iter_mut().zip(alpha.into_iter().flatten()) {
                    let [b, g, r, _] = pixel.to_le_bytes();
                    *pixel = premultiplied(r, g, b, alpha);
                }
                return Ok(bitmap);
            }
            _ => {}
        }
    }
    Err(ImageError::Truncated)
}

fn first_frame(data: &[u8], (width, height): (u32, u32)) -> Result<Bitmap, ImageError> {
    let (head, rest) = data.split_at_checked(FRAME_HEADER).ok_or(ImageError::Truncated)?;
    let mut reader = Reader::new(head);
    let (left, top) = (2 * little24(&mut reader)?, 2 * little24(&mut reader)?);
    let frame = still(Chunks { rest })?;
    if (left, top, frame.width, frame.height) == (0, 0, width, height) {
        return Ok(frame);
    }
    let mut pixels = vec![0; area(width, height)?];
    let shown = frame.width.min(width.saturating_sub(left)) as usize;
    let rows = pixels.chunks_exact_mut(width as usize).skip(top as usize);
    for (row, from) in rows.zip(frame.pixels.chunks_exact(frame.width as usize)) {
        if shown > 0 {
            row[left as usize..][..shown].copy_from_slice(&from[..shown]);
        }
    }
    Ok(Bitmap { width, height, pixels })
}

pub fn decode(data: &[u8]) -> Result<Bitmap, ImageError> {
    let size = size(data)?;
    match chunks(data).find(|c| &c.name == b"ANMF") {
        Some(frame) => first_frame(frame.data, size),
        None => still(chunks(data)),
    }
}
