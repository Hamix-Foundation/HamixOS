use alloc::vec;
use alloc::vec::Vec;

use crate::reader::Reader;
use crate::{Bitmap, ImageError, area, premultiplied};

const SIGNATURE: usize = 8;
const PASSES: [(u32, u32, u32, u32); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Gray,
    Rgb,
    Palette,
    GrayAlpha,
    Rgba,
}

impl Kind {
    const fn channels(self) -> usize {
        match self {
            Self::Gray | Self::Palette => 1,
            Self::GrayAlpha => 2,
            Self::Rgb => 3,
            Self::Rgba => 4,
        }
    }
}

struct Header {
    width: u32,
    height: u32,
    depth: u8,
    kind: Kind,
    interlaced: bool,
}

fn header(reader: &mut Reader) -> Result<Header, ImageError> {
    reader.take(SIGNATURE)?;
    if reader.big32()? != 13 || reader.take(4)? != b"IHDR" {
        return Err(ImageError::Malformed);
    }
    let (width, height) = (reader.big32()?, reader.big32()?);
    let depth = reader.byte()?;
    let kind = match (reader.byte()?, depth) {
        (0, 1 | 2 | 4 | 8 | 16) => Kind::Gray,
        (2, 8 | 16) => Kind::Rgb,
        (3, 1 | 2 | 4 | 8) => Kind::Palette,
        (4, 8 | 16) => Kind::GrayAlpha,
        (6, 8 | 16) => Kind::Rgba,
        _ => return Err(ImageError::Malformed),
    };
    let interlaced = match reader.take(3)? {
        [0, 0, 0] => false,
        [0, 0, 1] => true,
        _ => return Err(ImageError::Malformed),
    };
    reader.take(4)?;
    area(width, height)?;
    Ok(Header {
        width,
        height,
        depth,
        kind,
        interlaced,
    })
}

pub fn size(data: &[u8]) -> Result<(u32, u32), ImageError> {
    header(&mut Reader::new(data)).map(|h| (h.width, h.height))
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (i16::from(a), i16::from(b), i16::from(c));
    let p = ia + ib - ic;
    let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
    match (pa <= pb && pa <= pc, pb <= pc) {
        (true, _) => a,
        (false, true) => b,
        _ => c,
    }
}

fn unfilter(filter: u8, row: &mut [u8], above: &[u8], step: usize) -> Result<(), ImageError> {
    match filter {
        0 => {}
        1 => {
            for i in step..row.len() {
                row[i] = row[i].wrapping_add(row[i - step]);
            }
        }
        2 => row.iter_mut().zip(above).for_each(|(x, up)| *x = x.wrapping_add(*up)),
        3 => {
            for i in 0..row.len() {
                let left = if i >= step { row[i - step] } else { 0 };
                row[i] = row[i].wrapping_add(((u16::from(left) + u16::from(above[i])) / 2) as u8);
            }
        }
        4 => {
            for i in 0..row.len() {
                let (left, corner) = match i >= step {
                    true => (row[i - step], above[i - step]),
                    false => (0, 0),
                };
                row[i] = row[i].wrapping_add(paeth(left, above[i], corner));
            }
        }
        _ => return Err(ImageError::Malformed),
    }
    Ok(())
}

struct Palette {
    colors: Vec<u32>,
    transparent: Option<[u16; 3]>,
}

fn sample(row: &[u8], index: usize, depth: u8) -> u16 {
    match depth {
        16 => u16::from_be_bytes([row[2 * index], row[2 * index + 1]]),
        8 => u16::from(row[index]),
        _ => {
            let bits = usize::from(depth);
            let at = index * bits;
            let shift = 8 - bits - at % 8;
            u16::from(row[at / 8] >> shift) & ((1 << bits) - 1)
        }
    }
}

fn widen(value: u16, depth: u8) -> u8 {
    match depth {
        16 => (value >> 8) as u8,
        8 => value as u8,
        _ => (value * 255 / ((1 << depth) - 1)) as u8,
    }
}

fn pixel(h: &Header, palette: &Palette, row: &[u8], x: usize) -> u32 {
    let at = |c: usize| sample(row, x * h.kind.channels() + c, h.depth);
    let byte = |c: usize| widen(at(c), h.depth);
    match h.kind {
        Kind::Palette => palette.colors.get(usize::from(at(0))).copied().unwrap_or(0xff00_0000),
        Kind::Gray => {
            let alpha = if palette.transparent.is_some_and(|t| t[0] == at(0)) {
                0
            } else {
                255
            };
            let g = byte(0);
            premultiplied(g, g, g, alpha)
        }
        Kind::GrayAlpha => {
            let g = byte(0);
            premultiplied(g, g, g, byte(1))
        }
        Kind::Rgb => {
            let hidden = palette.transparent.is_some_and(|t| t == [at(0), at(1), at(2)]);
            premultiplied(byte(0), byte(1), byte(2), if hidden { 0 } else { 255 })
        }
        Kind::Rgba => premultiplied(byte(0), byte(1), byte(2), byte(3)),
    }
}

pub fn decode(data: &[u8]) -> Result<Bitmap, ImageError> {
    let mut reader = Reader::new(data);
    let h = header(&mut reader)?;
    let mut packed = Vec::new();
    let mut palette = Palette {
        colors: Vec::new(),
        transparent: None,
    };
    let mut alphas: &[u8] = &[];
    while let Ok(length) = reader.big32() {
        let kind = reader.take(4)?;
        let body = match reader.take(length as usize) {
            Ok(body) => body,
            Err(_) if kind == b"IDAT" => reader.rest(),
            Err(e) => return Err(e),
        };
        match kind {
            b"IDAT" => packed.extend_from_slice(body),
            b"PLTE" => {
                let colors = body.as_chunks::<3>().0.iter().map(|c| crate::opaque(c[0], c[1], c[2]));
                palette.colors = colors.collect();
            }
            b"tRNS" => {
                alphas = body;
                let mut values = body.as_chunks::<2>().0.iter().map(|b| u16::from_be_bytes(*b));
                if h.kind != Kind::Palette
                    && let Some(first) = values.next()
                {
                    palette.transparent = Some([first, values.next().unwrap_or(0), values.next().unwrap_or(0)]);
                }
            }
            b"IEND" => break,
            _ => {}
        }
        if reader.take(4).is_err() {
            break;
        }
    }
    for (color, alpha) in palette.colors.iter_mut().zip(alphas) {
        let [b, g, r, _] = color.to_le_bytes();
        *color = premultiplied(r, g, b, *alpha);
    }
    let bits = h.kind.channels() * usize::from(h.depth);
    let row_bytes = |width: u32| (width as usize * bits).div_ceil(8);
    let single = [(0, 0, 1, 1)];
    let passes: &[(u32, u32, u32, u32)] = if h.interlaced { &PASSES } else { &single };
    let sizes = passes.iter().map(|&(x, y, dx, dy)| {
        let across = h.width.saturating_sub(x).div_ceil(dx);
        let down = h.height.saturating_sub(y).div_ceil(dy);
        (across, if across == 0 { 0 } else { down })
    });
    let sizes: Vec<(u32, u32)> = sizes.collect();
    let total: usize = sizes.iter().map(|&(w, d)| (row_bytes(w) + 1) * d as usize).sum();
    let mut raw = hxweb_inflate::zlib(&packed, total).map_err(|_| ImageError::Malformed)?;
    if raw.len() < total {
        return Err(ImageError::Truncated);
    }
    let mut pixels = vec![0u32; area(h.width, h.height)?];
    let step = bits.div_ceil(8);
    let mut rest = raw.as_mut_slice();
    for (&(x0, y0, dx, dy), &(across, down)) in passes.iter().zip(&sizes) {
        let bytes = row_bytes(across);
        let mut above = vec![0u8; bytes];
        for line in 0..down {
            let (head, tail) = rest.split_at_mut(bytes + 1);
            rest = tail;
            let (filter, row) = head.split_at_mut(1);
            unfilter(filter[0], row, &above, step)?;
            let start = (y0 + line * dy) as usize * h.width as usize + x0 as usize;
            let targets = pixels[start..].iter_mut().step_by(dx as usize);
            targets
                .take(across as usize)
                .enumerate()
                .for_each(|(x, out)| *out = pixel(&h, &palette, row, x));
            above.copy_from_slice(row);
        }
    }
    Ok(Bitmap {
        width: h.width,
        height: h.height,
        pixels,
    })
}
