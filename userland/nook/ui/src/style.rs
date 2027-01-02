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
const MOST_GROWTH: u32 = 100;
pub const TRACKING_UNIT: f32 = 100.0;
const MOST_TRACKING: f32 = 20.0;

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

pub const FULL_WEIGHT: u32 = 256;
const MOST_STOPS: usize = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stop {
    pub at: u32,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ramp {
    stops: [Stop; MOST_STOPS],
    len: usize,
}

impl Ramp {
    pub fn new(stops: &[Stop]) -> Option<Self> {
        let in_order = stops.is_sorted_by_key(|stop| stop.at);
        if stops.is_empty() || stops.len() > MOST_STOPS || !in_order {
            return None;
        }
        let mut ramp = Self {
            len: stops.len(),
            ..Self::default()
        };
        ramp.stops[..stops.len()].copy_from_slice(stops);
        Some(ramp)
    }

    pub fn solid(color: Color) -> Self {
        let mut ramp = Self {
            len: 1,
            ..Self::default()
        };
        ramp.stops[0].color = color;
        ramp
    }

    pub fn stops(&self) -> &[Stop] {
        &self.stops[..self.len]
    }

    pub fn at(&self, weight: u32) -> Color {
        let stops = self.stops();
        let next = stops.partition_point(|stop| stop.at <= weight);
        match (next.checked_sub(1).and_then(|i| stops.get(i)), stops.get(next)) {
            (Some(before), Some(after)) => before.color.mix(
                after.color,
                (weight - before.at) * FULL_WEIGHT / (after.at - before.at).max(1),
            ),
            (Some(only), None) | (None, Some(only)) => only.color,
            (None, None) => Color::TRANSPARENT,
        }
    }

    pub fn mix(&self, other: &Self, weight: u32) -> Self {
        let mut mixed = match self.len > other.len {
            true => *self,
            false => *other,
        };
        for stop in &mut mixed.stops[..mixed.len] {
            stop.color = self.at(stop.at).mix(other.at(stop.at), weight);
        }
        mixed
    }

    fn reversed(mut self) -> Self {
        let stops = &mut self.stops[..self.len];
        stops.reverse();
        for stop in stops {
            stop.at = FULL_WEIGHT - stop.at;
        }
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fill {
    #[default]
    None,
    Solid(Color),
    Gradient {
        ramp: Ramp,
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
    pub order: i32,
    pub grow: Option<u32>,
    pub tracking: i32,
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
            order: 0,
            grow: None,
            tracking: 0,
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

fn tracking(value: &str, font_size: u32) -> Option<i32> {
    let word = value.trim();
    if matches!(word, "normal" | "0") {
        return Some(0);
    }
    let pixels = match word.strip_suffix("em") {
        Some(number) => number.parse::<f32>().ok()? * font_size as f32,
        None => word.strip_suffix("px")?.parse::<f32>().ok()?,
    };
    (-MOST_TRACKING..=MOST_TRACKING)
        .contains(&pixels)
        .then_some((pixels * TRACKING_UNIT) as i32)
}

fn stop(text: &str, usual: u32, current: Color) -> Option<Stop> {
    let parts = words(text);
    let (shade, place) = match parts.as_slice() {
        [shade] => (*shade, None),
        [shade, place] => (*shade, Some(*place)),
        _ => return None,
    };
    let at = match place {
        Some(place) => {
            let share = place.strip_suffix('%')?.parse::<f32>().ok()?;
            (share.clamp(0.0, 100.0) * FULL_WEIGHT as f32 / 100.0) as u32
        }
        None => usual,
    };
    Some(Stop {
        at,
        color: color(shade, current)?,
    })
}

fn ramp(stops: &[&str], current: Color) -> Option<Ramp> {
    let last = (stops.len() as u32).saturating_sub(1).max(1);
    let stops: Option<Vec<Stop>> = stops
        .iter()
        .zip(0..)
        .map(|(text, i)| stop(text, i * FULL_WEIGHT / last, current))
        .collect();
    Ramp::new(&stops?)
}

fn fill(value: &str, current: Color) -> Option<Fill> {
    let value = value.trim();
    if value == "none" {
        return Some(Fill::None);
    }
    if let Some(args) = function(value, "linear-gradient") {
        let parts = split_top(args, ',');
        let direction = parts.first()?.trim();
        let (axis, is_backwards, stops) = match direction {
            "to bottom" | "180deg" => (Axis::Vertical, false, &parts[1..]),
            "to top" | "0deg" => (Axis::Vertical, true, &parts[1..]),
            "to right" | "90deg" => (Axis::Horizontal, false, &parts[1..]),
            "to left" | "270deg" => (Axis::Horizontal, true, &parts[1..]),
            _ => (Axis::Vertical, false, &parts[..]),
        };
        let forward = ramp(stops, current)?;
        let ramp = match is_backwards {
            true => forward.reversed(),
            false => forward,
        };
        return Some(Fill::Gradient { ramp, axis });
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
            tracking: parent.tracking,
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
            "order" => self.order = value.trim().parse().ok()?,
            "flex-grow" => self.grow = Some(value.trim().parse::<u32>().ok().filter(|&g| g <= MOST_GROWTH)?),
            "letter-spacing" => self.tracking = tracking(value, font)?,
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
