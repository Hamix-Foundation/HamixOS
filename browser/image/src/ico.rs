use alloc::vec;

use crate::reader::Reader;
use crate::{Bitmap, ImageError, area, opaque, png, premultiplied};

const BITMAP_HEADER: usize = 40;

fn best(data: &[u8]) -> Result<&[u8], ImageError> {
    let mut reader = Reader::new(data);
    reader.take(4)?;
    let count = reader.little16()?;
    let mut chosen: Option<(u32, usize, usize)> = None;
    for _ in 0..count {
        let edge = match reader.byte()? {
            0 => 256,
            n => u32::from(n),
        };
        reader.take(7)?;
        let (length, offset) = (reader.little32()? as usize, reader.little32()? as usize);
        if chosen.is_none_or(|(e, ..)| edge > e) {
            chosen = Some((edge, offset, length));
        }
    }
    let (_, offset, length) = chosen.ok_or(ImageError::Malformed)?;
    data.get(offset..)
        .and_then(|d| d.get(..length))
        .ok_or(ImageError::Truncated)
}

pub fn size(data: &[u8]) -> Result<(u32, u32), ImageError> {
    let image = best(data)?;
    if image.starts_with(&[0x89, b'P']) {
        return png::size(image);
    }
    let mut reader = Reader::new(image);
    reader.take(4)?;
    let (width, height) = (reader.little32()?, reader.little32()? / 2);
    area(width, height)?;
    Ok((width, height))
}

pub fn decode(data: &[u8]) -> Result<Bitmap, ImageError> {
    let image = best(data)?;
    if image.starts_with(&[0x89, b'P']) {
        return png::decode(image);
    }
    let (width, height) = size(data)?;
    let mut reader = Reader::new(image);
    reader.take(14)?;
    let depth = usize::from(reader.little16()?);
    if reader.little32()? != 0 {
        return Err(ImageError::Unsupported);
    }
    reader.take(BITMAP_HEADER - 20)?;
    let palette = match depth {
        1 | 4 | 8 => reader.take(4 << depth)?,
        24 | 32 => &[],
        _ => return Err(ImageError::Unsupported),
    };
    let columns = width as usize;
    let stride = (columns * depth).div_ceil(32) * 4;
    let colors = reader.take(stride * height as usize)?;
    let mask_stride = columns.div_ceil(32) * 4;
    let mask = reader.take(mask_stride * height as usize).unwrap_or(&[]);
    let mut pixels = vec![0u32; area(width, height)?];
    for (y, row) in pixels.chunks_exact_mut(columns).rev().enumerate() {
        let line = &colors[y * stride..];
        for (x, out) in row.iter_mut().enumerate() {
            let hidden = mask
                .get(y * mask_stride + x / 8)
                .is_some_and(|b| b >> (7 - x % 8) & 1 == 1);
            *out = match depth {
                32 => premultiplied(line[4 * x + 2], line[4 * x + 1], line[4 * x], line[4 * x + 3]),
                _ if hidden => 0,
                24 => opaque(line[3 * x + 2], line[3 * x + 1], line[3 * x]),
                _ => {
                    let bit = x * depth;
                    let index = usize::from(line[bit / 8] >> (8 - depth - bit % 8)) & ((1 << depth) - 1);
                    opaque(palette[4 * index + 2], palette[4 * index + 1], palette[4 * index])
                }
            };
        }
    }
    Ok(Bitmap { width, height, pixels })
}
