use alloc::vec::Vec;

use hxweb_scene::codec::{Reader, Writer};

const MAX_SPANS: u32 = 1024;
const MAX_EDGE: u32 = 1 << 13;

pub const UNKNOWN_LENGTH: u32 = u32::MAX;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Order {
    Open {
        film: u32,
        is_live: bool,
    },
    Feed {
        film: u32,
        part: u32,
        bytes: Vec<u8>,
    },
    Fill {
        film: u32,
        offset: u64,
        total: u64,
        bytes: Vec<u8>,
    },
    Refuse {
        film: u32,
    },
    Restart {
        film: u32,
        part: u32,
    },
    Cut {
        film: u32,
        part: u32,
        from: u32,
        to: u32,
    },
    Shift {
        film: u32,
        part: u32,
        is_back: bool,
        by: u32,
    },
    Finish {
        film: u32,
    },
    Play {
        film: u32,
    },
    Pause {
        film: u32,
    },
    Seek {
        film: u32,
        to: u32,
    },
    Sound {
        film: u32,
        volume: u8,
    },
    Speed {
        film: u32,
        percent: u32,
    },
    Fit {
        film: u32,
        width: u32,
        height: u32,
    },
    Close {
        film: u32,
    },
    Render {
        film: u32,
        acts: Vec<u8>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Paused,
    Playing,
    Waiting,
    Seeking,
    Ended,
}

const PACES: [Pace; 5] = [Pace::Paused, Pace::Playing, Pace::Waiting, Pace::Seeking, Pace::Ended];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Able {
        hard: Hardware,
    },
    Painter {
        works: bool,
    },
    Painted {
        film: u32,
    },
    Known {
        film: u32,
        length: u32,
        width: u32,
        height: u32,
        has_sound: bool,
    },
    Want {
        film: u32,
        offset: u64,
    },
    Loaded {
        film: u32,
        part: u32,
        spans: Vec<(u32, u32)>,
    },
    At {
        film: u32,
        time: u32,
        pace: Pace,
    },
    Failed {
        film: u32,
    },
    Frame {
        film: u32,
        width: u32,
        height: u32,
        opaque: bool,
        pixels: Vec<u32>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hardware {
    pub h264: bool,
    pub vp9: bool,
    pub av1: bool,
}

fn write_long(w: &mut Writer, value: u64) {
    w.number(value as u32);
    w.number((value >> 32) as u32);
}

fn read_long(r: &mut Reader) -> Option<u64> {
    Some(u64::from(r.number()?) | u64::from(r.number()?) << 32)
}

impl Order {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        let mut start = |kind: u8, film: &u32| {
            w.byte(kind);
            w.number(*film);
        };
        match self {
            Self::Open { film, is_live } => {
                start(0, film);
                w.flag(*is_live);
            }
            Self::Feed { film, part, bytes } => {
                start(1, film);
                w.number(*part);
                w.block(bytes);
            }
            Self::Fill {
                film,
                offset,
                total,
                bytes,
            } => {
                start(2, film);
                write_long(&mut w, *offset);
                write_long(&mut w, *total);
                w.block(bytes);
            }
            Self::Refuse { film } => start(3, film),
            Self::Restart { film, part } => {
                start(4, film);
                w.number(*part);
            }
            Self::Cut { film, part, from, to } => {
                start(5, film);
                w.number(*part);
                w.number(*from);
                w.number(*to);
            }
            Self::Finish { film } => start(6, film),
            Self::Play { film } => start(7, film),
            Self::Pause { film } => start(8, film),
            Self::Seek { film, to } => {
                start(9, film);
                w.number(*to);
            }
            Self::Sound { film, volume } => {
                start(10, film);
                w.byte(*volume);
            }
            Self::Speed { film, percent } => {
                start(11, film);
                w.number(*percent);
            }
            Self::Fit { film, width, height } => {
                start(12, film);
                w.number(*width);
                w.number(*height);
            }
            Self::Close { film } => start(13, film),
            Self::Render { film, acts } => {
                start(15, film);
                w.block(acts);
            }
            Self::Shift {
                film,
                part,
                is_back,
                by,
            } => {
                start(14, film);
                w.number(*part);
                w.flag(*is_back);
                w.number(*by);
            }
        }
        w.bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        let (kind, film) = (r.byte()?, r.number()?);
        Some(match kind {
            0 => Self::Open {
                film,
                is_live: r.flag()?,
            },
            1 => Self::Feed {
                film,
                part: r.number()?,
                bytes: r.block()?.to_vec(),
            },
            2 => Self::Fill {
                film,
                offset: read_long(&mut r)?,
                total: read_long(&mut r)?,
                bytes: r.block()?.to_vec(),
            },
            3 => Self::Refuse { film },
            4 => Self::Restart {
                film,
                part: r.number()?,
            },
            5 => Self::Cut {
                film,
                part: r.number()?,
                from: r.number()?,
                to: r.number()?,
            },
            6 => Self::Finish { film },
            7 => Self::Play { film },
            8 => Self::Pause { film },
            9 => Self::Seek { film, to: r.number()? },
            10 => Self::Sound {
                film,
                volume: r.byte()?.min(100),
            },
            11 => Self::Speed {
                film,
                percent: r.number()?.clamp(25, 400),
            },
            12 => Self::Fit {
                film,
                width: r.number()?.min(MAX_EDGE),
                height: r.number()?.min(MAX_EDGE),
            },
            13 => Self::Close { film },
            15 => Self::Render {
                film,
                acts: r.block()?.to_vec(),
            },
            14 => Self::Shift {
                film,
                part: r.number()?,
                is_back: r.flag()?,
                by: r.number()?,
            },
            _ => return None,
        })
    }
}

impl Notice {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        match self {
            Self::Able { hard } => {
                w.byte(0);
                w.flag(hard.h264);
                w.flag(hard.vp9);
                w.flag(hard.av1);
            }
            Self::Painter { works } => {
                w.byte(7);
                w.flag(*works);
            }
            Self::Painted { film } => {
                w.byte(8);
                w.number(*film);
            }
            Self::Known {
                film,
                length,
                width,
                height,
                has_sound,
            } => {
                w.byte(1);
                [film, length, width, height].into_iter().for_each(|n| w.number(*n));
                w.flag(*has_sound);
            }
            Self::Want { film, offset } => {
                w.byte(2);
                w.number(*film);
                write_long(&mut w, *offset);
            }
            Self::Loaded { film, part, spans } => {
                w.byte(3);
                w.number(*film);
                w.number(*part);
                let count = spans.len().min(MAX_SPANS as usize);
                w.number(count as u32);
                for (from, to) in &spans[..count] {
                    w.number(*from);
                    w.number(*to);
                }
            }
            Self::At { film, time, pace } => {
                w.byte(4);
                w.number(*film);
                w.number(*time);
                w.byte(*pace as u8);
            }
            Self::Failed { film } => {
                w.byte(5);
                w.number(*film);
            }
            Self::Frame {
                film,
                width,
                height,
                opaque,
                pixels,
            } => {
                w.bytes.reserve(pixels.len() * 4 + 16);
                w.byte(6);
                [film, width, height].into_iter().for_each(|n| w.number(*n));
                w.flag(*opaque);
                w.bytes.extend(pixels.iter().flat_map(|p| p.to_le_bytes()));
            }
        }
        w.bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        Some(match r.byte()? {
            0 => Self::Able {
                hard: Hardware {
                    h264: r.flag()?,
                    vp9: r.flag()?,
                    av1: r.flag()?,
                },
            },
            1 => Self::Known {
                film: r.number()?,
                length: r.number()?,
                width: r.number()?.min(MAX_EDGE),
                height: r.number()?.min(MAX_EDGE),
                has_sound: r.flag()?,
            },
            2 => Self::Want {
                film: r.number()?,
                offset: read_long(&mut r)?,
            },
            3 => {
                let (film, part) = (r.number()?, r.number()?);
                let count = r.number().filter(|n| *n <= MAX_SPANS)?;
                let spans = (0..count).map(|_| Some((r.number()?, r.number()?)));
                Self::Loaded {
                    film,
                    part,
                    spans: spans.collect::<Option<_>>()?,
                }
            }
            4 => Self::At {
                film: r.number()?,
                time: r.number()?,
                pace: *PACES.get(usize::from(r.byte()?))?,
            },
            5 => Self::Failed { film: r.number()? },
            6 => {
                let film = r.number()?;
                let (width, height) = (r.number()?, r.number()?);
                let opaque = r.flag()?;
                let rest = &bytes[bytes.len() - r.remaining()..];
                let is_whole = width.checked_mul(height)?.checked_mul(4)? as usize == rest.len();
                if width == 0 || width > MAX_EDGE || height > MAX_EDGE || !is_whole {
                    return None;
                }
                Self::Frame {
                    film,
                    width,
                    height,
                    opaque,
                    pixels: rest.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect(),
                }
            }
            7 => Self::Painter { works: r.flag()? },
            8 => Self::Painted { film: r.number()? },
            _ => return None,
        })
    }
}
