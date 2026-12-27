use std::collections::HashMap;

use hxdraw::{Color, ImageMut, Path};
use nook_scene::{FontStyle, TextRun};

use crate::css::{ElementState, Rgba, Selector, Stylesheet, color_from_text, matches, parse_stylesheet};
use crate::dom::{Document, Element, NodeId};
use crate::layout::Fonts;

const MAX_DEPTH: usize = 40;
const MAX_NODES: usize = 60_000;
const MAX_EDGE: u32 = 4096;
const ARC_STEP: f32 = std::f32::consts::FRAC_PI_2;

#[derive(Clone, Copy, Debug)]
struct Matrix([f32; 6]);

impl Matrix {
    const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    fn then(self, inner: Self) -> Self {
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

    fn apply(self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    fn inverse(self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        (det.abs() > 1e-9).then(|| {
            Self([
                d / det,
                -b / det,
                -c / det,
                a / det,
                (c * f - d * e) / det,
                (b * e - a * f) / det,
            ])
        })
    }

    fn scale(self) -> f32 {
        let [a, b, c, d, ..] = self.0;
        (a * d - b * c).abs().sqrt()
    }
}

#[derive(Clone, Debug)]
enum Paint {
    None,
    Solid(Rgba),
    Server(String),
}

#[derive(Clone, Debug)]
struct Look {
    fill: Paint,
    stroke: Paint,
    stroke_width: f32,
    fill_opacity: f32,
    stroke_opacity: f32,
    opacity: f32,
    color: Rgba,
    font_size: f32,
    bold: bool,
    italic: bool,
    anchor: f32,
    even_odd: bool,
}

struct Renderer<'a, 'p> {
    document: &'a Document,
    sheets: Vec<Stylesheet>,
    ids: HashMap<&'a str, NodeId>,
    target: ImageMut<'p>,
    fonts: &'a Fonts,
    nodes: usize,
}

struct Numbers<'a> {
    rest: &'a str,
}

impl Numbers<'_> {
    fn skip(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', ',', '\n', '\t', '\r']);
    }

    fn flag(&mut self) -> Option<f32> {
        self.skip();
        let flag = self.rest.chars().next().filter(|c| matches!(c, '0' | '1'))?;
        self.rest = &self.rest[1..];
        Some(if flag == '1' { 1.0 } else { 0.0 })
    }

    fn next(&mut self) -> Option<f32> {
        self.skip();
        let bytes = self.rest.as_bytes();
        let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
        let (mut dot, mut digits) = (false, false);
        while let Some(b) = bytes.get(end) {
            match b {
                b'0'..=b'9' => digits = true,
                b'.' if !dot => dot = true,
                _ => break,
            }
            end += 1;
        }
        if !digits {
            return None;
        }
        if matches!(bytes.get(end), Some(b'e' | b'E')) {
            let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
            let count = bytes[(end + 1 + sign).min(bytes.len())..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            if count > 0 {
                end += 1 + sign + count;
            }
        }
        let value = self.rest[..end].parse().ok();
        self.rest = &self.rest[end..];
        value
    }
}

fn numbers(text: &str) -> Vec<f32> {
    let mut source = Numbers { rest: text };
    std::iter::from_fn(|| source.next()).collect()
}

fn length(text: Option<&str>, whole: f32) -> Option<f32> {
    let text = text?.trim();
    let mut source = Numbers { rest: text };
    let value = source.next()?;
    Some(match source.rest.trim() {
        "%" => value * whole / 100.0,
        "em" => value * 16.0,
        "ex" => value * 8.0,
        "pt" => value * 4.0 / 3.0,
        "in" => value * 96.0,
        "cm" => value * 96.0 / 2.54,
        "mm" => value * 96.0 / 25.4,
        _ => value,
    })
}

fn view_box(element: &Element) -> Option<[f32; 4]> {
    let list = numbers(element.get("viewbox")?);
    <[f32; 4]>::try_from(list).ok().filter(|b| b[2] > 0.0 && b[3] > 0.0)
}

pub fn natural_size(element: &Element) -> (Option<f32>, Option<f32>) {
    let given = |name: &str| {
        element
            .get(name)
            .filter(|v| !v.trim_end().ends_with('%'))
            .and_then(|v| length(Some(v), 0.0))
            .filter(|v| *v > 0.0)
    };
    let (width, height) = (given("width"), given("height"));
    match (width, height, view_box(element)) {
        (Some(w), Some(h), _) => (Some(w), Some(h)),
        (Some(w), None, Some(b)) => (Some(w), Some(w * b[3] / b[2])),
        (None, Some(h), Some(b)) => (Some(h * b[2] / b[3]), Some(h)),
        (None, None, Some(b)) => (Some(b[2]), Some(b[3])),
        (w, h, None) => (w, h),
    }
}

fn transform(text: &str) -> Matrix {
    let mut all = Matrix::IDENTITY;
    let mut rest = text;
    while let Some((name, after)) = rest.split_once('(') {
        let Some((inside, next)) = after.split_once(')') else {
            break;
        };
        let n = numbers(inside);
        let at = |i: usize| n.get(i).copied();
        let name = name.trim_matches([' ', ',', '\n', '\t']);
        let one = match name {
            "matrix" => <[f32; 6]>::try_from(n.clone()).map_or(Matrix::IDENTITY, Matrix),
            "translate" => Matrix([1.0, 0.0, 0.0, 1.0, at(0).unwrap_or(0.0), at(1).unwrap_or(0.0)]),
            "scale" => {
                let x = at(0).unwrap_or(1.0);
                Matrix([x, 0.0, 0.0, at(1).unwrap_or(x), 0.0, 0.0])
            }
            "rotate" => {
                let (sin, cos) = at(0).unwrap_or(0.0).to_radians().sin_cos();
                let (cx, cy) = (at(1).unwrap_or(0.0), at(2).unwrap_or(0.0));
                Matrix([1.0, 0.0, 0.0, 1.0, cx, cy])
                    .then(Matrix([cos, sin, -sin, cos, 0.0, 0.0]))
                    .then(Matrix([1.0, 0.0, 0.0, 1.0, -cx, -cy]))
            }
            "skewx" | "skewX" => Matrix([1.0, 0.0, at(0).unwrap_or(0.0).to_radians().tan(), 1.0, 0.0, 0.0]),
            "skewy" | "skewY" => Matrix([1.0, at(0).unwrap_or(0.0).to_radians().tan(), 0.0, 1.0, 0.0, 0.0]),
            _ => Matrix::IDENTITY,
        };
        all = all.then(one);
        rest = next;
    }
    all
}

struct Pen {
    path: Path,
    matrix: Matrix,
    at: (f32, f32),
    start: (f32, f32),
}

impl Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.matrix.apply(x, y);
        self.path.move_to(p.0, p.1);
        (self.at, self.start) = ((x, y), (x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.matrix.apply(x, y);
        self.path.line_to(p.0, p.1);
        self.at = (x, y);
    }

    fn cubic_to(&mut self, a: (f32, f32), b: (f32, f32), end: (f32, f32)) {
        let (p, q, r) = (
            self.matrix.apply(a.0, a.1),
            self.matrix.apply(b.0, b.1),
            self.matrix.apply(end.0, end.1),
        );
        self.path.cubic_to(p.0, p.1, q.0, q.1, r.0, r.1);
        self.at = end;
    }

    fn quad_to(&mut self, c: (f32, f32), end: (f32, f32)) {
        let (p, r) = (self.matrix.apply(c.0, c.1), self.matrix.apply(end.0, end.1));
        self.path.quad_to(p.0, p.1, r.0, r.1);
        self.at = end;
    }

    fn close(&mut self) {
        self.path.close();
        self.at = self.start;
    }

    fn arc_to(&mut self, radii: (f32, f32), angle: f32, large: bool, sweep: bool, end: (f32, f32)) {
        let start = self.at;
        let (mut rx, mut ry) = (radii.0.abs(), radii.1.abs());
        if rx < 1e-6 || ry < 1e-6 || start == end {
            return self.line_to(end.0, end.1);
        }
        let (sin, cos) = angle.to_radians().sin_cos();
        let (dx, dy) = ((start.0 - end.0) / 2.0, (start.1 - end.1) / 2.0);
        let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
        let over = (x1 / rx).powi(2) + (y1 / ry).powi(2);
        if over > 1.0 {
            (rx, ry) = (rx * over.sqrt(), ry * over.sqrt());
        }
        let below = (rx * y1).powi(2) + (ry * x1).powi(2);
        let above = ((rx * ry).powi(2) - below).max(0.0);
        let sign = if large == sweep { -1.0 } else { 1.0 };
        let factor = sign * (above / below).sqrt();
        let (cx1, cy1) = (factor * rx * y1 / ry, -factor * ry * x1 / rx);
        let (cx, cy) = (
            cos * cx1 - sin * cy1 + (start.0 + end.0) / 2.0,
            sin * cx1 + cos * cy1 + (start.1 + end.1) / 2.0,
        );
        let from = ((y1 - cy1) / ry).atan2((x1 - cx1) / rx);
        let to = ((-y1 - cy1) / ry).atan2((-x1 - cx1) / rx);
        let mut sweep_angle = to - from;
        if sweep && sweep_angle < 0.0 {
            sweep_angle += std::f32::consts::TAU;
        } else if !sweep && sweep_angle > 0.0 {
            sweep_angle -= std::f32::consts::TAU;
        }
        let steps = (sweep_angle.abs() / ARC_STEP).ceil().clamp(1.0, 8.0);
        let step = sweep_angle / steps;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        let on = |t: f32| (rx * t.cos(), ry * t.sin());
        let slope = |t: f32| (-rx * t.sin(), ry * t.cos());
        let place = |(x, y): (f32, f32)| (cos * x - sin * y + cx, sin * x + cos * y + cy);
        for i in 0..steps as usize {
            let (a, b) = (from + step * i as f32, from + step * (i + 1) as f32);
            let ((ax, ay), (bx, by)) = (on(a), on(b));
            let ((sax, say), (sbx, sby)) = (slope(a), slope(b));
            self.cubic_to(
                place((ax + k * sax, ay + k * say)),
                place((bx - k * sbx, by - k * sby)),
                place((bx, by)),
            );
        }
        self.at = end;
    }

    fn data(&mut self, text: &str) -> Option<()> {
        let mut n = Numbers { rest: text };
        let mut command = ' ';
        let mut control = (0.0, 0.0);
        let mut before = ' ';
        loop {
            n.skip();
            let c = n.rest.chars().next()?;
            if c.is_ascii_alphabetic() {
                command = c;
                n.rest = &n.rest[1..];
            } else if command == ' ' {
                return None;
            }
            let relative = command.is_ascii_lowercase();
            let (ox, oy) = if relative { self.at } else { (0.0, 0.0) };
            let kind = command.to_ascii_uppercase();
            let mirrored = |family: [char; 2], at: (f32, f32)| match family.contains(&before) {
                true => (2.0 * at.0 - control.0, 2.0 * at.1 - control.1),
                false => at,
            };
            match kind {
                'M' => {
                    let (x, y) = (n.next()? + ox, n.next()? + oy);
                    self.move_to(x, y);
                    command = if relative { 'l' } else { 'L' };
                }
                'L' => {
                    let (x, y) = (n.next()? + ox, n.next()? + oy);
                    self.line_to(x, y);
                }
                'H' => {
                    let x = n.next()? + ox;
                    self.line_to(x, self.at.1);
                }
                'V' => {
                    let y = n.next()? + oy;
                    self.line_to(self.at.0, y);
                }
                'C' | 'S' => {
                    let a = match kind {
                        'C' => (n.next()? + ox, n.next()? + oy),
                        _ => mirrored(['C', 'S'], self.at),
                    };
                    let b = (n.next()? + ox, n.next()? + oy);
                    let end = (n.next()? + ox, n.next()? + oy);
                    self.cubic_to(a, b, end);
                    control = b;
                }
                'Q' | 'T' => {
                    let c = match kind {
                        'Q' => (n.next()? + ox, n.next()? + oy),
                        _ => mirrored(['Q', 'T'], self.at),
                    };
                    let end = (n.next()? + ox, n.next()? + oy);
                    self.quad_to(c, end);
                    control = c;
                }
                'A' => {
                    let radii = (n.next()?, n.next()?);
                    let angle = n.next()?;
                    let (large, sweep) = (n.flag()? != 0.0, n.flag()? != 0.0);
                    let end = (n.next()? + ox, n.next()? + oy);
                    self.arc_to(radii, angle, large, sweep, end);
                }
                'Z' => self.close(),
                _ => return None,
            }
            before = kind;
        }
    }
}

fn paint(text: &str, color: Rgba) -> Option<Paint> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("url(") {
        let id = rest.split(')').next()?.trim_matches(['"', '\'', ' ', '#']);
        return Some(Paint::Server(id.into()));
    }
    match text {
        "none" => Some(Paint::None),
        "currentColor" | "currentcolor" | "context-fill" => Some(Paint::Solid(color)),
        text => color_from_text(text).map(Paint::Solid),
    }
}

fn faded(color: Rgba, opacity: f32) -> Color {
    let [r, g, b, a] = color.parts();
    Color::rgba(r, g, b, (f32::from(a) * opacity.clamp(0.0, 1.0)) as u8)
}

fn declared(look: &mut Look, name: &str, value: &str) {
    let value = value.trim().trim_end_matches("!important").trim();
    let real = |v: &str| length(Some(v), 1.0);
    match name.trim() {
        "fill" => look.fill = paint(value, look.color).unwrap_or(look.fill.clone()),
        "stroke" => look.stroke = paint(value, look.color).unwrap_or(look.stroke.clone()),
        "stroke-width" => look.stroke_width = real(value).unwrap_or(look.stroke_width),
        "fill-opacity" => look.fill_opacity = real(value).unwrap_or(1.0),
        "stroke-opacity" => look.stroke_opacity = real(value).unwrap_or(1.0),
        "opacity" => look.opacity *= real(value).unwrap_or(1.0).clamp(0.0, 1.0),
        "color" => look.color = color_from_text(value).unwrap_or(look.color),
        "font-size" => look.font_size = real(value).unwrap_or(look.font_size),
        "font-weight" => look.bold = matches!(value, "bold" | "bolder" | "600" | "700" | "800" | "900"),
        "font-style" => look.italic = matches!(value, "italic" | "oblique"),
        "fill-rule" => look.even_odd = value == "evenodd",
        "text-anchor" => {
            look.anchor = match value {
                "middle" => 0.5,
                "end" => 1.0,
                _ => 0.0,
            }
        }
        _ => {}
    }
}

const PRESENTATION: [&str; 12] = [
    "fill-rule",
    "color",
    "fill",
    "stroke",
    "stroke-width",
    "fill-opacity",
    "stroke-opacity",
    "opacity",
    "font-size",
    "font-weight",
    "font-style",
    "text-anchor",
];

struct Gradient {
    linear: Option<[f32; 4]>,
    radial: [f32; 3],
    inverse: Matrix,
    stops: Vec<(f32, Rgba)>,
}

impl Gradient {
    fn color(&self, x: f32, y: f32) -> Rgba {
        let (x, y) = self.inverse.apply(x, y);
        let t = match self.linear {
            Some([x1, y1, x2, y2]) => {
                let (dx, dy) = (x2 - x1, y2 - y1);
                ((x - x1) * dx + (y - y1) * dy) / (dx * dx + dy * dy).max(1e-9)
            }
            None => {
                let [cx, cy, r] = self.radial;
                ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() / r.max(1e-6)
            }
        };
        let after = self.stops.iter().position(|s| s.0 >= t);
        match after {
            Some(0) => self.stops[0].1,
            Some(i) => {
                let (a, b) = (self.stops[i - 1], self.stops[i]);
                let part = (t - a.0) / (b.0 - a.0).max(1e-6);
                let (p, q) = (a.1.parts(), b.1.parts());
                let mix = |i: usize| (f32::from(p[i]) * (1.0 - part) + f32::from(q[i]) * part) as u8;
                Rgba::new(mix(0), mix(1), mix(2), mix(3))
            }
            None => self.stops.last().map_or(Rgba::CLEAR, |s| s.1),
        }
    }
}

impl<'a> Renderer<'a, '_> {
    fn look(&self, id: NodeId, element: &Element, outer: &Look) -> Look {
        let mut look = Look {
            opacity: outer.opacity,
            ..outer.clone()
        };
        for name in PRESENTATION {
            if let Some(value) = element.get(name) {
                declared(&mut look, name, value);
            }
        }
        let state = ElementState::default();
        for rule in self.sheets.iter().flat_map(|s| &s.rules) {
            let hit = |s: &Selector| matches(self.document, id, s, &state);
            if rule.selectors.iter().any(hit) {
                for (name, value) in rule.vector.iter() {
                    declared(&mut look, name, value);
                }
            }
        }
        for part in element.get("style").unwrap_or("").split(';') {
            if let Some((name, value)) = part.split_once(':') {
                declared(&mut look, name, value);
            }
        }
        look
    }

    fn gradient(&self, id: &str, matrix: Matrix, bounds: [f32; 4]) -> Option<Gradient> {
        let node = *self.ids.get(id)?;
        let element = self.document.element(node)?;
        let link = |e: &Element| {
            let href = e.get("href").or(e.get("xlink:href"))?;
            self.ids.get(href.trim_start_matches('#')).copied()
        };
        let mut holder = node;
        for _ in 0..4 {
            let has_stops = self
                .document
                .child_elements(holder)
                .any(|c| self.document.is(c, "stop"));
            match (has_stops, self.document.element(holder).and_then(link)) {
                (false, Some(next)) => holder = next,
                _ => break,
            }
        }
        let source = self.document.element(holder)?;
        let get = |name: &str| element.get(name).or(source.get(name));
        let mut stops = Vec::new();
        for stop in self
            .document
            .child_elements(holder)
            .filter(|c| self.document.is(*c, "stop"))
        {
            let e = self.document.element(stop)?;
            let styled = |name: &str| {
                let style = e.get("style").unwrap_or("");
                let found = style
                    .split(';')
                    .filter_map(|p| p.split_once(':'))
                    .find(|(n, _)| n.trim() == name);
                found
                    .map(|(_, v)| v.trim().to_string())
                    .or(e.get(name).map(String::from))
            };
            let color = styled("stop-color")
                .and_then(|c| color_from_text(&c))
                .unwrap_or(Rgba::BLACK);
            let opacity = styled("stop-opacity")
                .and_then(|o| length(Some(&o), 1.0))
                .unwrap_or(1.0);
            let [r, g, b, a] = color.parts();
            let color = Rgba::new(r, g, b, (f32::from(a) * opacity.clamp(0.0, 1.0)) as u8);
            stops.push((length(e.get("offset"), 1.0).unwrap_or(0.0), color));
        }
        if stops.is_empty() {
            return None;
        }
        let absolute = get("gradientunits") == Some("userSpaceOnUse");
        let mut space = matrix;
        if !absolute {
            space = space.then(Matrix([bounds[2], 0.0, 0.0, bounds[3], bounds[0], bounds[1]]));
        }
        if let Some(own) = get("gradienttransform") {
            space = space.then(transform(own));
        }
        let at = |name: &str, default: f32| length(get(name), 1.0).unwrap_or(default);
        let is_linear = element.tag == "lineargradient";
        Some(Gradient {
            linear: is_linear.then(|| {
                [
                    at("x1", 0.0),
                    at("y1", 0.0),
                    at("x2", if absolute { 0.0 } else { 1.0 }),
                    at("y2", 0.0),
                ]
            }),
            radial: [at("cx", 0.5), at("cy", 0.5), at("r", 0.5)],
            inverse: space.inverse()?,
            stops,
        })
    }

    fn fill(&mut self, path: &Path, even_odd: bool, paint: &Paint, opacity: f32, matrix: Matrix, bounds: [f32; 4]) {
        let mask = if even_odd {
            path.rasterize_even_odd()
        } else {
            path.rasterize()
        };
        let Some(mask) = mask else {
            return;
        };
        match paint {
            Paint::None => {}
            Paint::Solid(color) => {
                self.target.draw_mask(&mask, 0, 0, faded(*color, opacity));
            }
            Paint::Server(id) => {
                let Some(gradient) = self.gradient(id, matrix, bounds) else {
                    return;
                };
                for row in 0..mask.height as i32 {
                    for column in 0..mask.width as i32 {
                        let cover = mask.alpha[(row as u32 * mask.width + column as u32) as usize];
                        let (x, y) = (mask.x + column, mask.y + row);
                        if cover == 0 || !self.target.clip().contains(x, y) {
                            continue;
                        }
                        let color = gradient.color(x as f32 + 0.5, y as f32 + 0.5);
                        let below = self.target.as_image().at(x as u32, y as u32).unwrap_or_default();
                        let over = faded(color, opacity).fade(u32::from(cover)).over(below);
                        self.target.set(x, y, over);
                    }
                }
            }
        }
    }

    fn shape(&self, element: &Element, matrix: Matrix) -> Option<Path> {
        let mut pen = Pen {
            path: Path::default(),
            matrix,
            at: (0.0, 0.0),
            start: (0.0, 0.0),
        };
        let at = |name: &str| length(element.get(name), 100.0).unwrap_or(0.0);
        match element.tag.as_str() {
            "path" => {
                pen.data(element.get("d")?);
            }
            "rect" => {
                let (x, y, w, h) = (at("x"), at("y"), at("width"), at("height"));
                let rx = length(element.get("rx").or(element.get("ry")), w)
                    .unwrap_or(0.0)
                    .min(w / 2.0);
                let ry = length(element.get("ry").or(element.get("rx")), h)
                    .unwrap_or(0.0)
                    .min(h / 2.0);
                if w <= 0.0 || h <= 0.0 {
                    return None;
                }
                pen.move_to(x + rx, y);
                pen.line_to(x + w - rx, y);
                if rx > 0.0 {
                    pen.arc_to((rx, ry), 0.0, false, true, (x + w, y + ry));
                }
                pen.line_to(x + w, y + h - ry);
                if rx > 0.0 {
                    pen.arc_to((rx, ry), 0.0, false, true, (x + w - rx, y + h));
                }
                pen.line_to(x + rx, y + h);
                if rx > 0.0 {
                    pen.arc_to((rx, ry), 0.0, false, true, (x, y + h - ry));
                }
                pen.line_to(x, y + ry);
                if rx > 0.0 {
                    pen.arc_to((rx, ry), 0.0, false, true, (x + rx, y));
                }
                pen.close();
            }
            "circle" | "ellipse" => {
                let (cx, cy, r) = (at("cx"), at("cy"), at("r"));
                let (rx, ry) = if element.tag == "circle" {
                    (r, r)
                } else {
                    (at("rx"), at("ry"))
                };
                if rx <= 0.0 || ry <= 0.0 {
                    return None;
                }
                pen.move_to(cx - rx, cy);
                pen.arc_to((rx, ry), 0.0, false, true, (cx + rx, cy));
                pen.arc_to((rx, ry), 0.0, false, true, (cx - rx, cy));
                pen.close();
            }
            "line" => {
                pen.move_to(at("x1"), at("y1"));
                pen.line_to(at("x2"), at("y2"));
            }
            "polyline" | "polygon" => {
                let points = numbers(element.get("points")?);
                for (i, p) in points.as_chunks::<2>().0.iter().enumerate() {
                    match i {
                        0 => pen.move_to(p[0], p[1]),
                        _ => pen.line_to(p[0], p[1]),
                    }
                }
                if element.tag == "polygon" {
                    pen.close();
                }
            }
            _ => return None,
        }
        Some(pen.path)
    }

    fn text(&mut self, id: NodeId, element: &Element, look: &Look, matrix: Matrix) {
        let first = |name: &str| numbers(element.get(name).unwrap_or("")).first().copied();
        let mut runs = Vec::new();
        let (x, y) = (first("x").unwrap_or(0.0), first("y").unwrap_or(0.0));
        let mut direct = String::new();
        for child in self.document.children(id) {
            if let Some(text) = self.document.text(child) {
                direct.push_str(text);
            } else if let Some(span) = self.document.element(child).filter(|e| e.tag == "tspan") {
                let own = |name: &str| numbers(span.get(name).unwrap_or("")).first().copied();
                let look = self.look(child, span, look);
                let text = self.document.text_content(child);
                match (own("x"), own("y")) {
                    (None, None) => direct.push_str(&text),
                    (sx, sy) => runs.push((sx.unwrap_or(x), sy.unwrap_or(y), text, look)),
                }
            }
        }
        runs.push((x, y, direct, look.clone()));
        for (x, y, text, look) in runs {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let Paint::Solid(color) = look.fill else {
                continue;
            };
            let size = look.font_size * matrix.scale();
            if text.is_empty() || !(1.0..=500.0).contains(&size) {
                continue;
            }
            let style = FontStyle {
                bold: look.bold,
                italic: look.italic,
                mono: false,
            };
            let width = self.fonts.width(style, size, 0.0, &text);
            let (px, py) = matrix.apply(x, y);
            let run = TextRun {
                x: px - width * look.anchor,
                baseline: py,
                width,
                size,
                spacing: 0.0,
                style,
                color: faded(color, look.fill_opacity * look.opacity),
                text,
            };
            self.fonts.draw(&mut self.target, &run, 0, 0, 255);
        }
    }

    fn node(&mut self, id: NodeId, outer: &Look, matrix: Matrix, depth: usize) {
        self.nodes += 1;
        if depth > MAX_DEPTH || self.nodes > MAX_NODES {
            return;
        }
        let document = self.document;
        let Some(element) = document.element(id) else {
            return;
        };
        let hidden = |e: &Element| {
            e.get("display") == Some("none")
                || e.get("visibility") == Some("hidden")
                || e.get("style")
                    .is_some_and(|s| s.replace(' ', "").contains("display:none"))
        };
        if hidden(element) {
            return;
        }
        let look = self.look(id, element, outer);
        let matrix = element.get("transform").map_or(matrix, |t| matrix.then(transform(t)));
        match element.tag.as_str() {
            "g" | "a" | "switch" => {
                for child in document.child_elements(id) {
                    self.node(child, &look, matrix, depth + 1);
                }
            }
            "svg" => {
                let at = |name: &str| length(element.get(name), 100.0).unwrap_or(0.0);
                let moved = matrix.then(Matrix([1.0, 0.0, 0.0, 1.0, at("x"), at("y")]));
                let fitted = match (view_box(element), at("width") > 0.0 && at("height") > 0.0) {
                    (Some(view), true) => moved.then(fit(view, at("width"), at("height"))),
                    _ => moved,
                };
                for child in document.child_elements(id) {
                    self.node(child, &look, fitted, depth + 1);
                }
            }
            "use" => {
                let href = element.get("href").or(element.get("xlink:href")).unwrap_or("");
                let Some(target) = self.ids.get(href.trim_start_matches('#')).copied() else {
                    return;
                };
                let at = |name: &str| length(element.get(name), 100.0).unwrap_or(0.0);
                let mut moved = matrix.then(Matrix([1.0, 0.0, 0.0, 1.0, at("x"), at("y")]));
                let Some(symbol) = document.element(target) else {
                    return;
                };
                if symbol.tag != "symbol" {
                    return self.node(target, &look, moved, depth + 1);
                }
                if let Some(view) = view_box(symbol) {
                    let width = length(element.get("width"), view[2]).unwrap_or(view[2]);
                    let height = length(element.get("height"), view[3]).unwrap_or(view[3]);
                    moved = moved.then(fit(view, width, height));
                }
                for child in document.child_elements(target) {
                    self.node(child, &look, moved, depth + 1);
                }
            }
            "text" => self.text(id, element, &look, matrix),
            _ => {
                let Some(path) = self.shape(element, matrix) else {
                    return;
                };
                let bounds = match (&look.fill, &look.stroke) {
                    (Paint::Server(_), _) | (_, Paint::Server(_)) => {
                        let local = self.shape(element, Matrix::IDENTITY).and_then(|p| p.rasterize());
                        local.map_or([0.0, 0.0, 1.0, 1.0], |m| {
                            [m.x as f32, m.y as f32, m.width as f32, m.height as f32]
                        })
                    }
                    _ => [0.0; 4],
                };
                if element.tag != "line" {
                    self.fill(
                        &path,
                        look.even_odd,
                        &look.fill,
                        look.fill_opacity * look.opacity,
                        matrix,
                        bounds,
                    );
                }
                if !matches!(look.stroke, Paint::None) && look.stroke_width > 0.0 {
                    let width = (look.stroke_width * matrix.scale()).max(0.3);
                    let stroke = path.stroke(width);
                    self.fill(
                        &stroke,
                        false,
                        &look.stroke,
                        look.stroke_opacity * look.opacity,
                        matrix,
                        bounds,
                    );
                }
            }
        }
    }
}

fn fit(view: [f32; 4], width: f32, height: f32) -> Matrix {
    let scale = (width / view[2]).min(height / view[3]);
    let dx = (width - view[2] * scale) / 2.0 - view[0] * scale;
    let dy = (height - view[3] * scale) / 2.0 - view[1] * scale;
    Matrix([scale, 0.0, 0.0, scale, dx, dy])
}

pub fn render(
    document: &Document,
    root: NodeId,
    (width, height): (u32, u32),
    color: Rgba,
    fill: Option<Rgba>,
    fonts: &Fonts,
) -> Option<hximage::Bitmap> {
    let (width, height) = (width.min(MAX_EDGE), height.min(MAX_EDGE));
    let element = document.element(root)?;
    let mut pixels = vec![0u32; width as usize * height as usize];
    let target = ImageMut::new(&mut pixels, width, height, width as usize).ok()?;
    let mut sheets = Vec::new();
    let mut ids = HashMap::new();
    for node in document.descendants(document.tree_root(root)) {
        if document.is(node, "style") && document.contains(root, node) {
            sheets.push(parse_stylesheet(&document.text_content(node), &|_| None));
        }
        if let Some(id) = document.attribute(node, "id") {
            ids.entry(id).or_insert(node);
        }
    }
    let mut renderer = Renderer {
        document,
        sheets,
        ids,
        target,
        fonts,
        nodes: 0,
    };
    let base = Look {
        fill: Paint::Solid(fill.unwrap_or(Rgba::BLACK)),
        stroke: Paint::None,
        stroke_width: 1.0,
        fill_opacity: 1.0,
        stroke_opacity: 1.0,
        opacity: 1.0,
        color,
        font_size: 16.0,
        bold: false,
        italic: false,
        anchor: 0.0,
        even_odd: false,
    };
    let look = renderer.look(root, element, &base);
    let view = view_box(element).or_else(|| {
        let (w, h) = natural_size(element);
        Some([0.0, 0.0, w?, h?])
    });
    let matrix = view.map_or(Matrix::IDENTITY, |v| fit(v, width as f32, height as f32));
    for child in document.child_elements(root) {
        renderer.node(child, &look, matrix, 0);
    }
    Some(hximage::Bitmap { width, height, pixels })
}
