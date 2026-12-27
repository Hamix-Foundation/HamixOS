use alloc::vec;
use alloc::vec::Vec;

use crate::reader::Reader;
use crate::{Bitmap, ImageError, area, opaque};

const EXTENSION: u8 = 0x21;
const IMAGE: u8 = 0x2c;
const TRAILER: u8 = 0x3b;
const GRAPHIC_CONTROL: u8 = 0xf9;
const MAX_CODES: usize = 4096;
const HEADER: usize = 6;

pub fn size(data: &[u8]) -> Result<(u32, u32), ImageError> {
    let mut reader = Reader::new(data);
    reader.take(HEADER)?;
    let (width, height) = (u32::from(reader.little16()?), u32::from(reader.little16()?));
    area(width, height)?;
    Ok((width, height))
}

fn colors(reader: &mut Reader, flags: u8) -> Result<Vec<u32>, ImageError> {
    let count = 2usize << (flags & 7);
    let bytes = reader.take(3 * count)?;
    Ok(bytes
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| opaque(c[0], c[1], c[2]))
        .collect())
}

fn blocks(reader: &mut Reader) -> Result<Vec<u8>, ImageError> {
    let mut out = Vec::new();
    loop {
        match reader.byte()? {
            0 => return Ok(out),
            length => out.extend_from_slice(reader.take(usize::from(length))?),
        }
    }
}

fn unpack(data: &[u8], minimum: u8, wanted: usize) -> Result<Vec<u8>, ImageError> {
    if !(1..=11).contains(&minimum) {
        return Err(ImageError::Malformed);
    }
    let clear = 1usize << minimum;
    let end = clear + 1;
    let mut table: Vec<(u16, u8, u16)> = (0..clear + 2).map(|i| (0, i as u8, 1)).collect();
    let mut out = Vec::with_capacity(wanted);
    let mut width = u32::from(minimum) + 1;
    let mut previous: Option<usize> = None;
    let (mut hold, mut count) = (0u32, 0u32);
    let mut bytes = data.iter();
    while out.len() < wanted {
        while count < width {
            let Some(byte) = bytes.next() else {
                out.resize(wanted, 0);
                return Ok(out);
            };
            hold |= u32::from(*byte) << count;
            count += 8;
        }
        let code = (hold & ((1 << width) - 1)) as usize;
        hold >>= width;
        count -= width;
        if code == clear {
            table.truncate(clear + 2);
            width = u32::from(minimum) + 1;
            previous = None;
            continue;
        }
        if code == end {
            break;
        }
        let source = match (previous, code < table.len()) {
            (_, true) => code,
            (Some(before), false) if code == table.len() => before,
            _ => return Err(ImageError::Malformed),
        };
        let length = usize::from(table[source].2);
        let start = out.len();
        out.resize(start + length, 0);
        let mut at = source;
        for slot in out[start..].iter_mut().rev() {
            *slot = table[at].1;
            at = usize::from(table[at].0);
        }
        let first = out[start];
        if source != code {
            out.push(first);
        }
        if let Some(before) = previous
            && table.len() < MAX_CODES
        {
            table.push((before as u16, first, table[before].2 + 1));
            if table.len() == 1 << width && width < 12 {
                width += 1;
            }
        }
        previous = Some(code);
    }
    out.resize(wanted, 0);
    Ok(out)
}

fn rows(height: usize, interlaced: bool) -> Vec<usize> {
    match interlaced {
        false => (0..height).collect(),
        true => [(0, 8), (4, 8), (2, 4), (1, 2)]
            .into_iter()
            .flat_map(|(start, step)| (start..height).step_by(step))
            .collect(),
    }
}

pub fn decode(data: &[u8]) -> Result<Bitmap, ImageError> {
    let (width, height) = size(data)?;
    let mut reader = Reader::new(data);
    reader.take(HEADER + 4)?;
    let flags = reader.byte()?;
    reader.take(2)?;
    let global = match flags & 0x80 != 0 {
        true => colors(&mut reader, flags)?,
        false => Vec::new(),
    };
    let mut transparent = None;
    loop {
        match reader.byte()? {
            EXTENSION => {
                let kind = reader.byte()?;
                let body = blocks(&mut reader)?;
                if let (GRAPHIC_CONTROL, [flags, _, _, index, ..]) = (kind, body.as_slice()) {
                    transparent = (flags & 1 != 0).then_some(*index);
                }
            }
            IMAGE => break,
            TRAILER => return Err(ImageError::Malformed),
            _ => return Err(ImageError::Malformed),
        }
    }
    let left = usize::from(reader.little16()?);
    let top = usize::from(reader.little16()?);
    let across = u32::from(reader.little16()?);
    let down = u32::from(reader.little16()?);
    let flags = reader.byte()?;
    let palette = match flags & 0x80 != 0 {
        true => colors(&mut reader, flags)?,
        false => global,
    };
    let minimum = reader.byte()?;
    let packed = blocks(&mut reader).unwrap_or_else(|_| reader.rest().to_vec());
    let indices = unpack(&packed, minimum, area(across, down)?)?;
    let mut pixels = vec![0u32; area(width, height)?];
    let order = rows(down as usize, flags & 0x40 != 0);
    for (line, y) in indices.chunks_exact(across as usize).zip(order) {
        if top + y >= height as usize || left >= width as usize {
            continue;
        }
        let start = (top + y) * width as usize;
        let row = &mut pixels[start + left..start + width as usize];
        for (out, index) in row.iter_mut().zip(line) {
            if Some(*index) != transparent {
                *out = palette.get(usize::from(*index)).copied().unwrap_or(0xff00_0000);
            }
        }
    }
    Ok(Bitmap { width, height, pixels })
}
