use std::rc::Rc;

use hxdraw::{Cap, Color, ImageMut, Join, Nib, Path, Rect};
use hxweb_scene::{Matrix, TextRun};

use crate::atom::{QuickMap, QuickSet};
use crate::blur::blurred;
use crate::css::{
    Cascade, Display, Drawing, ElementState, Ink, LineEnd, LineJoin, Matcher, Medium, Rgba, Scopes, Sheet, Style,
    StyleStore, Visibility, color_from_text, parse_stylesheet, transform_matrix,
};
use crate::dom::{Document, Element, NodeId};
use crate::easel::{Mode, blended};
use crate::fonts::Fonts;
use crate::layout::{Styles, font_style};
use crate::motion::Shown;

const MAX_DEPTH: usize = 40;
const MAX_NODES: usize = 60_000;
const MAX_EDGE: u32 = 1 << 14;
const MAX_PIXELS: u64 = 1 << 24;
const BLUR_REACH: f32 = 3.0;

pub fn is_drawable(width: u32, height: u32) -> bool {
    let edges = 1..=MAX_EDGE;
    edges.contains(&width) && edges.contains(&height) && u64::from(width) * u64::from(height) <= MAX_PIXELS
}
const ARC_STEP: f32 = std::f32::consts::FRAC_PI_2;

pub type Clones = QuickMap<NodeId, Styles>;

#[derive(Default)]
pub struct Looks {
    pub missing: QuickSet<Rc<str>>,
    pub styles: Styles,
    pub clones: Clones,
}

fn scale_of(matrix: Matrix) -> f32 {
    let [a, b, c, d, ..] = matrix.0;
    (a * d - b * c).abs().sqrt()
}

struct Renderer<'a, 'p> {
    document: &'a Document,
    styles: &'a Styles,
    clones: &'a Clones,
    ids: QuickMap<&'a str, NodeId>,
    target: ImageMut<'p>,
    fonts: &'a Fonts,
    view: (f32, f32),
    nodes: usize,
    blend: Mode,
    blur: f32,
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

pub struct Pen {
    pub path: Path,
    matrix: Matrix,
    at: (f32, f32),
    start: (f32, f32),
}

impl Pen {
    pub fn new(matrix: Matrix) -> Self {
        Self {
            path: Path::default(),
            matrix,
            at: (0.0, 0.0),
            start: (0.0, 0.0),
        }
    }

    pub fn aim(&mut self, matrix: Matrix) {
        let back = matrix.inverse();
        let moved = |(x, y): (f32, f32)| {
            let (x, y) = self.matrix.apply(x, y);
            back.map_or((x, y), |b| b.apply(x, y))
        };
        (self.at, self.start) = (moved(self.at), moved(self.start));
        self.matrix = matrix;
    }

    pub fn arc(&mut self, centre: (f32, f32), radii: (f32, f32), turn: f32, (from, to): (f32, f32)) {
        let (sin, cos) = turn.sin_cos();
        let on = |angle: f32| {
            let (x, y) = (radii.0 * angle.cos(), radii.1 * angle.sin());
            (centre.0 + x * cos - y * sin, centre.1 + x * sin + y * cos)
        };
        let (first, last) = (on(from), on(to));
        match self.path.is_started() {
            true => self.line_to(first.0, first.1),
            false => self.move_to(first.0, first.1),
        }
        let sweep = to - from;
        let steps = (sweep.abs() / ARC_STEP).ceil().clamp(1.0, 8.0);
        for i in 1..=steps as usize {
            let end = if i as f32 == steps {
                last
            } else {
                on(from + sweep * i as f32 / steps)
            };
            self.arc_to(radii, turn.to_degrees(), false, sweep > 0.0, end);
        }
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        let p = self.matrix.apply(x, y);
        self.path.move_to(p.0, p.1);
        (self.at, self.start) = ((x, y), (x, y));
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        let p = self.matrix.apply(x, y);
        self.path.line_to(p.0, p.1);
        self.at = (x, y);
    }

    pub fn cubic_to(&mut self, a: (f32, f32), b: (f32, f32), end: (f32, f32)) {
        let (p, q, r) = (
            self.matrix.apply(a.0, a.1),
            self.matrix.apply(b.0, b.1),
            self.matrix.apply(end.0, end.1),
        );
        self.path.cubic_to(p.0, p.1, q.0, q.1, r.0, r.1);
        self.at = end;
    }

    pub fn quad_to(&mut self, c: (f32, f32), end: (f32, f32)) {
        let (p, r) = (self.matrix.apply(c.0, c.1), self.matrix.apply(end.0, end.1));
        self.path.quad_to(p.0, p.1, r.0, r.1);
        self.at = end;
    }

    pub fn close(&mut self) {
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

    pub fn data(&mut self, text: &str) -> Option<()> {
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
                'Z' => {
                    self.close();
                    command = ' ';
                }
                _ => return None,
            }
            before = kind;
        }
    }
}

fn faded(color: Rgba, opacity: f32) -> Color {
    let [r, g, b, a] = color.parts();
    Color::rgba(r, g, b, (f32::from(a) * opacity.clamp(0.0, 1.0)) as u8)
}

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
    fn style(&self, id: NodeId) -> Option<&'a Rc<Style>> {
        self.styles.get(&id)
    }

    fn gradient(&self, id: &str, matrix: Matrix, bounds: [f32; 4]) -> Option<Gradient> {
        let node = self.ids.get(id).copied().or_else(|| self.document.by_id(id))?;
        let element = self.document.element(node)?;
        let link = |e: &Element| {
            let href = e.get("href").or(e.get("xlink:href"))?;
            let id = href.trim_start_matches('#');
            self.ids.get(id).copied().or_else(|| self.document.by_id(id))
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
            let (color, opacity) = match self.style(stop) {
                Some(style) => (ink(&style.drawing.stop, style), style.drawing.stop_opacity),
                None => (e.get("stop-color").and_then(color_from_text), 1.0),
            };
            let [r, g, b, a] = color.unwrap_or(Rgba::BLACK).parts();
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

    fn fill(&mut self, path: &Path, even_odd: bool, tint: &Tint, matrix: Matrix, bounds: [f32; 4]) {
        let spill = (self.blur * scale_of(matrix) * BLUR_REACH).ceil().min(MAX_EDGE as f32) as u32;
        let shown = self.target.clip();
        let window = Rect::new(
            shown.x - spill as i32,
            shown.y - spill as i32,
            shown.width + 2 * spill,
            shown.height + 2 * spill,
        );
        let Some(mut mask) = path.rasterize_within(window, even_odd) else {
            return;
        };
        if self.blur > 0.0 {
            mask = blurred(mask, self.blur * scale_of(matrix));
        }
        let (gradient, solid, opacity) = match tint {
            Tint::Solid(color) if self.blend == Mode::SourceOver => {
                self.target.draw_mask(&mask, 0, 0, *color);
                return;
            }
            Tint::Solid(color) => (None, *color, 1.0),
            Tint::Server(id, opacity) => match self.gradient(id, matrix, bounds) {
                Some(gradient) => (Some(gradient), Color::default(), *opacity),
                None => return,
            },
        };
        for row in 0..mask.height as i32 {
            for column in 0..mask.width as i32 {
                let cover = mask.alpha[(row as u32 * mask.width + column as u32) as usize];
                let (x, y) = (mask.x + column, mask.y + row);
                if cover == 0 || !self.target.clip().contains(x, y) {
                    continue;
                }
                let color = gradient
                    .as_ref()
                    .map_or(solid, |g| faded(g.color(x as f32 + 0.5, y as f32 + 0.5), opacity));
                let below = self.target.as_image().at(x as u32, y as u32).unwrap_or_default();
                let over = blended(self.blend, color.fade(u32::from(cover)), below);
                self.target.set(x, y, over);
            }
        }
    }

    fn stroke(&self, element: &Element, path: &Path, drawing: &Drawing, matrix: Matrix) -> Path {
        let scale = if drawing.keeps_width { 1.0 } else { scale_of(matrix) };
        let spread = match element.get("pathlength").and_then(|l| length(Some(l), 1.0)) {
            Some(length) if length > 0.0 => path.length() / length,
            _ => scale,
        };
        path.outlined(&Nib {
            width: (drawing.width * scale).max(0.3),
            cap: match drawing.cap {
                LineEnd::Butt => Cap::Butt,
                LineEnd::Round => Cap::Round,
                LineEnd::Square => Cap::Square,
            },
            join: match drawing.join {
                LineJoin::Miter => Join::Miter,
                LineJoin::Round => Join::Round,
                LineJoin::Bevel => Join::Bevel,
            },
            dashes: drawing.dashes.iter().map(|d| d * spread).collect(),
            offset: drawing.dash_offset * spread,
        })
    }

    fn shape(&self, element: &Element, matrix: Matrix) -> Option<Path> {
        let mut pen = Pen::new(matrix);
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

    fn text(&mut self, id: NodeId, element: &Element, style: &Rc<Style>, opacity: f32, matrix: Matrix) {
        let first = |name: &str| numbers(element.get(name).unwrap_or("")).first().copied();
        let mut runs = Vec::new();
        let (x, y) = (first("x").unwrap_or(0.0), first("y").unwrap_or(0.0));
        let mut direct = String::new();
        for child in self.document.children(id) {
            if let Some(text) = self.document.text(child) {
                direct.push_str(text);
            } else if let Some(span) = self.document.element(child).filter(|e| e.tag == "tspan") {
                let own = |name: &str| numbers(span.get(name).unwrap_or("")).first().copied();
                let look = self.style(child).unwrap_or(style);
                let text = self.document.text_content(child);
                match (own("x"), own("y")) {
                    (None, None) => direct.push_str(&text),
                    (sx, sy) => runs.push((sx.unwrap_or(x), sy.unwrap_or(y), text, look.clone())),
                }
            }
        }
        runs.push((x, y, direct, style.clone()));
        for (x, y, text, look) in runs {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let Some(color) = ink(&look.drawing.fill, &look) else {
                continue;
            };
            let scale = scale_of(matrix);
            let size = look.font_size * scale;
            if text.is_empty() || !(1.0..=500.0).contains(&size) {
                continue;
            }
            let (face, spacing) = (font_style(&look), look.letter_spacing * scale);
            let width = self.fonts.width(face, size, spacing, &text);
            let (px, py) = matrix.apply(x, y);
            let run = TextRun {
                x: px - width * look.drawing.anchor,
                baseline: py,
                width,
                size,
                spacing,
                style: face,
                color: faded(color, look.drawing.fill_opacity * opacity),
                text,
            };
            self.fonts.draw(&mut self.target, &run);
        }
    }

    fn node(&mut self, id: NodeId, opacity: f32, matrix: Matrix, depth: usize) {
        self.nodes += 1;
        if depth > MAX_DEPTH || self.nodes > MAX_NODES {
            return;
        }
        let document = self.document;
        let (Some(element), Some(style)) = (document.element(id), self.style(id)) else {
            return;
        };
        let opacity = opacity * style.opacity;
        if style.display == Display::None || opacity <= 0.0 {
            return;
        }
        let matrix = match style.transform.is_still() {
            false => matrix.then(transform_matrix(&style.transform, self.view)),
            true => element.get("transform").map_or(matrix, |t| matrix.then(transform(t))),
        };
        let (outer_blend, outer_blur) = (self.blend, self.blur);
        self.blend = blend_of(element).unwrap_or(outer_blend);
        self.blur = self.blur_of(element).unwrap_or(outer_blur);
        self.content(id, element, style, opacity, matrix, depth);
        (self.blend, self.blur) = (outer_blend, outer_blur);
    }

    fn blur_of(&self, element: &Element) -> Option<f32> {
        let name = element.get("filter")?.trim().strip_prefix("url(#")?.strip_suffix(')')?;
        let filter = *self.ids.get(name)?;
        let mut steps = self.document.child_elements(filter);
        let only = self.document.element(steps.next()?)?;
        if steps.next().is_some() || !only.tag.eq_ignore_ascii_case("fegaussianblur") {
            return None;
        }
        numbers(only.get("stddeviation").or_else(|| only.get("stdDeviation"))?)
            .first()
            .copied()
    }

    fn content(
        &mut self,
        id: NodeId,
        element: &Element,
        style: &Rc<Style>,
        opacity: f32,
        matrix: Matrix,
        depth: usize,
    ) {
        let document = self.document;
        match element.tag.as_str() {
            "g" | "a" | "switch" => {
                for child in document.child_elements(id) {
                    self.node(child, opacity, matrix, depth + 1);
                }
            }
            "svg" => {
                let at = |name: &str| length(element.get(name), 100.0).unwrap_or(0.0);
                let moved = matrix.then(Matrix::shift(at("x"), at("y")));
                let fitted = match (view_box(element), at("width") > 0.0 && at("height") > 0.0) {
                    (Some(view), true) => moved.then(fit(view, at("width"), at("height"))),
                    _ => moved,
                };
                for child in document.child_elements(id) {
                    self.node(child, opacity, fitted, depth + 1);
                }
            }
            "use" => {
                let Ok(target) = document.used(id) else {
                    return;
                };
                let at = |name: &str| length(element.get(name), 100.0).unwrap_or(0.0);
                let mut moved = matrix.then(Matrix::shift(at("x"), at("y")));
                let Some(symbol) = document.element(target) else {
                    return;
                };
                let outer = self.styles;
                self.styles = self.clones.get(&id).unwrap_or(outer);
                if symbol.tag != "symbol" && symbol.tag != "svg" {
                    self.node(target, opacity, moved, depth + 1);
                } else {
                    if let Some(view) = view_box(symbol) {
                        let width = length(element.get("width"), self.view.0).unwrap_or(self.view.0);
                        let height = length(element.get("height"), self.view.1).unwrap_or(self.view.1);
                        moved = moved.then(fit(view, width, height));
                    }
                    for child in document.child_elements(target) {
                        self.node(child, opacity, moved, depth + 1);
                    }
                }
                self.styles = outer;
            }
            _ if style.visibility != Visibility::Visible => {}
            "text" => self.text(id, element, style, opacity, matrix),
            _ => {
                let Some(path) = self.shape(element, matrix) else {
                    return;
                };
                let drawing = &style.drawing;
                let tint = |own: &Ink, part: f32| match own {
                    Ink::Server(id) => Some(Tint::Server(id.clone(), part * opacity)),
                    own => ink(own, style).map(|c| Tint::Solid(faded(c, part * opacity))),
                };
                let (fill, stroke) = (
                    tint(&drawing.fill, drawing.fill_opacity),
                    tint(&drawing.stroke, drawing.stroke_opacity),
                );
                let is_server = |t: &Option<Tint>| matches!(t, Some(Tint::Server(..)));
                let bounds = match is_server(&fill) || is_server(&stroke) {
                    true => {
                        let local = self.shape(element, Matrix::IDENTITY).and_then(|p| p.bounds());
                        local.map_or([0.0, 0.0, 1.0, 1.0], |(l, t, r, b)| [l, t, r - l, b - t])
                    }
                    false => [0.0; 4],
                };
                if let Some(fill) = fill.filter(|_| element.tag != "line") {
                    self.fill(&path, drawing.even_odd, &fill, matrix, bounds);
                }
                if let Some(stroke) = stroke.filter(|_| drawing.width > 0.0) {
                    let outline = self.stroke(element, &path, drawing, matrix);
                    self.fill(&outline, false, &stroke, matrix, bounds);
                }
            }
        }
    }
}

fn blend_of(element: &Element) -> Option<Mode> {
    let written = element.get("style")?;
    written.split(';').find_map(|part| {
        let (name, value) = part.split_once(':')?;
        (name.trim() == "mix-blend-mode").then(|| Mode::named(value.trim()))?
    })
}

enum Tint {
    Solid(Color),
    Server(Rc<str>, f32),
}

fn ink(ink: &Ink, style: &Style) -> Option<Rgba> {
    match ink {
        Ink::None | Ink::Server(_) => None,
        Ink::Current => Some(style.color),
        Ink::Solid(color) => Some(*color),
    }
}

fn fit(view: [f32; 4], width: f32, height: f32) -> Matrix {
    let scale = (width / view[2]).min(height / view[3]);
    let dx = (width - view[2] * scale) / 2.0 - view[0] * scale;
    let dy = (height - view[3] * scale) / 2.0 - view[1] * scale;
    Matrix([scale, 0.0, 0.0, scale, dx, dy])
}

pub trait Adjust {
    fn adjust(&mut self, matcher: &Matcher, node: NodeId, parent: &Style, style: Rc<Style>) -> Shown;
}

pub struct Still;

impl Adjust for Still {
    fn adjust(&mut self, _: &Matcher, _: NodeId, _: &Style, style: Rc<Style>) -> Shown {
        Shown {
            heir: style.clone(),
            style,
        }
    }
}

pub struct Dresser<'d, 'a> {
    pub document: &'a Document,
    pub matcher: &'d mut Matcher<'a>,
    pub adjust: &'d mut dyn Adjust,
}

impl Dresser<'_, '_> {
    pub fn dress(&mut self, root: NodeId, style: &Rc<Style>, looks: &mut Looks) {
        self.inside(root, style, looks, None, 0);
    }

    fn inside(&mut self, node: NodeId, style: &Rc<Style>, looks: &mut Looks, clone: Option<NodeId>, depth: usize) {
        let Some(element) = self.document.element(node).filter(|_| depth < MAX_DEPTH) else {
            return;
        };
        self.matcher.enter(element);
        for child in self.document.child_elements(node) {
            self.one(child, style, looks, clone, depth);
        }
        self.matcher.leave(element);
    }

    fn one(&mut self, node: NodeId, parent: &Rc<Style>, looks: &mut Looks, clone: Option<NodeId>, depth: usize) {
        let Some(element) = self.document.element(node) else {
            return;
        };
        self.matcher.open(node);
        let own = self.matcher.style(node, parent);
        let own = match clone {
            Some(_) => Still.adjust(self.matcher, node, parent, own),
            None => self.adjust.adjust(self.matcher, node, parent, own),
        };
        let map = match clone {
            Some(user) => looks.clones.entry(user).or_default(),
            None => &mut looks.styles,
        };
        let is_known = map.insert(node, own.style.clone()).is_some() && clone.is_some();
        let is_shown = own.style.display != Display::None && !is_known;
        if is_shown && element.tag == "use" {
            match self.document.used(node) {
                Ok(target) => self.one(target, &own.heir, looks, Some(clone.unwrap_or(node)), depth + 1),
                Err(Some(address)) => {
                    looks.missing.insert(address.into());
                }
                Err(None) => {}
            }
        } else if is_shown {
            self.inside(node, &own.heir, looks, clone, depth + 1);
        }
        self.matcher.close();
    }
}

pub fn dressed(document: &Document, root: NodeId, fonts: &Fonts) -> Looks {
    let medium = Medium {
        width: 300.0,
        height: 150.0,
        dark: false,
    };
    let mut cascade = Cascade::new(medium);
    for node in document.descendants(root).filter(|n| document.is(*n, "style")) {
        cascade.add(&parse_stylesheet(&document.text_content(node), &|_| None), Sheet::Page);
    }
    let scopes = Rc::new(Scopes {
        document: Rc::new(cascade),
        browser: Rc::new(Cascade::new(medium)),
        shadows: QuickMap::default(),
    });
    let mut store = StyleStore::default();
    let state = ElementState::default();
    store.prepare(&scopes, document, &[], state);
    let mut matcher = Matcher::new(&scopes, document, state, &mut store, fonts);
    let mut looks = Looks::default();
    let own = matcher.style(root, &Rc::new(Style::initial()));
    looks.styles.insert(root, own.clone());
    let mut dresser = Dresser {
        document,
        matcher: &mut matcher,
        adjust: &mut Still,
    };
    dresser.dress(root, &own, &mut looks);
    looks
}

pub fn render(
    document: &Document,
    root: NodeId,
    (width, height): (u32, u32),
    (styles, clones): (&Styles, &Clones),
    fonts: &Fonts,
) -> Option<hxweb_image::Bitmap> {
    if !is_drawable(width, height) {
        return None;
    }
    let element = document.element(root)?;
    let mut pixels = vec![0u32; width as usize * height as usize];
    let target = ImageMut::new(&mut pixels, width, height, width as usize).ok()?;
    let mut ids = QuickMap::default();
    for node in document.descendants(root) {
        if let Some(id) = document.attribute(node, "id") {
            ids.entry(id).or_insert(node);
        }
    }
    let view = view_box(element).or_else(|| {
        let (w, h) = natural_size(element);
        Some([0.0, 0.0, w?, h?])
    });
    let mut renderer = Renderer {
        document,
        styles,
        clones,
        ids,
        target,
        fonts,
        view: view.map_or((width as f32, height as f32), |v| (v[2], v[3])),
        nodes: 0,
        blend: Mode::SourceOver,
        blur: 0.0,
    };
    let matrix = view.map_or(Matrix::IDENTITY, |v| fit(v, width as f32, height as f32));
    for child in document.child_elements(root) {
        renderer.node(child, 1.0, matrix, 0);
    }
    Some(hxweb_image::Bitmap { width, height, pixels })
}
