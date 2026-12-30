use alloc::string::String;
use alloc::vec::Vec;

use hxweb_scene::codec::{Reader, Writer};
use hxweb_scene::{Glyph, Scene, Stroke};

use crate::film::{Notice, Order};

const MAX_OFFSETS: u32 = 4096;
const MAX_EDGE: u32 = 1 << 14;
const MAX_LINK: usize = 1 << 16;
const MAX_FILES: u32 = 4096;
pub const MAX_PICKED_BYTES: usize = 128 << 20;
const MAX_GLYPHS: u32 = 1 << 16;
const MAX_STROKES: u32 = 1 << 18;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Delete,
    Tab,
    Escape,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

const KEYS: [Key; 13] = [
    Key::Enter,
    Key::Backspace,
    Key::Delete,
    Key::Tab,
    Key::Escape,
    Key::Left,
    Key::Right,
    Key::Up,
    Key::Down,
    Key::Home,
    Key::End,
    Key::PageUp,
    Key::PageDown,
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickedFile {
    pub path: String,
    pub kind: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Move,
    Press,
    Release,
    Leave,
    Context,
}

const POINTERS: [Pointer; 5] = [
    Pointer::Move,
    Pointer::Press,
    Pointer::Release,
    Pointer::Leave,
    Pointer::Context,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allowed {
    pub scripts: bool,
    pub styles: bool,
    pub images: bool,
    pub fonts: bool,
}

impl Default for Allowed {
    fn default() -> Self {
        Self::from_bits(u8::MAX)
    }
}

impl Allowed {
    fn bits(self) -> u8 {
        u8::from(self.scripts) | u8::from(self.styles) << 1 | u8::from(self.images) << 2 | u8::from(self.fonts) << 3
    }

    fn from_bits(bits: u8) -> Self {
        Self {
            scripts: bits & 1 != 0,
            styles: bits & 2 != 0,
            images: bits & 4 != 0,
            fonts: bits & 8 != 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Open {
        url: String,
        fresh: bool,
    },
    Recall {
        answer: u32,
        url: String,
    },
    Resize {
        width: u32,
        height: u32,
        dark: bool,
    },
    Pointer {
        action: Pointer,
        x: i32,
        y: i32,
        modifiers: Modifiers,
    },
    Key {
        key: Key,
        modifiers: Modifiers,
    },
    Insert(String),
    Wheel {
        x: i32,
        y: i32,
        delta: i32,
        scrolled: bool,
    },
    Scrolled {
        top: i32,
        offsets: Vec<(u32, i32)>,
    },
    Stop,
    Film(Notice),
    Visible(bool),
    Copy {
        cut: bool,
    },
    SelectAll,
    Allow(Allowed),
    Files(Vec<PickedFile>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    pub face: u32,
    pub ascent: f32,
    pub descent: f32,
    pub glyphs: Vec<(char, Glyph)>,
}

impl Drawn {
    fn write(&self, w: &mut Writer) {
        w.number(self.face);
        w.real(self.ascent);
        w.real(self.descent);
        w.number(self.glyphs.len() as u32);
        for (c, glyph) in &self.glyphs {
            w.number(u32::from(*c));
            w.real(glyph.advance);
            w.number(glyph.strokes.len() as u32);
            for stroke in &glyph.strokes {
                let (kind, values): (u8, &[f32]) = match stroke {
                    Stroke::Move(x, y) => (0, &[*x, *y]),
                    Stroke::Line(x, y) => (1, &[*x, *y]),
                    Stroke::Quad(a, b, x, y) => (2, &[*a, *b, *x, *y]),
                    Stroke::Close => (3, &[]),
                };
                w.byte(kind);
                values.iter().for_each(|v| w.real(*v));
            }
        }
    }

    fn read(r: &mut Reader) -> Option<Self> {
        let face = r.number()?;
        let (ascent, descent) = (r.real()?, r.real()?);
        let count = r.number().filter(|n| *n <= MAX_GLYPHS)?;
        let glyphs = (0..count).map(|_| {
            let c = char::from_u32(r.number()?)?;
            let advance = r.real()?;
            let count = r.number().filter(|n| *n <= MAX_STROKES)?;
            let strokes = (0..count).map(|_| {
                Some(match r.byte()? {
                    0 => Stroke::Move(r.real()?, r.real()?),
                    1 => Stroke::Line(r.real()?, r.real()?),
                    2 => Stroke::Quad(r.real()?, r.real()?, r.real()?, r.real()?),
                    3 => Stroke::Close,
                    _ => return None,
                })
            });
            let strokes = strokes.collect::<Option<Vec<_>>>()?;
            Some((c, Glyph { advance, strokes }))
        });
        Some(Self {
            face,
            ascent,
            descent,
            glyphs: glyphs.collect::<Option<_>>()?,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Report {
    Started(String),
    Committed {
        url: String,
        same_document: bool,
    },
    Kept(u32),
    Title(String),
    Scene(Scene),
    Bitmap {
        image: u32,
        width: u32,
        height: u32,
        opaque: bool,
        pixels: Vec<u32>,
    },
    Forget(u32),
    Hover {
        link: Option<String>,
        text: bool,
    },
    Menu,
    Pick {
        multiple: bool,
        folder: bool,
    },
    Save {
        name: String,
        bytes: Vec<u8>,
    },
    Progress {
        done: u32,
        total: u32,
    },
    Finished,
    Failed,
    ScrollTo(i32),
    ScrollPart(u32, i32),
    HoldsWheel(bool),
    Unwheeled {
        x: i32,
        y: i32,
        delta: i32,
    },
    Editing(bool),
    OpenTab(String),
    Log(String),
    Renamed(String),
    Film(Order),
    Drawn(Drawn),
    Copied(String),
}

fn write_modifiers(w: &mut Writer, m: Modifiers) {
    w.byte(u8::from(m.shift) | u8::from(m.control) << 1 | u8::from(m.alt) << 2);
}

fn read_modifiers(r: &mut Reader) -> Option<Modifiers> {
    let bits = r.byte().filter(|b| *b < 8)?;
    Some(Modifiers {
        shift: bits & 1 != 0,
        control: bits & 2 != 0,
        alt: bits & 4 != 0,
    })
}

impl Command {
    pub const fn is_input(&self) -> bool {
        match self {
            Self::Key { .. } | Self::Insert(_) | Self::Wheel { .. } => true,
            Self::Pointer { action, .. } => !matches!(action, Pointer::Move | Pointer::Leave),
            _ => false,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        match self {
            Self::Open { url, fresh } => {
                w.byte(0);
                w.text(url);
                w.flag(*fresh);
            }
            Self::Recall { answer, url } => {
                w.byte(14);
                w.number(*answer);
                w.text(url);
            }
            Self::Resize { width, height, dark } => {
                w.byte(1);
                w.number(*width);
                w.number(*height);
                w.flag(*dark);
            }
            Self::Pointer {
                action,
                x,
                y,
                modifiers,
            } => {
                w.byte(2);
                w.byte(*action as u8);
                w.signed(*x);
                w.signed(*y);
                write_modifiers(&mut w, *modifiers);
            }
            Self::Key { key, modifiers } => {
                w.byte(3);
                match key {
                    Key::Char(c) => {
                        w.byte(0);
                        w.number(u32::from(*c));
                    }
                    named => {
                        let index = KEYS.iter().position(|k| k == named).unwrap_or(0);
                        w.byte(index as u8 + 1);
                    }
                }
                write_modifiers(&mut w, *modifiers);
            }
            Self::Insert(text) => {
                w.byte(4);
                w.text(text);
            }
            Self::Scrolled { top, offsets } => {
                w.byte(5);
                w.signed(*top);
                w.number(offsets.len() as u32);
                for (id, offset) in offsets {
                    w.number(*id);
                    w.signed(*offset);
                }
            }
            Self::Stop => w.byte(6),
            Self::Wheel { x, y, delta, scrolled } => {
                w.byte(13);
                w.signed(*x);
                w.signed(*y);
                w.signed(*delta);
                w.flag(*scrolled);
            }
            Self::Film(notice) => {
                w.byte(7);
                w.block(&notice.encode());
            }
            Self::Visible(is_visible) => {
                w.byte(8);
                w.flag(*is_visible);
            }
            Self::Copy { cut } => {
                w.byte(9);
                w.flag(*cut);
            }
            Self::SelectAll => w.byte(10),
            Self::Allow(allowed) => {
                w.byte(11);
                w.byte(allowed.bits());
            }
            Self::Files(files) => {
                w.byte(12);
                w.number(files.len() as u32);
                for file in files {
                    w.text(&file.path);
                    w.text(&file.kind);
                    w.block(&file.bytes);
                }
            }
        }
        w.bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        Some(match r.byte()? {
            0 => Self::Open {
                url: r.text()?,
                fresh: r.flag()?,
            },
            1 => Self::Resize {
                width: r.number()?.clamp(1, MAX_EDGE),
                height: r.number()?.clamp(1, MAX_EDGE),
                dark: r.flag()?,
            },
            2 => Self::Pointer {
                action: *POINTERS.get(usize::from(r.byte()?))?,
                x: r.coordinate()?,
                y: r.coordinate()?,
                modifiers: read_modifiers(&mut r)?,
            },
            3 => {
                let key = match r.byte()? {
                    0 => Key::Char(char::from_u32(r.number()?)?),
                    index => *KEYS.get(usize::from(index) - 1)?,
                };
                Self::Key {
                    key,
                    modifiers: read_modifiers(&mut r)?,
                }
            }
            4 => Self::Insert(r.text()?),
            5 => {
                let top = r.coordinate()?;
                let count = r.number().filter(|n| *n <= MAX_OFFSETS)?;
                let offsets = (0..count).map(|_| Some((r.number()?, r.coordinate()?)));
                Self::Scrolled {
                    top,
                    offsets: offsets.collect::<Option<_>>()?,
                }
            }
            6 => Self::Stop,
            14 => Self::Recall {
                answer: r.number()?,
                url: r.text()?,
            },
            7 => Self::Film(Notice::decode(r.block()?)?),
            8 => Self::Visible(r.flag()?),
            9 => Self::Copy { cut: r.flag()? },
            10 => Self::SelectAll,
            11 => Self::Allow(Allowed::from_bits(r.byte()?)),
            12 => {
                let count = r.number().filter(|n| *n <= MAX_FILES)?;
                let files = (0..count).map(|_| {
                    Some(PickedFile {
                        path: r.text()?,
                        kind: r.text()?,
                        bytes: r.block()?.to_vec(),
                    })
                });
                Self::Files(files.collect::<Option<_>>()?)
            }
            13 => Self::Wheel {
                x: r.coordinate()?,
                y: r.coordinate()?,
                delta: r.coordinate()?,
                scrolled: r.flag()?,
            },
            _ => return None,
        })
    }
}

impl Report {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        match self {
            Self::Started(url) => {
                w.byte(0);
                w.text(url);
            }
            Self::Failed => w.byte(23),
            Self::Kept(answer) => {
                w.byte(24);
                w.number(*answer);
            }
            Self::Committed { url, same_document } => {
                w.byte(1);
                w.text(url);
                w.flag(*same_document);
            }
            Self::Title(title) => {
                w.byte(2);
                w.text(title);
            }
            Self::Scene(scene) => {
                w.byte(3);
                scene.write(&mut w);
            }
            Self::Bitmap {
                image,
                width,
                height,
                opaque,
                pixels,
            } => {
                w.bytes.reserve(pixels.len() * 4 + 16);
                w.byte(4);
                w.number(*image);
                w.number(*width);
                w.number(*height);
                w.flag(*opaque);
                w.bytes.extend(pixels.iter().flat_map(|p| p.to_le_bytes()));
            }
            Self::Forget(image) => {
                w.byte(5);
                w.number(*image);
            }
            Self::Menu => w.byte(18),
            Self::Pick { multiple, folder } => {
                w.byte(19);
                w.flag(*multiple);
                w.flag(*folder);
            }
            Self::Save { name, bytes } => {
                w.byte(20);
                w.text(name);
                w.block(bytes);
            }
            Self::Hover { link, text } => {
                w.byte(6);
                w.flag(*text);
                w.flag(link.is_some());
                if let Some(link) = link {
                    let end = (0..=link.len().min(MAX_LINK)).rev().find(|i| link.is_char_boundary(*i));
                    w.text(&link[..end.unwrap_or(0)]);
                }
            }
            Self::Progress { done, total } => {
                w.byte(7);
                w.number(*done);
                w.number(*total);
            }
            Self::Finished => w.byte(8),
            Self::ScrollPart(id, offset) => {
                w.byte(14);
                w.number(*id);
                w.signed(*offset);
            }
            Self::ScrollTo(top) => {
                w.byte(9);
                w.signed(*top);
            }
            Self::Editing(on) => {
                w.byte(10);
                w.flag(*on);
            }
            Self::OpenTab(url) => {
                w.byte(11);
                w.text(url);
            }
            Self::Log(text) => {
                w.byte(12);
                w.text(text);
            }
            Self::Renamed(url) => {
                w.byte(13);
                w.text(url);
            }
            Self::Film(order) => {
                w.byte(15);
                w.block(&order.encode());
            }
            Self::HoldsWheel(holds) => {
                w.byte(21);
                w.flag(*holds);
            }
            Self::Unwheeled { x, y, delta } => {
                w.byte(22);
                w.signed(*x);
                w.signed(*y);
                w.signed(*delta);
            }
            Self::Copied(text) => {
                w.byte(17);
                w.text(text);
            }
            Self::Drawn(drawn) => {
                w.byte(16);
                drawn.write(&mut w);
            }
        }
        w.bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        Some(match r.byte()? {
            0 => Self::Started(r.text()?),
            1 => Self::Committed {
                url: r.text()?,
                same_document: r.flag()?,
            },
            2 => Self::Title(r.text()?),
            3 => Self::Scene(Scene::read(&mut r)?),
            4 => {
                let image = r.number()?;
                let (width, height) = (r.number()?, r.number()?);
                let opaque = r.flag()?;
                let rest = &bytes[bytes.len() - r.remaining()..];
                let count = (width as usize).checked_mul(height as usize)?;
                if width == 0 || height == 0 || count.checked_mul(4)? != rest.len() {
                    return None;
                }
                Self::Bitmap {
                    image,
                    width,
                    height,
                    opaque,
                    pixels: rest.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect(),
                }
            }
            5 => Self::Forget(r.number()?),
            6 => {
                let text = r.flag()?;
                let link = if r.flag()? { Some(r.text()?) } else { None };
                Self::Hover { link, text }
            }
            7 => Self::Progress {
                done: r.number()?,
                total: r.number()?,
            },
            8 => Self::Finished,
            9 => Self::ScrollTo(r.coordinate()?),
            14 => Self::ScrollPart(r.number()?, r.coordinate()?),
            10 => Self::Editing(r.flag()?),
            11 => Self::OpenTab(r.text()?),
            12 => Self::Log(r.text()?),
            13 => Self::Renamed(r.text()?),
            15 => Self::Film(Order::decode(r.block()?)?),
            16 => Self::Drawn(Drawn::read(&mut r)?),
            17 => Self::Copied(r.text()?),
            18 => Self::Menu,
            23 => Self::Failed,
            24 => Self::Kept(r.number()?),
            21 => Self::HoldsWheel(r.flag()?),
            22 => Self::Unwheeled {
                x: r.coordinate()?,
                y: r.coordinate()?,
                delta: r.coordinate()?,
            },
            19 => Self::Pick {
                multiple: r.flag()?,
                folder: r.flag()?,
            },
            20 => Self::Save {
                name: r.text()?,
                bytes: r.block()?.to_vec(),
            },
            _ => return None,
        })
    }
}
