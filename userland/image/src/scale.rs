use alloc::vec;
use alloc::vec::Vec;

use crate::{Bitmap, ImageError, area};

const ONE: u64 = 1 << 16;

struct Span {
    start: usize,
    weights: Vec<u32>,
}

fn spans(from: u32, to: u32) -> Vec<Span> {
    let step = u64::from(from) * ONE / u64::from(to);
    let limit = u64::from(from) * ONE;
    (0..u64::from(to))
        .map(|i| {
            if step >= ONE {
                let (begin, end) = (i * step, ((i + 1) * step).min(limit));
                let (first, last) = (begin / ONE, (end - 1) / ONE);
                let weights =
                    (first..=last).map(|p| (end.min((p + 1) * ONE) - begin.max(p * ONE)) * ONE / (end - begin));
                let mut weights: Vec<u32> = weights.map(|w| w as u32).collect();
                let lost = ONE as u32 - weights.iter().sum::<u32>();
                weights[0] += lost;
                return Span {
                    start: first as usize,
                    weights,
                };
            }
            let centre = (i * step + step / 2).saturating_sub(ONE / 2);
            let first = centre / ONE;
            let part = (centre % ONE) as u32;
            match first + 1 < u64::from(from) {
                true => Span {
                    start: first as usize,
                    weights: vec![ONE as u32 - part, part],
                },
                false => Span {
                    start: first as usize,
                    weights: vec![ONE as u32],
                },
            }
        })
        .collect()
}

fn blend(pixels: impl Iterator<Item = u32>, weights: &[u32]) -> u32 {
    let mut sums = [0x8000u64; 4];
    for (pixel, weight) in pixels.zip(weights) {
        for (sum, byte) in sums.iter_mut().zip(pixel.to_le_bytes()) {
            *sum += u64::from(byte) * u64::from(*weight);
        }
    }
    u32::from_le_bytes(sums.map(|s| (s >> 16).min(255) as u8))
}

impl Bitmap {
    pub fn is_opaque(&self) -> bool {
        self.pixels.iter().all(|p| p >> 24 == 0xff)
    }

    pub fn resized(&self, width: u32, height: u32) -> Result<Self, ImageError> {
        area(width, height)?;
        if (width, height) == (self.width, self.height) {
            return Ok(self.clone());
        }
        let columns = spans(self.width, width);
        let mut narrow = Vec::with_capacity(width as usize * self.height as usize);
        for row in self.pixels.chunks_exact(self.width as usize) {
            narrow.extend(
                columns
                    .iter()
                    .map(|s| blend(row[s.start..].iter().copied(), &s.weights)),
            );
        }
        let stride = width as usize;
        let mut pixels = Vec::with_capacity(area(width, height)?);
        for span in spans(self.height, height) {
            let top = span.start * stride;
            pixels.extend((0..stride).map(|x| blend(narrow[top + x..].iter().step_by(stride).copied(), &span.weights)));
        }
        Ok(Self { width, height, pixels })
    }
}
