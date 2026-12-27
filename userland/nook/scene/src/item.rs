use alloc::string::String;
use alloc::vec::Vec;

use hxdraw::{Color, Rect};

use crate::codec::{Reader, Writer};

const MAX_ITEMS: u32 = 1 << 20;
const MAX_STOPS: u32 = 64;
const MAX_FONT_SIZE: f32 = 512.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct FontStyle {
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub at: f32,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Solid(Color),
    Linear { x: f32, y: f32, stops: Vec<Stop> },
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
    Sticky { top: i32, from: i32, limit: i32 },
    Scroller { id: u32, area: Rect, content: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Box {
        area: Rect,
        radius: u32,
        fill: Fill,
    },
    Ring {
        area: Rect,
        radius: u32,
        widths: [u32; 4],
        colors: [Color; 4],
    },
    Shadow {
        area: Rect,
        radius: u32,
        blur: u32,
        color: Color,
        hole: Rect,
    },
    Text(TextRun),
    Picture {
        area: Rect,
        radius: u32,
        image: u32,
    },
    PushClip(Rect),
    PushLayer(Layer),
    PushOpacity(u8),
    Pop,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub width: u32,
    pub height: u32,
    pub background: Color,
    pub items: Vec<Item>,
}

impl Item {
    pub fn bounds(&self) -> Option<Rect> {
        match self {
            Self::Box { area, .. } | Self::Ring { area, .. } | Self::Picture { area, .. } => Some(*area),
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
            Self::PushClip(_) | Self::PushLayer(_) | Self::PushOpacity(_) | Self::Pop => None,
        }
    }

    pub const fn is_push(&self) -> bool {
        matches!(self, Self::PushClip(_) | Self::PushLayer(_) | Self::PushOpacity(_))
    }

    fn write(&self, w: &mut Writer) {
        match self {
            Self::Box { area, radius, fill } => {
                w.byte(match fill {
                    Fill::Solid(_) => 0,
                    Fill::Linear { .. } => 1,
                });
                w.rect(*area);
                w.number(*radius);
                match fill {
                    Fill::Solid(color) => w.color(*color),
                    Fill::Linear { x, y, stops } => {
                        w.real(*x);
                        w.real(*y);
                        w.number(stops.len() as u32);
                        for stop in stops {
                            w.real(stop.at);
                            w.color(stop.color);
                        }
                    }
                }
            }
            Self::Ring {
                area,
                radius,
                widths,
                colors,
            } => {
                w.byte(2);
                w.rect(*area);
                w.number(*radius);
                widths.iter().for_each(|v| w.number(*v));
                colors.iter().for_each(|v| w.color(*v));
            }
            Self::Shadow {
                area,
                radius,
                blur,
                color,
                hole,
            } => {
                w.byte(3);
                w.rect(*area);
                w.number(*radius);
                w.number(*blur);
                w.color(*color);
                w.rect(*hole);
            }
            Self::Text(run) => {
                w.byte(4);
                for value in [run.x, run.baseline, run.width, run.size, run.spacing] {
                    w.real(value);
                }
                let style = run.style;
                w.byte(u8::from(style.bold) | u8::from(style.italic) << 1 | u8::from(style.mono) << 2);
                w.color(run.color);
                w.text(&run.text);
            }
            Self::Picture { area, radius, image } => {
                w.byte(5);
                w.rect(*area);
                w.number(*radius);
                w.number(*image);
            }
            Self::PushClip(area) => {
                w.byte(6);
                w.rect(*area);
            }
            Self::PushLayer(Layer::Fixed) => w.byte(7),
            Self::PushLayer(Layer::Sticky { top, from, limit }) => {
                w.byte(8);
                [top, from, limit].into_iter().for_each(|v| w.signed(*v));
            }
            Self::PushLayer(Layer::Scroller { id, area, content }) => {
                w.byte(9);
                w.number(*id);
                w.rect(*area);
                w.number(*content);
            }
            Self::PushOpacity(alpha) => {
                w.byte(10);
                w.byte(*alpha);
            }
            Self::Pop => w.byte(11),
        }
    }

    fn read(r: &mut Reader) -> Option<Self> {
        const LONGEST: u32 = 1 << 12;
        Some(match r.byte()? {
            kind @ (0 | 1) => {
                let (area, radius) = (r.rect()?, r.number()?);
                let fill = match kind {
                    0 => Fill::Solid(r.color()?),
                    _ => {
                        let (x, y) = (r.real()?, r.real()?);
                        let count = r.number().filter(|n| (1..=MAX_STOPS).contains(n))?;
                        let stops = (0..count).map(|_| {
                            Some(Stop {
                                at: r.real()?,
                                color: r.color()?,
                            })
                        });
                        Fill::Linear {
                            x,
                            y,
                            stops: stops.collect::<Option<_>>()?,
                        }
                    }
                };
                Self::Box { area, radius, fill }
            }
            2 => {
                let (area, radius) = (r.rect()?, r.number()?);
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
                    radius,
                    widths,
                    colors,
                }
            }
            3 => Self::Shadow {
                area: r.rect()?,
                radius: r.number()?,
                blur: r.number().filter(|n| *n <= LONGEST)?,
                color: r.color()?,
                hole: r.rect()?,
            },
            4 => {
                let mut values = [0f32; 5];
                for value in &mut values {
                    *value = r.real()?;
                }
                let [x, baseline, width, size, spacing] = values;
                let style = r.byte().filter(|b| *b < 8)?;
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
                    },
                    color: r.color()?,
                    text: r.text()?,
                })
            }
            5 => Self::Picture {
                area: r.rect()?,
                radius: r.number()?,
                image: r.number()?,
            },
            6 => Self::PushClip(r.rect()?),
            7 => Self::PushLayer(Layer::Fixed),
            8 => Self::PushLayer(Layer::Sticky {
                top: r.coordinate()?,
                from: r.coordinate()?,
                limit: r.coordinate().filter(|v| *v >= 0)?,
            }),
            9 => Self::PushLayer(Layer::Scroller {
                id: r.number()?,
                area: r.rect()?,
                content: r.number().filter(|n| *n < 1 << 24)?,
            }),
            10 => Self::PushOpacity(r.byte()?),
            11 => Self::Pop,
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
