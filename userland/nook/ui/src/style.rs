use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use hxdraw::{Axis, Color, Radii};

use crate::cursor::Cursor;
use crate::value::{color, function, length, split_top, unsigned, words};

pub const DEFAULT_FONT_SIZE: u32 = 14;
pub const DEFAULT_ICON_SIZE: u32 = 18;
const BOLD_WEIGHT: u32 = 600;
const MAX_TRANSITION_MS: f32 = 2000.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edges {
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub left: u32,
}

impl Edges {
    pub const fn horizontal(&self) -> u32 {
        self.left + self.right
    }

    pub const fn vertical(&self) -> u32 {
        self.top + self.bottom
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub width: u32,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Borders {
    pub top: Line,
    pub right: Line,
    pub bottom: Line,
    pub left: Line,
}

impl Borders {
    pub const fn widths(&self) -> Edges {
        Edges {
            top: self.top.width,
            right: self.right.width,
            bottom: self.bottom.width,
            left: self.left.width,
        }
    }

    fn sides(&mut self) -> [&mut Line; 4] {
        [&mut self.top, &mut self.right, &mut self.bottom, &mut self.left]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fill {
    #[default]
    None,
    Solid(Color),
    Gradient {
        from: Color,
        to: Color,
        axis: Axis,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shadow {
    pub inset: bool,
    pub dx: i32,
    pub dy: i32,
    pub blur: u32,
    pub spread: i32,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Transition {
    pub millis: u32,
    pub glides: bool,
}

pub type Variables = Rc<BTreeMap<String, String>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Style {
    pub color: Color,
    pub fill: Fill,
    pub borders: Borders,
    pub shadows: Vec<Shadow>,
    pub text_shadow: Option<Shadow>,
    pub transition: Transition,
    pub padding: Edges,
    pub margin: Edges,
    pub gap: u32,
    pub min_width: u32,
    pub min_height: u32,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub font_size: u32,
    pub bold: bool,
    pub mono: bool,
    pub uppercase: bool,
    pub icon_size: u32,
    pub icon_color: Option<Color>,
    pub text_align: Option<TextAlign>,
    pub outline: Line,
    pub outline_offset: i32,
    pub opacity: u32,
    pub hidden: bool,
    pub cursor: Option<Cursor>,
    pub radii: Radii,
    pub reversed: bool,
    pub variables: Variables,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            color: Color::BLACK,
            fill: Fill::None,
            borders: Borders::default(),
            shadows: Vec::new(),
            text_shadow: None,
            transition: Transition::default(),
            padding: Edges::default(),
            margin: Edges::default(),
            gap: 0,
            min_width: 0,
            min_height: 0,
            width: None,
            height: None,
            font_size: DEFAULT_FONT_SIZE,
            bold: false,
            mono: false,
            uppercase: false,
            icon_size: DEFAULT_ICON_SIZE,
            icon_color: None,
            text_align: None,
            outline: Line::default(),
            outline_offset: 0,
            opacity: 255,
            hidden: false,
            cursor: None,
            radii: Radii::default(),
            reversed: false,
            variables: Rc::default(),
        }
    }
}

fn radii(value: &str, font_size: u32) -> Option<Radii> {
    let v: Option<Vec<u32>> = words(value.split('/').next()?)
        .iter()
        .map(|w| unsigned(w, font_size))
        .collect();
    Some(match v?.as_slice() {
        [all] => Radii::all(*all),
        [a, b] => Radii {
            top_left: *a,
            top_right: *b,
            bottom_right: *a,
            bottom_left: *b,
        },
        [a, b, c] => Radii {
            top_left: *a,
            top_right: *b,
            bottom_right: *c,
            bottom_left: *b,
        },
        [a, b, c, d] => Radii {
            top_left: *a,
            top_right: *b,
            bottom_right: *c,
            bottom_left: *d,
        },
        _ => return None,
    })
}

fn edges(value: &str, font_size: u32) -> Option<Edges> {
    let v: Option<Vec<u32>> = words(value).iter().map(|w| unsigned(w, font_size)).collect();
    let v = v?;
    Some(match v.as_slice() {
        [all] => Edges {
            top: *all,
            right: *all,
            bottom: *all,
            left: *all,
        },
        [y, x] => Edges {
            top: *y,
            right: *x,
            bottom: *y,
            left: *x,
        },
        [t, x, b] => Edges {
            top: *t,
            right: *x,
            bottom: *b,
            left: *x,
        },
        [t, r, b, l] => Edges {
            top: *t,
            right: *r,
            bottom: *b,
            left: *l,
        },
        _ => return None,
    })
}

const BORDER_STYLES: [&str; 8] = [
    "solid", "dashed", "dotted", "double", "inset", "outset", "groove", "ridge",
];

fn line(value: &str, font_size: u32, current: Color) -> Option<Line> {
    let mut out = Line {
        width: 0,
        color: current,
    };
    let mut styled = false;
    for word in words(value) {
        if word == "none" || word == "hidden" {
            return Some(Line::default());
        }
        if BORDER_STYLES.contains(&word) {
            styled = true;
        } else if let Some(width) = unsigned(word, font_size) {
            out.width = width;
        } else {
            out.color = color(word, current)?;
        }
    }
    if styled && out.width == 0 && !value.split_whitespace().any(|w| w == "0") {
        out.width = 1;
    }
    Some(out)
}

fn shadows(value: &str, font_size: u32, current: Color) -> Option<Vec<Shadow>> {
    if value.trim() == "none" {
        return Some(Vec::new());
    }
    split_top(value, ',')
        .into_iter()
        .map(|one| {
            let mut shadow = Shadow {
                color: current,
                ..Shadow::default()
            };
            let mut lengths = Vec::new();
            for word in words(one) {
                if word == "inset" {
                    shadow.inset = true;
                } else if let Some(l) = length(word, font_size) {
                    lengths.push(l);
                } else {
                    shadow.color = color(word, current)?;
                }
            }
            match lengths.as_slice() {
                [dx, dy, rest @ ..] if rest.len() <= 2 => {
                    shadow.dx = *dx;
                    shadow.dy = *dy;
                    shadow.blur = u32::try_from(rest.first().copied().unwrap_or(0)).ok()?;
                    shadow.spread = rest.get(1).copied().unwrap_or(0);
                    Some(shadow)
                }
                _ => None,
            }
        })
        .collect()
}

fn milliseconds(word: &str) -> Option<u32> {
    let (number, unit) = match word.strip_suffix("ms") {
        Some(number) => (number, 1.0),
        None => (word.strip_suffix('s')?, 1000.0),
    };
    let time = number.parse::<f32>().ok()? * unit;
    (0.0..=MAX_TRANSITION_MS).contains(&time).then_some(time as u32)
}

fn transition(value: &str) -> Option<Transition> {
    let words = words(value);
    if words.as_slice() == ["none"] {
        return Some(Transition::default());
    }
    Some(Transition {
        millis: words.iter().find_map(|w| milliseconds(w))?,
        glides: words.contains(&"transform"),
    })
}

fn fill(value: &str, current: Color) -> Option<Fill> {
    let value = value.trim();
    if value == "none" {
        return Some(Fill::None);
    }
    if let Some(args) = function(value, "linear-gradient") {
        let parts = split_top(args, ',');
        let (axis, stops) = match parts.first().and_then(|p| p.strip_prefix("to ")) {
            Some(direction) => (
                match direction.trim() {
                    "right" | "left" => Axis::Horizontal,
                    "bottom" | "top" => Axis::Vertical,
                    _ => return None,
                },
                &parts[1..],
            ),
            None => (Axis::Vertical, &parts[..]),
        };
        let reversed = parts.first().is_some_and(|p| matches!(p.trim(), "to left" | "to top"));
        let first = stops
            .first()
            .and_then(|w| words(w).first().and_then(|c| color(c, current)))?;
        let last = stops
            .last()
            .and_then(|w| words(w).first().and_then(|c| color(c, current)))?;
        let (from, to) = match reversed {
            true => (last, first),
            false => (first, last),
        };
        return Some(Fill::Gradient { from, to, axis });
    }
    let words = words(value);
    let found = words.iter().find_map(|w| color(w, current))?;
    Some(Fill::Solid(found))
}

fn font_size(value: &str, parent: u32) -> Option<u32> {
    words(value).iter().find_map(|w| {
        let size = w.split('/').next()?;
        unsigned(size, parent).or_else(|| {
            let percent = size.strip_suffix('%')?.parse::<f32>().ok()?;
            Some((percent * parent as f32 / 100.0) as u32)
        })
    })
}

fn weight(value: &str) -> Option<bool> {
    match value.trim() {
        "bold" | "bolder" => Some(true),
        "normal" | "lighter" => Some(false),
        number => number.parse::<u32>().ok().map(|w| w >= BOLD_WEIGHT),
    }
}

fn set_lines(style: &mut Style, which: &str, value: &str) -> Option<()> {
    let (font, current) = (style.font_size, style.color);
    let mut borders = style.borders;
    match which {
        "border" => {
            let l = line(value, font, current)?;
            borders.sides().into_iter().for_each(|s| *s = l);
        }
        "border-top" => borders.top = line(value, font, current)?,
        "border-right" => borders.right = line(value, font, current)?,
        "border-bottom" => borders.bottom = line(value, font, current)?,
        "border-left" => borders.left = line(value, font, current)?,
        "border-color" => {
            let c = color(value, current)?;
            borders.sides().into_iter().for_each(|s| s.color = c);
        }
        "border-width" => {
            let e = edges(value, font)?;
            borders.top.width = e.top;
            borders.right.width = e.right;
            borders.bottom.width = e.bottom;
            borders.left.width = e.left;
        }
        _ => return None,
    }
    style.borders = borders;
    Some(())
}

fn size(value: &str, font: u32) -> Option<Option<u32>> {
    match value.trim() {
        "auto" => Some(None),
        v => unsigned(v, font).map(Some),
    }
}

impl Style {
    pub fn inherit(parent: &Self) -> Self {
        Self {
            color: parent.color,
            font_size: parent.font_size,
            bold: parent.bold,
            mono: parent.mono,
            uppercase: parent.uppercase,
            icon_size: parent.icon_size,
            text_align: parent.text_align,
            text_shadow: parent.text_shadow,
            cursor: parent.cursor,
            variables: parent.variables.clone(),
            ..Self::default()
        }
    }

    pub fn set_color(&mut self, value: &str, parent: &Self) -> Option<()> {
        self.color = match value.trim() {
            "inherit" => parent.color,
            v => color(v, parent.color)?,
        };
        Some(())
    }

    pub fn set_font(&mut self, name: &str, value: &str, parent: &Self) -> Option<()> {
        match name {
            "font-size" => self.font_size = font_size(value, parent.font_size)?,
            "font-weight" => self.bold = weight(value)?,
            "font" => {
                self.font_size = font_size(value, parent.font_size)?;
                self.bold = words(value).iter().any(|w| weight(w) == Some(true));
                self.mono = value.contains("monospace");
            }
            "font-family" => self.mono = value.contains("monospace"),
            _ => return None,
        }
        Some(())
    }

    pub fn set(&mut self, name: &str, value: &str) -> Option<()> {
        let (font, current) = (self.font_size, self.color);
        match name {
            "background" | "background-color" | "background-image" => self.fill = fill(value, current)?,
            "box-shadow" => self.shadows = shadows(value, font, current)?,
            "text-shadow" => self.text_shadow = shadows(value, font, current)?.first().copied(),
            "transition" => self.transition = transition(value)?,
            "padding" => self.padding = edges(value, font)?,
            "padding-top" => self.padding.top = unsigned(value, font)?,
            "padding-right" => self.padding.right = unsigned(value, font)?,
            "padding-bottom" => self.padding.bottom = unsigned(value, font)?,
            "padding-left" => self.padding.left = unsigned(value, font)?,
            "margin" => self.margin = edges(value, font)?,
            "margin-top" => self.margin.top = unsigned(value, font)?,
            "margin-right" => self.margin.right = unsigned(value, font)?,
            "margin-bottom" => self.margin.bottom = unsigned(value, font)?,
            "margin-left" => self.margin.left = unsigned(value, font)?,
            "gap" => self.gap = words(value).first().and_then(|w| unsigned(w, font))?,
            "min-width" => self.min_width = unsigned(value, font)?,
            "min-height" => self.min_height = unsigned(value, font)?,
            "width" => self.width = size(value, font)?,
            "height" => self.height = size(value, font)?,
            "icon-size" | "-gtk-icon-size" => self.icon_size = unsigned(value, font)?,
            "icon-color" => self.icon_color = Some(color(value, current)?),
            "outline" => self.outline = line(value, font, current)?,
            "outline-offset" => self.outline_offset = length(value, font)?,
            "opacity" => {
                let v = value.trim().parse::<f32>().ok()?;
                self.opacity = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
            }
            "display" => self.hidden = value.trim() == "none",
            "border-radius" => self.radii = radii(value, font)?,
            "border-top-left-radius" => self.radii.top_left = unsigned(value, font)?,
            "border-top-right-radius" => self.radii.top_right = unsigned(value, font)?,
            "border-bottom-right-radius" => self.radii.bottom_right = unsigned(value, font)?,
            "border-bottom-left-radius" => self.radii.bottom_left = unsigned(value, font)?,
            "flex-direction" => {
                self.reversed = match value.trim() {
                    "row-reverse" | "column-reverse" => true,
                    "row" | "column" => false,
                    _ => return None,
                }
            }
            "cursor" => self.cursor = Some(Cursor::parse(value)?),
            "text-transform" => {
                self.uppercase = match value.trim() {
                    "uppercase" => true,
                    "none" => false,
                    _ => return None,
                }
            }
            "text-align" => {
                self.text_align = Some(match value.trim() {
                    "left" | "start" => TextAlign::Start,
                    "center" => TextAlign::Center,
                    "right" | "end" => TextAlign::End,
                    _ => return None,
                })
            }
            other => return set_lines(self, other, value),
        }
        Some(())
    }
}
