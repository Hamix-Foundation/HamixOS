use core::ops::Range;

const HEADER_BYTES: usize = 12;
const CHUNK_HEADER_BYTES: usize = 8;
const FORMAT_BYTES: usize = 16;
const PCM: u16 = 1;
const SAMPLE_BITS: u16 = 16;
const CHANNELS: core::ops::RangeInclusive<u8> = 1..=2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    pub channels: u8,
    pub rate: u32,
    pub samples: Range<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WavError {
    NotWave,
    Truncated,
    Unsupported,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

struct Layout {
    channels: u8,
    rate: u32,
}

fn layout(body: &[u8]) -> Result<Layout, WavError> {
    if body.len() < FORMAT_BYTES {
        return Err(WavError::Truncated);
    }
    let field = |at| u16_at(body, at).ok_or(WavError::Truncated);
    let (tag, channels, bits) = (field(0)?, field(2)?, field(14)?);
    let rate = u32_at(body, 4).ok_or(WavError::Truncated)?;
    let channels = u8::try_from(channels).map_err(|_| WavError::Unsupported)?;
    if tag != PCM || bits != SAMPLE_BITS || !CHANNELS.contains(&channels) || rate == 0 {
        return Err(WavError::Unsupported);
    }
    Ok(Layout { channels, rate })
}

pub fn parse(bytes: &[u8]) -> Result<Clip, WavError> {
    if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(WavError::NotWave);
    }
    let mut at = HEADER_BYTES;
    let mut format = None;
    while at + CHUNK_HEADER_BYTES <= bytes.len() {
        let id = &bytes[at..at + 4];
        let declared = u32_at(bytes, at + 4).ok_or(WavError::Truncated)? as usize;
        let start = at + CHUNK_HEADER_BYTES;
        let end = start.saturating_add(declared).min(bytes.len());
        match id {
            b"fmt " => format = Some(layout(&bytes[start..end])?),
            b"data" => {
                let Layout { channels, rate } = format.ok_or(WavError::NotWave)?;
                let frame = usize::from(channels) * usize::from(SAMPLE_BITS / 8);
                let whole = (end - start) / frame * frame;
                return Ok(Clip {
                    channels,
                    rate,
                    samples: start..start + whole,
                });
            }
            _ => {}
        }
        at = start.saturating_add(declared).saturating_add(declared & 1);
    }
    Err(WavError::Truncated)
}
