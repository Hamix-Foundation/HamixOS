use hxweb_scene::codec::{Reader, Writer};

const MAX_ACTS: u32 = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Blend {
    pub color: (u8, u8, u8),
    pub alpha: (u8, u8, u8),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub view: Area,
    pub depth_range: (f32, f32),
    pub scissor: Option<Area>,
    pub depth: Option<u8>,
    pub writes_depth: bool,
    pub blend: Option<Blend>,
    pub blend_color: [f32; 4],
    pub culls: Option<(bool, bool)>,
    pub channels: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stream {
    pub location: u32,
    pub buffer: u32,
    pub offset: u32,
    pub stride: u32,
    pub size: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    pub text: String,
    pub slots: u32,
    pub samplers: u32,
    pub cubes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mips {
    Off,
    Near,
    Smooth,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Begin {
        width: u32,
        height: u32,
        keeps: bool,
        is_opaque: bool,
    },
    Buffer {
        id: u32,
        words: Vec<u32>,
    },
    Texture {
        id: u32,
        width: u32,
        height: u32,
        pixels: Vec<u32>,
        wraps: (u8, u8),
        smooth: (bool, bool),
        mips: Mips,
        is_cube: bool,
    },
    Program {
        id: u32,
        code: Code,
    },
    Forget {
        id: u32,
    },
    Clear {
        color: Option<[f32; 4]>,
        depth: Option<f32>,
        area: Option<Area>,
        channels: u8,
    },
    Draw {
        program: u32,
        streams: Vec<Stream>,
        order: Option<u32>,
        first: u32,
        count: u32,
        has_lines: bool,
        uniforms: Vec<u32>,
        textures: Vec<u32>,
        look: Look,
    },
}

fn write_area(w: &mut Writer, area: &Area) {
    [area.x, area.y, area.width, area.height]
        .iter()
        .for_each(|v| w.number(*v as u32));
}

fn read_area(r: &mut Reader) -> Option<Area> {
    Some(Area {
        x: r.number()? as i32,
        y: r.number()? as i32,
        width: r.number()? as i32,
        height: r.number()? as i32,
    })
}

fn write_words(w: &mut Writer, words: &[u32]) {
    w.number(words.len() as u32);
    w.bytes.reserve(words.len() * 4);
    w.bytes.extend(words.iter().flat_map(|v| v.to_le_bytes()));
}

fn read_words(r: &mut Reader) -> Option<Vec<u32>> {
    let count = r.number().map(|c| c as usize)?;
    if count > r.remaining() / 4 {
        return None;
    }
    (0..count).map(|_| r.number()).collect()
}

fn write_reals(w: &mut Writer, values: &[f32]) {
    values.iter().for_each(|v| w.number(v.to_bits()));
}

fn read_real(r: &mut Reader) -> Option<f32> {
    r.number().map(f32::from_bits)
}

fn read_reals(r: &mut Reader) -> Option<[f32; 4]> {
    Some([read_real(r)?, read_real(r)?, read_real(r)?, read_real(r)?])
}

fn write_look(w: &mut Writer, look: &Look) {
    write_area(w, &look.view);
    write_reals(w, &[look.depth_range.0, look.depth_range.1]);
    w.flag(look.scissor.is_some());
    if let Some(area) = &look.scissor {
        write_area(w, area);
    }
    w.byte(look.depth.map_or(0, |d| d + 1));
    w.flag(look.writes_depth);
    w.flag(look.blend.is_some());
    if let Some(Blend { color, alpha }) = look.blend {
        [color.0, color.1, color.2, alpha.0, alpha.1, alpha.2]
            .iter()
            .for_each(|b| w.byte(*b));
    }
    write_reals(w, &look.blend_color);
    w.byte(
        look.culls
            .map_or(0, |(ccw, back)| 1 + u8::from(ccw) + 2 * u8::from(back)),
    );
    w.byte(look.channels);
}

fn read_look(r: &mut Reader) -> Option<Look> {
    Some(Look {
        view: read_area(r)?,
        depth_range: (read_real(r)?, read_real(r)?),
        scissor: match r.flag()? {
            true => Some(read_area(r)?),
            false => None,
        },
        depth: r.byte()?.checked_sub(1),
        writes_depth: r.flag()?,
        blend: match r.flag()? {
            true => Some(Blend {
                color: (r.byte()?, r.byte()?, r.byte()?),
                alpha: (r.byte()?, r.byte()?, r.byte()?),
            }),
            false => None,
        },
        blend_color: read_reals(r)?,
        culls: r.byte()?.checked_sub(1).map(|b| (b & 1 != 0, b & 2 != 0)),
        channels: r.byte()?,
    })
}

impl Act {
    fn write(&self, w: &mut Writer) {
        match self {
            Self::Begin {
                width,
                height,
                keeps,
                is_opaque,
            } => {
                w.byte(0);
                w.number(*width);
                w.number(*height);
                w.flag(*keeps);
                w.flag(*is_opaque);
            }
            Self::Buffer { id, words } => {
                w.byte(1);
                w.number(*id);
                write_words(w, words);
            }
            Self::Texture {
                id,
                width,
                height,
                pixels,
                wraps,
                smooth,
                mips,
                is_cube,
            } => {
                w.byte(2);
                w.number(*id);
                w.number(*width);
                w.number(*height);
                write_words(w, pixels);
                w.byte(wraps.0);
                w.byte(wraps.1);
                w.flag(smooth.0);
                w.flag(smooth.1);
                w.byte(*mips as u8);
                w.flag(*is_cube);
            }
            Self::Program { id, code } => {
                w.byte(3);
                w.number(*id);
                w.text(&code.text);
                w.number(code.slots);
                w.number(code.samplers);
                w.number(code.cubes);
            }
            Self::Forget { id } => {
                w.byte(4);
                w.number(*id);
            }
            Self::Clear {
                color,
                depth,
                area,
                channels,
            } => {
                w.byte(5);
                w.flag(color.is_some());
                write_reals(w, &color.unwrap_or_default());
                w.flag(depth.is_some());
                write_reals(w, &[depth.unwrap_or(1.0)]);
                w.flag(area.is_some());
                if let Some(area) = area {
                    write_area(w, area);
                }
                w.byte(*channels);
            }
            Self::Draw {
                program,
                streams,
                order,
                first,
                count,
                has_lines,
                uniforms,
                textures,
                look,
            } => {
                w.byte(6);
                w.number(*program);
                w.number(streams.len() as u32);
                for stream in streams {
                    [stream.location, stream.buffer, stream.offset, stream.stride]
                        .iter()
                        .for_each(|v| w.number(*v));
                    w.byte(stream.size);
                }
                w.flag(order.is_some());
                w.number(order.unwrap_or(0));
                w.number(*first);
                w.number(*count);
                w.flag(*has_lines);
                write_words(w, uniforms);
                write_words(w, textures);
                write_look(w, look);
            }
        }
    }

    fn read(r: &mut Reader) -> Option<Self> {
        Some(match r.byte()? {
            0 => Self::Begin {
                width: r.number()?,
                height: r.number()?,
                keeps: r.flag()?,
                is_opaque: r.flag()?,
            },
            1 => Self::Buffer {
                id: r.number()?,
                words: read_words(r)?,
            },
            2 => Self::Texture {
                id: r.number()?,
                width: r.number()?,
                height: r.number()?,
                pixels: read_words(r)?,
                wraps: (r.byte()?, r.byte()?),
                smooth: (r.flag()?, r.flag()?),
                mips: match r.byte()? {
                    0 => Mips::Off,
                    1 => Mips::Near,
                    2 => Mips::Smooth,
                    _ => return None,
                },
                is_cube: r.flag()?,
            },
            3 => Self::Program {
                id: r.number()?,
                code: Code {
                    text: r.text()?,
                    slots: r.number()?,
                    samplers: r.number()?,
                    cubes: r.number()?,
                },
            },
            4 => Self::Forget { id: r.number()? },
            5 => {
                let has_color = r.flag()?;
                let color = read_reals(r)?;
                let has_depth = r.flag()?;
                let depth = read_real(r)?;
                Self::Clear {
                    color: has_color.then_some(color),
                    depth: has_depth.then_some(depth),
                    area: match r.flag()? {
                        true => Some(read_area(r)?),
                        false => None,
                    },
                    channels: r.byte()?,
                }
            }
            6 => {
                let program = r.number()?;
                let count = r.number().filter(|c| *c <= 16)?;
                let streams = (0..count).map(|_| {
                    Some(Stream {
                        location: r.number()?,
                        buffer: r.number()?,
                        offset: r.number()?,
                        stride: r.number()?,
                        size: r.byte()?,
                    })
                });
                let streams = streams.collect::<Option<_>>()?;
                let has_order = r.flag()?;
                let order = r.number()?;
                Self::Draw {
                    program,
                    streams,
                    order: has_order.then_some(order),
                    first: r.number()?,
                    count: r.number()?,
                    has_lines: r.flag()?,
                    uniforms: read_words(r)?,
                    textures: read_words(r)?,
                    look: read_look(r)?,
                }
            }
            _ => return None,
        })
    }
}

pub fn encode(acts: &[Act]) -> Vec<u8> {
    let mut w = Writer::default();
    w.number(acts.len() as u32);
    acts.iter().for_each(|a| a.write(&mut w));
    w.bytes
}

pub fn decode(bytes: &[u8]) -> Option<Vec<Act>> {
    let mut r = Reader::new(bytes);
    let count = r.number().filter(|c| *c <= MAX_ACTS)?;
    (0..count).map(|_| Act::read(&mut r)).collect()
}
