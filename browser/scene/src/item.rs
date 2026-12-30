use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use hxdraw::{Color, Radii, Rect};

use crate::codec::{Reader, Writer};

const MAX_ITEMS: u32 = 1 << 20;
const MAX_STOPS: u32 = 64;
const MAX_FONT_SIZE: f32 = 512.0;
pub const MAX_BLUR: u32 = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct FontStyle {
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub face: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub at: f32,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shade {
    Linear { x: f32, y: f32 },
    Radial { x: f32, y: f32, across: f32, along: f32 },
    Conic { x: f32, y: f32, turn: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tile {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Blend {
    pub shade: Shade,
    pub tile: Tile,
    pub repeats: bool,
    pub stops: Vec<Stop>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Solid(Color),
    Blend(Blend),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Veil {
    pub area: Rect,
    pub blend: Blend,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f32; 6]);

impl Matrix {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub const fn shift(x: f32, y: f32) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, x, y])
    }

    pub fn then(self, inner: Self) -> Self {
        let ([a, b, c, d, e, f], [a2, b2, c2, d2, e2, f2]) = (self.0, inner.0);
        Self([
            a * a2 + c * b2,
            b * a2 + d * b2,
            a * c2 + c * d2,
            b * c2 + d * d2,
            a * e2 + c * f2 + e,
            b * e2 + d * f2 + f,
        ])
    }

    pub fn apply(self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    pub fn inverse(self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        (!(-1e-9..=1e-9).contains(&det)).then_some(Self([
            d / det,
            -b / det,
            -c / det,
            a / det,
            (c * f - d * e) / det,
            (b * e - a * f) / det,
        ]))
    }

    pub fn is_shift(self) -> bool {
        self.0[..4] == Self::IDENTITY.0[..4]
    }

    pub fn cover(self, area: Rect) -> Rect {
        const LIMIT: f32 = 1e7;
        let (left, top) = (area.x as f32, area.y as f32);
        let (right, bottom) = (left + area.width as f32, top + area.height as f32);
        let corners = [(left, top), (right, top), (right, bottom), (left, bottom)].map(|(x, y)| self.apply(x, y));
        let least = |pick: fn(&(f32, f32)) -> f32| corners.iter().map(pick).fold(f32::MAX, f32::min);
        let most = |pick: fn(&(f32, f32)) -> f32| corners.iter().map(pick).fold(f32::MIN, f32::max);
        let (x0, y0) = (least(|p| p.0).clamp(-LIMIT, LIMIT), least(|p| p.1).clamp(-LIMIT, LIMIT));
        let (x1, y1) = (most(|p| p.0).clamp(-LIMIT, LIMIT), most(|p| p.1).clamp(-LIMIT, LIMIT));
        let (x, y) = (x0 as i32 - 1, y0 as i32 - 1);
        Rect::new(x, y, (x1 as i32 + 2 - x) as u32, (y1 as i32 + 2 - y) as u32)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub area: Rect,
    pub matrix: Matrix,
    pub opacity: u8,
    pub blur: u32,
    pub veil: Option<Veil>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub x: f32,
    pub baseline: f32,
    pub width: f32,
    pub size: f32,
    pub spacing: f32,
    pub style: FontStyle,
    pub color: Color,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Fixed,
    Sticky { top: i32, from: i32, least: i32, most: i32 },
    Scroller { id: u32, area: Rect, content: u32 },
    Frame { id: u32, area: Rect, content: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Box {
        area: Rect,
        corners: Radii,
        fill: Fill,
    },
    Ring {
        area: Rect,
        corners: Radii,
        widths: [u32; 4],
        colors: [Color; 4],
    },
    Shadow {
        area: Rect,
        corners: Radii,
        blur: u32,
        color: Color,
        hole: Rect,
        hole_corners: Radii,
    },
    Inset {
        area: Rect,
        corners: Radii,
        blur: u32,
        color: Color,
        hole: Rect,
        hole_corners: Radii,
    },
    Text(TextRun),
    Picture {
        area: Rect,
        corners: Radii,
        image: u32,
    },
    PushClip(Rect, Radii),
    PushLayer(Layer),
    PushGroup(Box<Group>),
    Pop,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub width: u32,
    pub height: u32,
    pub background: Color,
    pub items: Vec<Item>,
}

fn write_corners(w: &mut Writer, corners: &Radii) {
    let Radii {
        top_left,
        top_right,
        bottom_right,
        bottom_left,
    } = *corners;
    let is_square = corners.is_square();
    w.flag(is_square);
    if !is_square {
        [top_left, top_right, bottom_right, bottom_left]
            .into_iter()
            .for_each(|v| w.number(v));
    }
}

fn corners(r: &mut Reader) -> Option<Radii> {
    if r.flag()? {
        return Some(Radii::default());
    }
    Some(Radii {
        top_left: r.number()?,
        top_right: r.number()?,
        bottom_right: r.number()?,
        bottom_left: r.number()?,
    })
}

impl Blend {
    fn write(&self, w: &mut Writer) {
        let (kind, values) = match self.shade {
            Shade::Linear { x, y } => (0, [x, y, 0.0, 0.0]),
            Shade::Radial { x, y, across, along } => (1, [x, y, across, along]),
            Shade::Conic { x, y, turn } => (2, [x, y, turn, 0.0]),
        };
        w.byte(kind);
        values.iter().for_each(|v| w.real(*v));
        let Tile { x, y, width, height } = self.tile;
        [x, y, width, height].into_iter().for_each(|v| w.real(v));
        w.flag(self.repeats);
        w.number(self.stops.len() as u32);
        for stop in &self.stops {
            w.real(stop.at);
            w.color(stop.color);
        }
    }

    fn read(r: &mut Reader) -> Option<Self> {
        let kind = r.byte()?;
        let mut four = || Some([r.real()?, r.real()?, r.real()?, r.real()?]);
        let ([x, y, a, b], tile) = (four()?, four()?);
        let shade = match kind {
            0 => Shade::Linear { x, y },
            1 => Shade::Radial {
                x,
                y,
                across: a,
                along: b,
            },
            2 => Shade::Conic { x, y, turn: a },
            _ => return None,
        };
        let repeats = r.flag()?;
        let count = r.number().filter(|n| (1..=MAX_STOPS).contains(n))?;
        let stops = (0..count).map(|_| {
            Some(Stop {
                at: r.real()?,
                color: r.color()?,
            })
        });
        let stops = stops.collect::<Option<_>>()?;
        let [x, y, width, height] = tile;
        (width > 0.0 && height > 0.0).then_some(Self {
            shade,
            tile: Tile { x, y, width, height },
            repeats,
            stops,
        })
    }
}

impl Item {
    pub fn bounds(&self) -> Option<Rect> {
        match self {
            Self::Box { area, .. }
            | Self::Ring { area, .. }
            | Self::Inset { area, .. }
            | Self::Picture { area, .. } => Some(*area),
            Self::Shadow { area, blur, .. } => {
                let reach = *blur as i32;
                Some(Rect::new(
                    area.x.saturating_sub(reach),
                    area.y.saturating_sub(reach),
                    area.width.saturating_add(2 * blur),
                    area.height.saturating_add(2 * blur),
                ))
            }
            Self::Text(run) => Some(Rect::new(
                (run.x - run.size) as i32,
                (run.baseline - 1.5 * run.size) as i32,
                (run.width + 2.0 * run.size + 1.0) as u32,
                (2.5 * run.size + 1.0) as u32,
            )),
            Self::PushClip(..) | Self::PushLayer(_) | Self::PushGroup(_) | Self::Pop => None,
        }
    }

    pub const fn is_push(&self) -> bool {
        matches!(self, Self::PushClip(..) | Self::PushLayer(_) | Self::PushGroup(_))
    }

    fn write(&self, w: &mut Writer) {
        match self {
            Self::Box { area, corners, fill } => {
                w.byte(match fill {
                    Fill::Solid(_) => 0,
                    Fill::Blend(_) => 1,
                });
                w.rect(*area);
                write_corners(w, corners);
                match fill {
                    Fill::Solid(color) => w.color(*color),
                    Fill::Blend(blend) => blend.write(w),
                }
            }
            Self::Ring {
                area,
                corners,
                widths,
                colors,
            } => {
                w.byte(2);
                w.rect(*area);
                write_corners(w, corners);
                widths.iter().for_each(|v| w.number(*v));
                colors.iter().for_each(|v| w.color(*v));
            }
            Self::Shadow {
                area,
                corners,
                blur,
                color,
                hole,
                hole_corners,
            } => {
                w.byte(3);
                w.rect(*area);
                write_corners(w, corners);
                w.number(*blur);
                w.color(*color);
                w.rect(*hole);
                write_corners(w, hole_corners);
            }
            Self::Inset {
                area,
                corners,
                blur,
                color,
                hole,
                hole_corners,
            } => {
                w.byte(13);
                w.rect(*area);
                write_corners(w, corners);
                w.number(*blur);
                w.color(*color);
                w.rect(*hole);
                write_corners(w, hole_corners);
            }
            Self::Text(run) => {
                w.byte(4);
                for value in [run.x, run.baseline, run.width, run.size, run.spacing] {
                    w.real(value);
                }
                let style = run.style;
                w.byte(u8::from(style.bold) | u8::from(style.italic) << 1 | u8::from(style.mono) << 2);
                w.number(style.face);
                w.color(run.color);
                w.text(&run.text);
            }
            Self::Picture { area, corners, image } => {
                w.byte(5);
                w.rect(*area);
                write_corners(w, corners);
                w.number(*image);
            }
            Self::PushClip(area, corners) => {
                w.byte(6);
                w.rect(*area);
                write_corners(w, corners);
            }
            Self::PushLayer(Layer::Fixed) => w.byte(7),
            Self::PushLayer(Layer::Sticky { top, from, least, most }) => {
                w.byte(8);
                [top, from, least, most].into_iter().for_each(|v| w.signed(*v));
            }
            Self::PushLayer(Layer::Scroller { id, area, content }) => {
                w.byte(9);
                w.number(*id);
                w.rect(*area);
                w.number(*content);
            }
            Self::PushLayer(Layer::Frame { id, area, content }) => {
                w.byte(12);
                w.number(*id);
                w.rect(*area);
                w.number(*content);
            }
            Self::PushGroup(group) => {
                w.byte(10);
                w.rect(group.area);
                group.matrix.0.iter().for_each(|v| w.real(*v));
                w.byte(group.opacity);
                w.number(group.blur);
                w.flag(group.veil.is_some());
                if let Some(veil) = &group.veil {
                    w.rect(veil.area);
                    veil.blend.write(w);
                }
            }
            Self::Pop => w.byte(11),
        }
    }

    fn read(r: &mut Reader) -> Option<Self> {
        const LONGEST: u32 = 1 << 12;
        Some(match r.byte()? {
            kind @ (0 | 1) => {
                let (area, corners) = (r.rect()?, corners(r)?);
                let fill = match kind {
                    0 => Fill::Solid(r.color()?),
                    _ => Fill::Blend(Blend::read(r)?),
                };
                Self::Box { area, corners, fill }
            }
            2 => {
                let (area, corners) = (r.rect()?, corners(r)?);
                let mut widths = [0; 4];
                for width in &mut widths {
                    *width = r.number().filter(|n| *n <= LONGEST)?;
                }
                let mut colors = [Color::TRANSPARENT; 4];
                for color in &mut colors {
                    *color = r.color()?;
                }
                Self::Ring {
                    area,
                    corners,
                    widths,
                    colors,
                }
            }
            3 => Self::Shadow {
                area: r.rect()?,
                corners: corners(r)?,
                blur: r.number().filter(|n| *n <= LONGEST)?,
                color: r.color()?,
                hole: r.rect()?,
                hole_corners: corners(r)?,
            },
            4 => {
                let mut values = [0f32; 5];
                for value in &mut values {
                    *value = r.real()?;
                }
                let [x, baseline, width, size, spacing] = values;
                let style = r.byte().filter(|b| *b < 8)?;
                let face = r.number()?;
                if !(1.0..=MAX_FONT_SIZE).contains(&size) || width < 0.0 {
                    return None;
                }
                Self::Text(TextRun {
                    x,
                    baseline,
                    width,
                    size,
                    spacing,
                    style: FontStyle {
                        bold: style & 1 != 0,
                        italic: style & 2 != 0,
                        mono: style & 4 != 0,
                        face,
                    },
                    color: r.color()?,
                    text: r.text()?,
                })
            }
            5 => Self::Picture {
                area: r.rect()?,
                corners: corners(r)?,
                image: r.number()?,
            },
            6 => Self::PushClip(r.rect()?, corners(r)?),
            7 => Self::PushLayer(Layer::Fixed),
            8 => Self::PushLayer(Layer::Sticky {
                top: r.coordinate()?,
                from: r.coordinate()?,
                least: r.coordinate().filter(|v| *v <= 0)?,
                most: r.coordinate().filter(|v| *v >= 0)?,
            }),
            9 => Self::PushLayer(Layer::Scroller {
                id: r.number()?,
                area: r.rect()?,
                content: r.number().filter(|n| *n < 1 << 24)?,
            }),
            10 => {
                let area = r.rect()?;
                let mut matrix = [0f32; 6];
                for value in &mut matrix {
                    *value = r.real()?;
                }
                let (opacity, blur) = (r.byte()?, r.number().filter(|b| *b <= MAX_BLUR)?);
                let veil = match r.flag()? {
                    true => Some(Veil {
                        area: r.rect()?,
                        blend: Blend::read(r)?,
                    }),
                    false => None,
                };
                Self::PushGroup(Box::new(Group {
                    area,
                    matrix: Matrix(matrix),
                    opacity,
                    blur,
                    veil,
                }))
            }
            11 => Self::Pop,
            12 => Self::PushLayer(Layer::Frame {
                id: r.number()?,
                area: r.rect()?,
                content: r.number().filter(|n| *n < 1 << 24)?,
            }),
            13 => Self::Inset {
                area: r.rect()?,
                corners: corners(r)?,
                blur: r.number().filter(|n| *n <= LONGEST)?,
                color: r.color()?,
                hole: r.rect()?,
                hole_corners: corners(r)?,
            },
            _ => return None,
        })
    }
}

impl Scene {
    pub fn write(&self, w: &mut Writer) {
        w.number(self.width);
        w.number(self.height);
        w.color(self.background);
        w.number(self.items.len() as u32);
        self.items.iter().for_each(|item| item.write(w));
    }

    pub fn read(r: &mut Reader) -> Option<Self> {
        const LONGEST: u32 = 1 << 24;
        let (width, height) = (r.number()?, r.number()?);
        let background = r.color()?;
        let count = r.number().filter(|n| *n <= MAX_ITEMS)?;
        if width > LONGEST || height > LONGEST {
            return None;
        }
        let mut items = Vec::with_capacity((count as usize).min(r.remaining()));
        let mut depth = 0u32;
        for _ in 0..count {
            let item = Item::read(r)?;
            match item {
                Item::Pop => depth = depth.checked_sub(1)?,
                ref push if push.is_push() => depth += 1,
                _ => {}
            }
            items.push(item);
        }
        (depth == 0).then_some(Self {
            width,
            height,
            background,
            items,
        })
    }
}
