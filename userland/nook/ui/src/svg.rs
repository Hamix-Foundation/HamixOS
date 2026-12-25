use alloc::vec::Vec;

use hxdraw::{Color, Mask, Path, Transform};

use crate::value;

const MIN_STROKE_PIXELS: f32 = 1.2;
const MAX_DEPTH: usize = 16;
const DEFAULT_VIEW: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    None,
    Current,
    Solid(Color),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Presentation {
    fill: Paint,
    stroke: Paint,
    stroke_width: f32,
    fill_opacity: f32,
    stroke_opacity: f32,
    opacity: f32,
}

impl Default for Presentation {
    fn default() -> Self {
        Self {
            fill: Paint::Solid(Color::BLACK),
            stroke: Paint::None,
            stroke_width: 1.0,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            opacity: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SvgError {
    NoRoot,
    BadTag,
    TooDeep,
}

pub struct Layer {
    pub mask: Mask,
    pub paint: Paint,
    pub alpha: u8,
}

struct Tag<'a> {
    name: &'a str,
    attributes: Vec<(&'a str, &'a str)>,
    closing: bool,
    empty: bool,
}

fn tags(text: &str) -> impl Iterator<Item = Result<Tag<'_>, SvgError>> {
    let mut rest = text;
    core::iter::from_fn(move || {
        loop {
            let start = rest.find('<')?;
            rest = &rest[start + 1..];
            if let Some(comment) = rest.strip_prefix("!--") {
                rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
                continue;
            }
            if rest.starts_with('?') || rest.starts_with('!') {
                rest = rest.find('>').map_or("", |end| &rest[end + 1..]);
                continue;
            }
            let Some(end) = rest.find('>') else {
                return Some(Err(SvgError::BadTag));
            };
            let body = &rest[..end];
            rest = &rest[end + 1..];
            return Some(parse_tag(body));
        }
    })
}

fn parse_tag(body: &str) -> Result<Tag<'_>, SvgError> {
    let closing = body.starts_with('/');
    let body = body.trim_start_matches('/');
    let empty = body.ends_with('/');
    let body = body.trim_end_matches('/').trim();
    let name_end = body.find(|c: char| c.is_whitespace()).unwrap_or(body.len());
    let name = &body[..name_end];
    let mut attributes = Vec::new();
    let mut rest = body[name_end..].trim_start();
    while !rest.is_empty() {
        let eq = rest.find('=').ok_or(SvgError::BadTag)?;
        let key = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after
            .chars()
            .next()
            .filter(|&q| q == '"' || q == '\'')
            .ok_or(SvgError::BadTag)?;
        let close = after[1..].find(quote).ok_or(SvgError::BadTag)?;
        attributes.push((key, &after[1..1 + close]));
        rest = after[close + 2..].trim_start();
    }
    Ok(Tag {
        name,
        attributes,
        closing,
        empty,
    })
}

fn number(text: &str) -> Option<f32> {
    let trimmed = text.trim().trim_end_matches("px");
    trimmed.parse().ok()
}

fn numbers(text: &str) -> Vec<f32> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter_map(|w| w.parse().ok())
        .collect()
}

fn paint(text: &str) -> Option<Paint> {
    match text.trim() {
        "none" | "transparent" => Some(Paint::None),
        "currentColor" => Some(Paint::Current),
        other => value::color(other, Color::BLACK).map(Paint::Solid),
    }
}

fn unit(text: &str) -> Option<f32> {
    number(text).map(|n| n.clamp(0.0, 1.0))
}

fn apply_style(p: &mut Presentation, key: &str, value: &str) {
    let value = value.trim();
    match key.trim() {
        "fill" => p.fill = paint(value).unwrap_or(p.fill),
        "stroke" => p.stroke = paint(value).unwrap_or(p.stroke),
        "stroke-width" => p.stroke_width = number(value).unwrap_or(p.stroke_width),
        "fill-opacity" => p.fill_opacity = unit(value).unwrap_or(p.fill_opacity),
        "stroke-opacity" => p.stroke_opacity = unit(value).unwrap_or(p.stroke_opacity),
        "opacity" => p.opacity = unit(value).map_or(p.opacity, |o| o * p.opacity),
        "style" => {
            for declaration in value.split(';') {
                if let Some((k, v)) = declaration.split_once(':') {
                    apply_style(p, k, v);
                }
            }
        }
        _ => {}
    }
}

fn attribute<'a>(tag: &Tag<'a>, key: &str) -> Option<&'a str> {
    tag.attributes.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

fn float(tag: &Tag, key: &str) -> f32 {
    attribute(tag, key).and_then(number).unwrap_or(0.0)
}

fn rounded_rect(path: &mut Path, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let r = r.min(w / 2.0).min(h / 2.0);
    if r <= 0.0 {
        path.rect(x, y, w, h);
        return;
    }
    path.move_to(x + r, y);
    path.line_to(x + w - r, y);
    path.quad_to(x + w, y, x + w, y + r);
    path.line_to(x + w, y + h - r);
    path.quad_to(x + w, y + h, x + w - r, y + h);
    path.line_to(x + r, y + h);
    path.quad_to(x, y + h, x, y + h - r);
    path.line_to(x, y + r);
    path.quad_to(x, y, x + r, y);
    path.close();
}

fn points(path: &mut Path, list: &str, close: bool) {
    let values = numbers(list);
    for (i, &[x, y]) in values.as_chunks::<2>().0.iter().enumerate() {
        match i {
            0 => path.move_to(x, y),
            _ => path.line_to(x, y),
        }
    }
    if close {
        path.close();
    }
}

fn shape(tag: &Tag, transform: Transform) -> Option<(Path, bool)> {
    let mut path = Path::new(transform);
    let closed = match tag.name {
        "path" => {
            crate::icons::trace(&mut path, attribute(tag, "d")?)?;
            true
        }
        "circle" => {
            path.circle(float(tag, "cx"), float(tag, "cy"), float(tag, "r"));
            true
        }
        "ellipse" => {
            path.circle(
                float(tag, "cx"),
                float(tag, "cy"),
                float(tag, "rx").max(float(tag, "ry")),
            );
            true
        }
        "rect" => {
            let r = attribute(tag, "rx")
                .or(attribute(tag, "ry"))
                .and_then(number)
                .unwrap_or(0.0);
            let (w, h) = (float(tag, "width"), float(tag, "height"));
            rounded_rect(&mut path, float(tag, "x"), float(tag, "y"), w, h, r);
            true
        }
        "line" => {
            path.move_to(float(tag, "x1"), float(tag, "y1"));
            path.line_to(float(tag, "x2"), float(tag, "y2"));
            false
        }
        "polyline" => {
            points(&mut path, attribute(tag, "points")?, false);
            false
        }
        "polygon" => {
            points(&mut path, attribute(tag, "points")?, true);
            true
        }
        _ => return None,
    };
    Some((path, closed))
}

fn alpha(opacity: f32) -> u8 {
    (opacity.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

pub fn render(source: &str, size: u32) -> Result<Vec<Layer>, SvgError> {
    let mut layers = Vec::new();
    let mut stack: Vec<Presentation> = Vec::new();
    let mut transform = None;
    for tag in tags(source) {
        let tag = tag?;
        if tag.closing {
            stack.pop();
            continue;
        }
        let parent = stack.last().copied().unwrap_or_default();
        let mut own = parent;
        for &(k, v) in &tag.attributes {
            apply_style(&mut own, k, v);
        }
        if tag.name == "svg" {
            let view = attribute(&tag, "viewBox").map(numbers).unwrap_or_default();
            let (vx, vy, vw, vh) = match view.as_slice() {
                &[x, y, w, h] if w > 0.0 && h > 0.0 => (x, y, w, h),
                _ => (0.0, 0.0, DEFAULT_VIEW, DEFAULT_VIEW),
            };
            let scale = size as f32 / vw.max(vh);
            transform = Some(Transform {
                scale_x: scale,
                scale_y: scale,
                dx: -vx * scale,
                dy: -vy * scale,
            });
        }
        let Some(t) = transform else {
            return Err(SvgError::NoRoot);
        };
        if let Some((path, closed)) = shape(&tag, t) {
            if closed
                && own.fill != Paint::None
                && let Some(mask) = path.rasterize()
            {
                layers.push(Layer {
                    mask,
                    paint: own.fill,
                    alpha: alpha(own.fill_opacity * own.opacity),
                });
            }
            if own.stroke != Paint::None {
                let width = (own.stroke_width * t.scale_x).max(MIN_STROKE_PIXELS);
                if let Some(mask) = path.stroke(width).rasterize() {
                    layers.push(Layer {
                        mask,
                        paint: own.stroke,
                        alpha: alpha(own.stroke_opacity * own.opacity),
                    });
                }
            }
        }
        if !tag.empty {
            if stack.len() >= MAX_DEPTH {
                return Err(SvgError::TooDeep);
            }
            stack.push(own);
        }
    }
    match transform {
        Some(_) => Ok(layers),
        None => Err(SvgError::NoRoot),
    }
}
