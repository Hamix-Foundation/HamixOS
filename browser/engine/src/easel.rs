use std::rc::Rc;

use hxdraw::{Cap, Color, ImageMut, Join, Mask, Nib, Path, Rect};
use hxweb_scene::{FontStyle, Matrix, TextRun};

use crate::css::{Context, Rgba, Style, color_from_text, parse_inline};
use crate::fonts::Fonts;
use crate::layout::font_style;
use crate::svg::Pen;

const MAX_SAVED: usize = 512;
const MAX_STOPS: usize = 256;
const MAX_BLUR: f32 = 128.0;
const BLUR_PASSES: usize = 3;
const FULL: u32 = 255;
const TEXT_ROOM: f32 = 4.0;
const LARGEST_TEXT: f32 = 512.0;

pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat {
    Both,
    Across,
    Down,
    Once,
    Clamped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    SourceOver,
    SourceIn,
    SourceOut,
    SourceAtop,
    DestinationOver,
    DestinationIn,
    DestinationOut,
    DestinationAtop,
    Lighter,
    Copy,
    Xor,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    Difference,
    Exclusion,
    SoftLight,
}

impl Mode {
    pub fn named(name: &str) -> Option<Self> {
        MODES.iter().find(|(n, _)| *n == name).map(|(_, mode)| *mode)
    }
}

const MODES: [(&str, Mode); 19] = [
    ("source-over", Mode::SourceOver),
    ("source-in", Mode::SourceIn),
    ("source-out", Mode::SourceOut),
    ("source-atop", Mode::SourceAtop),
    ("destination-over", Mode::DestinationOver),
    ("destination-in", Mode::DestinationIn),
    ("destination-out", Mode::DestinationOut),
    ("destination-atop", Mode::DestinationAtop),
    ("lighter", Mode::Lighter),
    ("copy", Mode::Copy),
    ("xor", Mode::Xor),
    ("multiply", Mode::Multiply),
    ("screen", Mode::Screen),
    ("overlay", Mode::Overlay),
    ("darken", Mode::Darken),
    ("lighten", Mode::Lighten),
    ("difference", Mode::Difference),
    ("exclusion", Mode::Exclusion),
    ("soft-light", Mode::SoftLight),
];

impl Mode {
    const fn reaches_outside(self) -> bool {
        matches!(
            self,
            Self::SourceIn | Self::SourceOut | Self::DestinationIn | Self::DestinationAtop | Self::Copy
        )
    }
}

enum Shade {
    Linear([f32; 4]),
    Radial([f32; 6]),
    Conic([f32; 3]),
}

struct Gradient {
    shade: Shade,
    stops: Vec<(f32, Rgba)>,
}

#[derive(Clone)]
enum Paint {
    Solid(Rgba),
    Gradient(Rc<Gradient>),
    Pattern(Rc<Pixels>, Repeat),
}

struct Shader<'a> {
    source: Source<'a>,
    inverse: Matrix,
    alpha: u32,
}

enum Source<'a> {
    Solid(Color),
    Gradient(&'a Gradient),
    Picture {
        picture: &'a Pixels,
        repeat: Repeat,
        is_smooth: bool,
        area: [f32; 4],
    },
}

#[derive(Clone)]
struct State {
    matrix: Matrix,
    fill: Paint,
    stroke: Paint,
    alpha: f32,
    mode: Mode,
    width: f32,
    cap: Cap,
    join: Join,
    dashes: Vec<f32>,
    dash_offset: f32,
    font: (FontStyle, f32),
    clip: Rect,
    clip_mask: Option<Rc<Vec<u8>>>,
    is_smooth: bool,
    shadow: Rgba,
    blur: f32,
    shift: (f32, f32),
}

pub struct Easel {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
    state: State,
    saved: Vec<State>,
    pen: Pen,
    stashed: Option<Pen>,
    pub is_tainted: bool,
    pub is_changed: bool,
    is_opaque: bool,
}

fn byte(value: f32) -> u32 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u32
}

fn plain(color: Rgba) -> Color {
    let [r, g, b, a] = color.parts();
    Color::rgba(r, g, b, a)
}

fn blend_part(a: u32, b: u32, part: u32) -> u32 {
    const RED_BLUE: u32 = 0x00ff_00ff;
    let red_blue = ((a & RED_BLUE) * (256 - part) + (b & RED_BLUE) * part) >> 8;
    let rest = (a >> 8 & RED_BLUE) * (256 - part) + (b >> 8 & RED_BLUE) * part;
    red_blue & RED_BLUE | rest & !RED_BLUE
}

fn mixed(a: Rgba, b: Rgba, part: f32) -> Rgba {
    let (p, q) = (a.parts(), b.parts());
    let mix = |i: usize| (f32::from(p[i]) * (1.0 - part) + f32::from(q[i]) * part + 0.5) as u8;
    Rgba::new(mix(0), mix(1), mix(2), mix(3))
}

impl Gradient {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split(';');
        let mut words = parts.next()?.split(' ');
        let kind = words.next()?;
        let numbers: Vec<f32> = words
            .map_while(|w| w.parse().ok())
            .filter(|n: &f32| n.is_finite())
            .collect();
        let shade = match kind {
            "linear" => Shade::Linear(numbers.try_into().ok()?),
            "radial" => Shade::Radial(numbers.try_into().ok()?),
            "conic" => Shade::Conic(numbers.try_into().ok()?),
            _ => return None,
        };
        let stop = |part: &str| {
            let (at, color) = part.split_once(' ')?;
            Some((at.parse().ok()?, color_from_text(color)?))
        };
        let mut stops: Vec<(f32, Rgba)> = parts.filter_map(stop).take(MAX_STOPS).collect();
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        Some(Self { shade, stops })
    }

    fn place(&self, x: f32, y: f32) -> Option<f32> {
        match self.shade {
            Shade::Linear([x0, y0, x1, y1]) => {
                let (dx, dy) = (x1 - x0, y1 - y0);
                let length = dx * dx + dy * dy;
                (length > 0.0).then(|| ((x - x0) * dx + (y - y0) * dy) / length)
            }
            Shade::Radial([x0, y0, r0, x1, y1, r1]) => {
                let (dx, dy, dr) = (x1 - x0, y1 - y0, r1 - r0);
                let (px, py) = (x - x0, y - y0);
                let a = dx * dx + dy * dy - dr * dr;
                let b = px * dx + py * dy + r0 * dr;
                let c = px * px + py * py - r0 * r0;
                let fits = |t: &f32| r0 + t * dr >= 0.0;
                if a.abs() < 1e-6 {
                    return Some(c / (2.0 * b)).filter(|t| t.is_finite() && fits(t));
                }
                let root = b * b - a * c;
                let root = (root >= 0.0).then(|| root.sqrt())?;
                let (first, second) = ((b + root) / a, (b - root) / a);
                [first.max(second), first.min(second)].into_iter().find(fits)
            }
            Shade::Conic([angle, cx, cy]) => {
                let turn = ((y - cy).atan2(x - cx) - angle) / std::f32::consts::TAU;
                Some(turn.rem_euclid(1.0))
            }
        }
    }

    fn color(&self, x: f32, y: f32) -> Rgba {
        let (Some(at), Some(first), Some(last)) = (self.place(x, y), self.stops.first(), self.stops.last()) else {
            return Rgba::CLEAR;
        };
        match self.stops.partition_point(|s| s.0 <= at) {
            0 => first.1,
            next if next == self.stops.len() => last.1,
            next => {
                let (a, b) = (self.stops[next - 1], self.stops[next]);
                mixed(a.1, b.1, (at - a.0) / (b.0 - a.0).max(1e-6))
            }
        }
    }
}

impl Pixels {
    fn at(&self, x: i64, y: i64, repeat: Repeat, area: [f32; 4]) -> Color {
        let wrap = |value: i64, size: u32, is_repeated: bool| match is_repeated {
            true => Some(value.rem_euclid(i64::from(size.max(1)))),
            false => (0..i64::from(size)).contains(&value).then_some(value),
        };
        let (x, y) = match repeat {
            Repeat::Clamped => (
                x.clamp(area[0] as i64, (area[2] as i64 - 1).max(area[0] as i64)),
                y.clamp(area[1] as i64, (area[3] as i64 - 1).max(area[1] as i64)),
            ),
            _ => (x, y),
        };
        let across = wrap(x, self.width, matches!(repeat, Repeat::Both | Repeat::Across));
        let down = wrap(y, self.height, matches!(repeat, Repeat::Both | Repeat::Down));
        let found = across.zip(down).and_then(|(x, y)| {
            let index = y as usize * self.width as usize + x as usize;
            self.pixels.get(index)
        });
        Color(found.copied().unwrap_or(0))
    }

    fn inner(&self, x: f32, y: f32, area: [f32; 4]) -> Option<Color> {
        let (left, top) = (x - 0.5, y - 0.5);
        if left < area[0] || top < area[1] || left + 1.0 >= area[2] || top + 1.0 >= area[3] {
            return None;
        }
        let (column, row) = (left as usize, top as usize);
        let start = row * self.width as usize + column;
        let part_x = ((left - column as f32) * 256.0) as u32;
        let part_y = ((top - row as f32) * 256.0) as u32;
        let [a, b] = *self.pixels.get(start..)?.first_chunk()?;
        let above = blend_part(a, b, part_x);
        if part_y == 0 {
            return Some(Color(above));
        }
        let [c, d] = *self.pixels.get(start + self.width as usize..)?.first_chunk()?;
        Some(Color(blend_part(above, blend_part(c, d, part_x), part_y)))
    }

    fn sample(&self, x: f32, y: f32, repeat: Repeat, is_smooth: bool, area: [f32; 4]) -> Color {
        if !is_smooth {
            return self.at(x.floor() as i64, y.floor() as i64, repeat, area);
        }
        if let Some(color) = self.inner(x, y, area) {
            return color;
        }
        let (x, y) = (x - 0.5, y - 0.5);
        let (left, top) = (x.floor(), y.floor());
        let (part_x, part_y) = (((x - left) * 256.0) as u32, ((y - top) * 256.0) as u32);
        let (left, top) = (left as i64, top as i64);
        let pixel = |dx: i64, dy: i64| self.at(left + dx, top + dy, repeat, area);
        if part_x == 0 && part_y == 0 {
            return pixel(0, 0);
        }
        let above = pixel(0, 0).mix(pixel(1, 0), part_x);
        let below = pixel(0, 1).mix(pixel(1, 1), part_x);
        above.mix(below, part_y)
    }
}

impl Shader<'_> {
    fn color(&self, x: i32, y: i32) -> Color {
        let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
        let color = match &self.source {
            Source::Solid(color) => return color.fade(self.alpha),
            Source::Gradient(gradient) => {
                let (x, y) = self.inverse.apply(x, y);
                plain(gradient.color(x, y))
            }
            Source::Picture {
                picture,
                repeat,
                is_smooth,
                area,
            } => {
                let (x, y) = self.inverse.apply(x, y);
                picture.sample(x, y, *repeat, *is_smooth, *area)
            }
        };
        if self.alpha == FULL {
            color
        } else {
            color.fade(self.alpha)
        }
    }
}

fn sum(a: Color, b: Color) -> Color {
    let channel = |shift: u32| (((a.0 >> shift) & FULL) + ((b.0 >> shift) & FULL)).min(FULL) << shift;
    Color(channel(24) | channel(16) | channel(8) | channel(0))
}

fn separable(s: Color, d: Color, mix: impl Fn(f32, f32, f32, f32) -> f32) -> Color {
    let part = |c: Color, shift: u32| ((c.0 >> shift) & FULL) as f32 / 255.0;
    let (sa, da) = (part(s, 24), part(d, 24));
    let alpha = sa + da - sa * da;
    let channel = |shift: u32| {
        let (sc, dc) = (part(s, shift), part(d, shift));
        let value = mix(sc, dc, sa, da) + sc * (1.0 - da) + dc * (1.0 - sa);
        byte(value.min(alpha)) << shift
    };
    Color(byte(alpha) << 24 | channel(16) | channel(8) | channel(0))
}

fn soft_light(source: f32, backdrop: f32) -> f32 {
    if source <= 0.5 {
        return backdrop - (1.0 - 2.0 * source) * backdrop * (1.0 - backdrop);
    }
    let lifted = match backdrop <= 0.25 {
        true => ((16.0 * backdrop - 12.0) * backdrop + 4.0) * backdrop,
        false => backdrop.sqrt(),
    };
    backdrop + (2.0 * source - 1.0) * (lifted - backdrop)
}

pub(crate) fn blended(mode: Mode, s: Color, d: Color) -> Color {
    let (sa, da) = (s.alpha(), d.alpha());
    match mode {
        Mode::SourceOver => s.over(d),
        Mode::SourceIn => s.fade(da),
        Mode::SourceOut => s.fade(FULL - da),
        Mode::SourceAtop => sum(s.fade(da), d.fade(FULL - sa)),
        Mode::DestinationOver => d.over(s),
        Mode::DestinationIn => d.fade(sa),
        Mode::DestinationOut => d.fade(FULL - sa),
        Mode::DestinationAtop => sum(d.fade(sa), s.fade(FULL - da)),
        Mode::Lighter => sum(s, d),
        Mode::Copy => s,
        Mode::Xor => sum(s.fade(FULL - da), d.fade(FULL - sa)),
        Mode::Multiply => separable(s, d, |s, d, _, _| s * d),
        Mode::Screen => separable(s, d, |s, d, sa, da| s * da + d * sa - s * d),
        Mode::Overlay => separable(s, d, |s, d, sa, da| match 2.0 * d <= da {
            true => 2.0 * s * d,
            false => sa * da - 2.0 * (da - d) * (sa - s),
        }),
        Mode::Darken => separable(s, d, |s, d, sa, da| (s * da).min(d * sa)),
        Mode::Lighten => separable(s, d, |s, d, sa, da| (s * da).max(d * sa)),
        Mode::Difference => separable(s, d, |s, d, sa, da| (s * da - d * sa).abs()),
        Mode::SoftLight => separable(s, d, |s, d, sa, da| match sa > 0.0 && da > 0.0 {
            true => sa * da * soft_light(s / sa, d / da),
            false => 0.0,
        }),
        Mode::Exclusion => separable(s, d, |s, d, sa, da| s * da + d * sa - 2.0 * s * d),
    }
}

fn blur_line(source: &[u8], target: &mut [u8], radius: usize) {
    let window = 2 * radius as u32 + 1;
    let at = |i: usize| source.get(i).map_or(0, |v| u32::from(*v));
    let mut total: u32 = (0..radius).map(at).sum();
    for (index, out) in target.iter_mut().enumerate() {
        total += at(index + radius);
        *out = (total / window) as u8;
        total -= index.checked_sub(radius).map_or(0, at);
    }
}

fn blurred(mask: &Mask, blur: f32) -> Mask {
    let radius = (blur * 0.5).round() as usize;
    let margin = (radius * BLUR_PASSES) as u32;
    let (width, height) = (mask.width + 2 * margin, mask.height + 2 * margin);
    let mut alpha = vec![0; width as usize * height as usize];
    for (row, line) in mask.alpha.chunks_exact(mask.width as usize).enumerate() {
        let start = (row + margin as usize) * width as usize + margin as usize;
        alpha[start..start + line.len()].copy_from_slice(line);
    }
    let mut line = vec![0; width.max(height) as usize];
    let mut column = vec![0; height as usize];
    for _ in 0..if radius == 0 { 0 } else { BLUR_PASSES } {
        for row in alpha.chunks_exact_mut(width as usize) {
            blur_line(row, &mut line[..width as usize], radius);
            row.copy_from_slice(&line[..width as usize]);
        }
        for x in 0..width as usize {
            let cells = alpha.iter().skip(x).step_by(width as usize);
            column.iter_mut().zip(cells).for_each(|(c, a)| *c = *a);
            blur_line(&column, &mut line[..height as usize], radius);
            let cells = alpha.iter_mut().skip(x).step_by(width as usize);
            cells.zip(&line).for_each(|(a, l)| *a = *l);
        }
    }
    Mask {
        x: mask.x - margin as i32,
        y: mask.y - margin as i32,
        width,
        height,
        alpha,
    }
}

fn whole_rect(mask: &Mask) -> Option<Rect> {
    let filled = |x: u32, y: u32| mask.alpha.get((y * mask.width + x) as usize) == Some(&255);
    let width = (0..mask.width).take_while(|x| filled(*x, 0)).count() as u32;
    let height = (0..mask.height).take_while(|y| filled(0, *y)).count() as u32;
    let is_exact = mask.alpha.iter().enumerate().all(|(index, alpha)| {
        let (x, y) = (index as u32 % mask.width, index as u32 / mask.width);
        *alpha == if x < width && y < height { 255 } else { 0 }
    });
    is_exact.then(|| Rect::new(mask.x, mask.y, width, height))
}

impl State {
    fn new(width: u32, height: u32) -> Self {
        Self {
            matrix: Matrix::IDENTITY,
            fill: Paint::Solid(Rgba::BLACK),
            stroke: Paint::Solid(Rgba::BLACK),
            alpha: 1.0,
            mode: Mode::SourceOver,
            width: 1.0,
            cap: Cap::Butt,
            join: Join::Miter,
            dashes: Vec::new(),
            dash_offset: 0.0,
            font: (font_style(&Style::initial()), 10.0),
            clip: Rect::sized(width, height),
            clip_mask: None,
            is_smooth: true,
            shadow: Rgba::CLEAR,
            blur: 0.0,
            shift: (0.0, 0.0),
        }
    }

    fn scale(&self) -> f32 {
        let [a, b, c, d, ..] = self.matrix.0;
        (a * d - b * c).abs().sqrt()
    }
}

impl Easel {
    pub fn new(width: u32, height: u32, is_opaque: bool) -> Self {
        let blank = if is_opaque { Color::BLACK } else { Color::TRANSPARENT };
        Self {
            width,
            height,
            pixels: vec![blank.0; width as usize * height as usize],
            state: State::new(width, height),
            saved: Vec::new(),
            pen: Pen::new(Matrix::IDENTITY),
            stashed: None,
            is_tainted: false,
            is_changed: true,
            is_opaque,
        }
    }

    pub const fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub const fn is_opaque(&self) -> bool {
        self.is_opaque
    }

    pub const fn pixel_count(&self) -> usize {
        self.width as usize * self.height as usize
    }

    pub fn show(&mut self) -> Option<Pixels> {
        self.is_changed = false;
        (self.pixel_count() > 0).then(|| self.snapshot())
    }

    pub fn lend(&mut self) -> Pixels {
        Pixels {
            width: self.width,
            height: self.height,
            pixels: std::mem::take(&mut self.pixels),
        }
    }

    pub fn take_back(&mut self, lent: Pixels) {
        self.pixels = lent.pixels;
    }

    pub fn snapshot(&self) -> Pixels {
        Pixels {
            width: self.width,
            height: self.height,
            pixels: self.pixels.clone(),
        }
    }

    pub fn set_ink(&mut self, is_stroke: bool, text: &str) -> Option<String> {
        let color = color_from_text(text)?;
        self.set_paint(is_stroke, Paint::Solid(color));
        let [r, g, b, a] = color.parts();
        Some(match a {
            255 => format!("#{r:02x}{g:02x}{b:02x}"),
            _ => format!("rgba({r}, {g}, {b}, {})", (f32::from(a) / 2.55).round() / 100.0),
        })
    }

    pub fn set_gradient(&mut self, is_stroke: bool, text: &str) {
        if let Some(gradient) = Gradient::parse(text) {
            self.set_paint(is_stroke, Paint::Gradient(Rc::new(gradient)));
        }
    }

    pub fn set_pattern(&mut self, is_stroke: bool, picture: Rc<Pixels>, repeat: Repeat) {
        self.set_paint(is_stroke, Paint::Pattern(picture, repeat));
    }

    fn set_paint(&mut self, is_stroke: bool, paint: Paint) {
        match is_stroke {
            true => self.state.stroke = paint,
            false => self.state.fill = paint,
        }
    }

    pub fn set_mode(&mut self, name: &str) -> bool {
        let known = MODES.iter().find(|(known, _)| *known == name);
        if let Some((_, mode)) = known {
            self.state.mode = *mode;
        }
        known.is_some()
    }

    pub fn set_ends(&mut self, name: &str) {
        match name {
            "butt" => self.state.cap = Cap::Butt,
            "round-cap" => self.state.cap = Cap::Round,
            "square" => self.state.cap = Cap::Square,
            "miter" => self.state.join = Join::Miter,
            "round-join" => self.state.join = Join::Round,
            "bevel" => self.state.join = Join::Bevel,
            _ => {}
        }
    }

    pub fn set_font(&mut self, text: &str, fonts: &Fonts) -> Option<String> {
        let parent = Style {
            font_size: 10.0,
            ..Style::initial()
        };
        let mut style = parent.clone();
        let declarations = parse_inline(&format!("font: {text}"));
        if declarations.is_empty() {
            return None;
        }
        let context = Context {
            font_size: parent.font_size,
            ..Context::plain((self.width as f32, self.height as f32), false)
        };
        declarations.iter().for_each(|d| d.apply(&mut style, &parent, &context));
        style.face = fonts.choose(&style);
        self.state.font = (font_style(&style), style.font_size.clamp(0.0, LARGEST_TEXT));
        Some(text.trim().into())
    }

    pub fn set_shadow(&mut self, color: &str, numbers: &[f32]) {
        self.state.shadow = color_from_text(color).unwrap_or(Rgba::CLEAR);
        if let [blur, x, y] = *numbers {
            (self.state.blur, self.state.shift) = (blur.clamp(0.0, MAX_BLUR), (x, y));
        }
    }

    fn set_matrix(&mut self, matrix: Matrix) {
        if matrix.0.iter().all(|n| n.is_finite()) {
            self.state.matrix = matrix;
            self.pen.aim(matrix);
        }
    }

    pub fn measure(&self, text: &str, fonts: &Fonts) -> [f32; 3] {
        let (style, size) = self.state.font;
        let (ascent, descent) = fonts.metrics(style, size);
        [fonts.width(style, size, 0.0, text), ascent, descent.abs()]
    }

    fn shader<'a>(&self, paint: &'a Paint) -> Option<Shader<'a>> {
        let inverse = self.state.matrix.inverse()?;
        let source = match paint {
            Paint::Solid(color) => Source::Solid(plain(*color)),
            Paint::Gradient(gradient) => Source::Gradient(gradient),
            Paint::Pattern(picture, repeat) => Source::Picture {
                picture,
                repeat: *repeat,
                is_smooth: self.state.is_smooth,
                area: [0.0, 0.0, picture.width as f32, picture.height as f32],
            },
        };
        Some(Shader {
            source,
            inverse,
            alpha: byte(self.state.alpha),
        })
    }

    fn has_shadow(&self) -> bool {
        let state = &self.state;
        !state.shadow.is_clear() && (state.blur > 0.0 || state.shift != (0.0, 0.0))
    }

    fn cover(&mut self, mask: &Mask, shader: &Shader) {
        if self.has_shadow() {
            let mut shadow = blurred(mask, self.state.blur);
            shadow.x += self.state.shift.0 as i32;
            shadow.y += self.state.shift.1 as i32;
            let shade = Shader {
                source: Source::Solid(plain(self.state.shadow)),
                inverse: Matrix::IDENTITY,
                alpha: shader.alpha,
            };
            self.composite(&shadow, &shade);
        }
        self.composite(mask, shader);
    }

    fn composite(&mut self, mask: &Mask, shader: &Shader) {
        self.is_changed = true;
        let (clip, mode) = (self.state.clip, self.state.mode);
        if let (Source::Solid(color), None, Mode::SourceOver) = (&shader.source, &self.state.clip_mask, mode) {
            let color = color.fade(shader.alpha);
            if let Some(mut target) = self.target() {
                target.set_clip(clip);
                target.draw_mask(mask, 0, 0, color);
            }
            return;
        }
        let own = Rect::new(mask.x, mask.y, mask.width, mask.height);
        let area = if mode.reaches_outside() {
            clip
        } else {
            own.intersect(&clip)
        };
        let clip_mask = self.state.clip_mask.clone();
        if clip_mask.is_none() && mode == Mode::SourceOver {
            return self.lay(mask, shader, area);
        }
        for y in area.y..area.y + area.height as i32 {
            for x in area.x..area.x + area.width as i32 {
                let index = y as usize * self.width as usize + x as usize;
                let limit = clip_mask.as_ref().map_or(FULL, |m| u32::from(m[index]));
                let cover = match own.contains(x, y) {
                    true => {
                        let row = (y - mask.y) as usize * mask.width as usize;
                        u32::from(mask.alpha[row + (x - mask.x) as usize])
                    }
                    false => 0,
                };
                if limit == 0 || cover == 0 && !mode.reaches_outside() {
                    continue;
                }
                let below = Color(self.pixels[index]);
                let color = if cover == 0 {
                    Color::TRANSPARENT
                } else {
                    shader.color(x, y)
                };
                self.pixels[index] = match mode {
                    Mode::SourceOver => color.fade(cover * limit / FULL).over(below).0,
                    _ if limit == FULL => blended(mode, color.fade(cover), below).0,
                    _ => {
                        let result = blended(mode, color.fade(cover), below);
                        sum(result.fade(limit), below.fade(FULL - limit)).0
                    }
                };
            }
        }
    }

    fn lay(&mut self, mask: &Mask, shader: &Shader, area: Rect) {
        let width = area.width as usize;
        for y in area.y..area.y + area.height as i32 {
            let start = y as usize * self.width as usize + area.x as usize;
            let from = (y - mask.y) as usize * mask.width as usize + (area.x - mask.x) as usize;
            let covers = &mask.alpha[from..from + width];
            for ((pixel, cover), x) in self.pixels[start..start + width].iter_mut().zip(covers).zip(area.x..) {
                *pixel = match u32::from(*cover) {
                    0 => continue,
                    FULL => shader.color(x, y),
                    cover => shader.color(x, y).fade(cover),
                }
                .over(Color(*pixel))
                .0;
            }
        }
    }

    fn target(&mut self) -> Option<ImageMut<'_>> {
        ImageMut::new(&mut self.pixels, self.width, self.height, self.width as usize).ok()
    }

    fn mask_of(&self, path: &Path, is_even_odd: bool) -> Option<Mask> {
        let margin = match self.has_shadow() {
            true => self.state.blur + self.state.shift.0.abs().max(self.state.shift.1.abs()),
            false => 0.0,
        };
        let margin = margin.min(self.width.max(self.height) as f32).ceil() as u32 + 1;
        let window = Rect::new(
            -(margin as i32),
            -(margin as i32),
            self.width + 2 * margin,
            self.height + 2 * margin,
        );
        path.rasterize_within(window, is_even_odd)
    }

    fn quad(&self, [x, y, width, height]: [f32; 4]) -> Path {
        let mut pen = Pen::new(self.state.matrix);
        pen.move_to(x, y);
        pen.line_to(x + width, y);
        pen.line_to(x + width, y + height);
        pen.line_to(x, y + height);
        pen.close();
        pen.path
    }

    fn whole_pixels(&self, [x, y, width, height]: [f32; 4]) -> Option<Rect> {
        let [a, b, c, d, ..] = self.state.matrix.0;
        let (left, top) = self.state.matrix.apply(x, y);
        let (right, bottom) = self.state.matrix.apply(x + width, y + height);
        let is_whole = [left, top, right, bottom].iter().all(|n| n.fract() == 0.0);
        let limit = |value: f32, most: u32| value.clamp(0.0, most as f32) as i32;
        (is_whole && a > 0.0 && d > 0.0 && b == 0.0 && c == 0.0 && right > left && bottom > top).then(|| {
            let (left, top) = (limit(left, self.width), limit(top, self.height));
            let (right, bottom) = (limit(right, self.width), limit(bottom, self.height));
            Rect::new(left, top, (right - left) as u32, (bottom - top) as u32)
        })
    }

    fn fill_quad(&mut self, area: [f32; 4]) {
        let is_plain = self.state.clip_mask.is_none() && self.state.mode == Mode::SourceOver && !self.has_shadow();
        if let (true, Paint::Solid(color), Some(rect)) = (is_plain, &self.state.fill, self.whole_pixels(area)) {
            let (color, clip) = (plain(*color).fade(byte(self.state.alpha)), self.state.clip);
            self.is_changed = true;
            if let Some(mut target) = self.target() {
                target.fill(rect.intersect(&clip), color);
            }
            return;
        }
        let path = self.quad(area);
        self.fill_path(&path, false, false);
    }

    fn clear_quad(&mut self, area: [f32; 4]) {
        let blank = if self.is_opaque {
            Color::BLACK
        } else {
            Color::TRANSPARENT
        };
        self.is_changed = true;
        let clip = self.state.clip;
        if let (None, Some(rect)) = (&self.state.clip_mask, self.whole_pixels(area)) {
            let rect = rect.intersect(&clip);
            for y in rect.y..rect.y + rect.height as i32 {
                let start = y as usize * self.width as usize + rect.x as usize;
                self.pixels[start..start + rect.width as usize].fill(blank.0);
            }
            return;
        }
        let Some(mask) = self.quad(area).rasterize_within(clip, false) else {
            return;
        };
        let shader = Shader {
            source: Source::Solid(Color::BLACK),
            inverse: Matrix::IDENTITY,
            alpha: FULL,
        };
        let mode = std::mem::replace(&mut self.state.mode, Mode::DestinationOut);
        self.composite(&mask, &shader);
        self.state.mode = mode;
    }

    fn fill_path(&mut self, path: &Path, is_even_odd: bool, is_stroke: bool) {
        let paint = if is_stroke {
            &self.state.stroke
        } else {
            &self.state.fill
        };
        let paint = paint.clone();
        if let (Some(mask), Some(shader)) = (self.mask_of(path, is_even_odd), self.shader(&paint)) {
            self.cover(&mask, &shader);
        }
    }

    fn stroke_path(&mut self, path: &Path) {
        let scale = self.state.scale();
        let outline = path.outlined(&Nib {
            width: self.state.width * scale,
            cap: self.state.cap,
            join: self.state.join,
            dashes: self.state.dashes.iter().map(|d| d * scale).collect(),
            offset: self.state.dash_offset * scale,
        });
        self.fill_path(&outline, false, true);
    }

    fn clip_path(&mut self, is_even_odd: bool) {
        let clip = self.state.clip;
        let Some(mask) = self.pen.path.rasterize_within(clip, is_even_odd) else {
            self.state.clip = Rect::default();
            return;
        };
        if let Some(rect) = whole_rect(&mask) {
            self.state.clip = clip.intersect(&rect);
            return;
        }
        let own = Rect::new(mask.x, mask.y, mask.width, mask.height);
        let area = clip.intersect(&own);
        let mut limits = vec![0; self.pixels.len()];
        for y in area.y..area.y + area.height as i32 {
            for x in area.x..area.x + area.width as i32 {
                let index = y as usize * self.width as usize + x as usize;
                let row = (y - mask.y) as usize * mask.width as usize;
                let cover = u32::from(mask.alpha[row + (x - mask.x) as usize]);
                let before = self.state.clip_mask.as_ref().map_or(FULL, |m| u32::from(m[index]));
                limits[index] = (cover * before / FULL) as u8;
            }
        }
        self.state.clip = area;
        self.state.clip_mask = Some(Rc::new(limits));
    }

    pub fn write(&mut self, text: &str, is_stroke: bool, place: [f32; 3], fonts: &Fonts) {
        let (style, size) = self.state.font;
        let [x, y, most] = place;
        let scale = self.state.scale();
        let natural = fonts.width(style, size, 0.0, text);
        let narrow = if most > 0.0 && natural > most {
            most / natural
        } else {
            1.0
        };
        let drawn = size * scale * narrow;
        if text.is_empty() || !(1.0..=LARGEST_TEXT).contains(&drawn) {
            return;
        }
        let (left, baseline) = self.state.matrix.apply(x, y);
        let (ascent, descent) = fonts.metrics(style, drawn);
        let width = natural * scale * narrow;
        let (from_x, from_y) = ((left - TEXT_ROOM).floor(), (baseline - ascent - TEXT_ROOM).floor());
        let room = Rect::new(
            from_x as i32,
            from_y as i32,
            (width + size * scale + 2.0 * TEXT_ROOM).ceil() as u32,
            (ascent + descent.abs() + 2.0 * TEXT_ROOM).ceil() as u32,
        );
        let room = room.intersect(&Rect::sized(self.width, self.height));
        if room.is_empty() {
            return;
        }
        let mut layer = vec![0; room.width as usize * room.height as usize];
        let Ok(mut target) = ImageMut::new(&mut layer, room.width, room.height, room.width as usize) else {
            return;
        };
        let run = TextRun {
            x: left - room.x as f32,
            baseline: baseline - room.y as f32,
            width,
            size: drawn,
            spacing: 0.0,
            style,
            color: Color::WHITE,
            text: text.into(),
        };
        fonts.draw(&mut target, &run);
        let mask = Mask {
            x: room.x,
            y: room.y,
            width: room.width,
            height: room.height,
            alpha: layer.iter().map(|p| (p >> 24) as u8).collect(),
        };
        let paint = if is_stroke {
            &self.state.stroke
        } else {
            &self.state.fill
        };
        let paint = paint.clone();
        if let Some(shader) = self.shader(&paint) {
            self.cover(&mask, &shader);
        }
    }

    fn paste(&mut self, picture: &Pixels, place: Matrix, area: [f32; 4], to: Rect) {
        let (dx, dy) = (place.0[4] as i32, place.0[5] as i32);
        let source = Rect::new(
            area[0] as i32 + dx,
            area[1] as i32 + dy,
            (area[2] - area[0]).max(0.0) as u32,
            (area[3] - area[1]).max(0.0) as u32,
        );
        let clip = to.intersect(&source).intersect(&self.state.clip);
        let (alpha, width) = (byte(self.state.alpha), clip.width as usize);
        self.is_changed = true;
        for y in clip.y..clip.y + clip.height as i32 {
            let start = y as usize * self.width as usize + clip.x as usize;
            let from = (y - dy) as usize * picture.width as usize + (clip.x - dx) as usize;
            let rows = (
                self.pixels.get_mut(start..start + width),
                picture.pixels.get(from..from + width),
            );
            if let (Some(below), Some(above)) = rows {
                for (b, a) in below.iter_mut().zip(above) {
                    let color = if alpha == FULL {
                        Color(*a)
                    } else {
                        Color(*a).fade(alpha)
                    };
                    *b = color.over(Color(*b)).0;
                }
            }
        }
    }

    pub fn draw_picture(&mut self, picture: &Pixels, from: [f32; 4], to: [f32; 4]) {
        let [sx, sy, sw, sh] = from;
        let [dx, dy, dw, dh] = to;
        if [sw, sh, dw, dh].contains(&0.0) {
            return;
        }
        let place = self.state.matrix.then(Matrix([dw / sw, 0.0, 0.0, dh / sh, dx, dy]));
        let place = place.then(Matrix::shift(-sx, -sy));
        let (Some(inverse), Some(mask)) = (place.inverse(), self.mask_of(&self.quad(to), false)) else {
            return;
        };
        let (right, bottom) = (sx.max(sx + sw), sy.max(sy + sh));
        let area = [
            sx.min(sx + sw).max(0.0),
            sy.min(sy + sh).max(0.0),
            right.min(picture.width as f32).ceil(),
            bottom.min(picture.height as f32).ceil(),
        ];
        let is_plain = self.state.clip_mask.is_none() && self.state.mode == Mode::SourceOver && !self.has_shadow();
        let is_whole = place.is_shift() && place.0[4..].iter().chain(&from).all(|n| n.fract() == 0.0);
        if let (true, true, Some(rect)) = (is_plain, is_whole, self.whole_pixels(to)) {
            return self.paste(picture, place, area, rect);
        }
        let shader = Shader {
            source: Source::Picture {
                picture,
                repeat: Repeat::Clamped,
                is_smooth: self.state.is_smooth,
                area,
            },
            inverse,
            alpha: byte(self.state.alpha),
        };
        self.cover(&mask, &shader);
    }

    pub fn read(&self, x: i32, y: i32, width: u32, height: u32) -> Vec<u8> {
        rgba(width, height, |column, row| {
            let (x, y) = (i64::from(x) + i64::from(column), i64::from(y) + i64::from(row));
            let is_inside = (0..i64::from(self.width)).contains(&x) && (0..i64::from(self.height)).contains(&y);
            match is_inside {
                true => self.pixels[y as usize * self.width as usize + x as usize],
                false => 0,
            }
        })
    }

    pub fn put(&mut self, bytes: &[u8], width: u32, place: (i32, i32), part: Rect) {
        self.is_changed = true;
        let whole = Rect::sized(self.width, self.height);
        let area = part.offset(place.0, place.1).intersect(&whole);
        for y in area.y..area.y + area.height as i32 {
            for x in area.x..area.x + area.width as i32 {
                let (column, row) = ((x - place.0) as usize, (y - place.1) as usize);
                let start = (row * width as usize + column) * 4;
                if let Some([r, g, b, a]) = bytes.get(start..start + 4) {
                    let index = y as usize * self.width as usize + x as usize;
                    self.pixels[index] = Color::rgba(*r, *g, *b, *a).0;
                }
            }
        }
    }

    pub fn call(&mut self, op: &str, n: &[f32]) {
        if !n.iter().all(|v| v.is_finite()) {
            return;
        }
        match (op, n) {
            ("save", _) if self.saved.len() < MAX_SAVED => self.saved.push(self.state.clone()),
            ("restore", _) => {
                if let Some(state) = self.saved.pop() {
                    self.pen.aim(state.matrix);
                    self.state = state;
                }
            }
            ("transform", [a, b, c, d, e, f]) => {
                self.set_matrix(self.state.matrix.then(Matrix([*a, *b, *c, *d, *e, *f])));
            }
            ("setTransform", [a, b, c, d, e, f]) => self.set_matrix(Matrix([*a, *b, *c, *d, *e, *f])),
            ("alpha", [alpha]) => self.state.alpha = alpha.clamp(0.0, 1.0),
            ("lineWidth", [width]) => self.state.width = *width,
            ("smooth", [is_smooth]) => self.state.is_smooth = *is_smooth != 0.0,
            ("dashes", [offset, dashes @ ..]) => {
                self.state.dash_offset = *offset;
                self.state.dashes = dashes.to_vec();
            }
            ("aside", _) => self.stashed = Some(std::mem::replace(&mut self.pen, Pen::new(self.state.matrix))),
            ("back", _) => {
                if let Some(mut pen) = self.stashed.take() {
                    pen.aim(self.state.matrix);
                    self.pen = pen;
                }
            }
            ("begin", _) => self.pen = Pen::new(self.state.matrix),
            ("close", _) => self.pen.close(),
            ("move", [x, y]) => self.pen.move_to(*x, *y),
            ("line", [x, y]) => self.pen.line_to(*x, *y),
            ("quad", [cx, cy, x, y]) => self.pen.quad_to((*cx, *cy), (*x, *y)),
            ("cubic", [ax, ay, bx, by, x, y]) => self.pen.cubic_to((*ax, *ay), (*bx, *by), (*x, *y)),
            ("arc", [x, y, rx, ry, turn, from, to]) => self.pen.arc((*x, *y), (*rx, *ry), *turn, (*from, *to)),
            ("fill", [is_even_odd]) => {
                let path = self.pen.path.clone();
                self.fill_path(&path, *is_even_odd != 0.0, false);
            }
            ("stroke", _) => {
                let path = self.pen.path.clone();
                self.stroke_path(&path);
            }
            ("clip", [is_even_odd]) => self.clip_path(*is_even_odd != 0.0),
            ("fillRect", [x, y, width, height]) => self.fill_quad([*x, *y, *width, *height]),
            ("clearRect", [x, y, width, height]) => self.clear_quad([*x, *y, *width, *height]),
            ("strokeRect", [x, y, width, height]) => {
                let path = self.quad([*x, *y, *width, *height]);
                self.stroke_path(&path);
            }
            _ => {}
        }
    }

    pub fn add_path(&mut self, text: &str) {
        self.pen.data(text);
    }

    pub fn hits(&self, x: f32, y: f32, is_even_odd: bool, is_stroke: bool) -> bool {
        let spot = Rect::new(x.floor() as i32, y.floor() as i32, 1, 1);
        let outline = is_stroke.then(|| {
            self.pen.path.outlined(&Nib {
                width: self.state.width * self.state.scale(),
                cap: self.state.cap,
                join: self.state.join,
                dashes: Vec::new(),
                offset: 0.0,
            })
        });
        let path = outline.as_ref().unwrap_or(&self.pen.path);
        let mask = path.rasterize_within(spot, is_even_odd);
        mask.is_some_and(|m| m.alpha.iter().any(|a| *a > 127))
    }
}

pub const OPERATIONS: [&str; 23] = [
    "save",
    "restore",
    "transform",
    "setTransform",
    "alpha",
    "lineWidth",
    "smooth",
    "dashes",
    "begin",
    "close",
    "move",
    "line",
    "quad",
    "cubic",
    "arc",
    "fill",
    "stroke",
    "clip",
    "fillRect",
    "clearRect",
    "strokeRect",
    "aside",
    "back",
];

pub fn rgba(width: u32, height: u32, pixel: impl Fn(u32, u32) -> u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width {
            let value = pixel(x, y);
            let alpha = value >> 24;
            let channel = |shift: u32| match alpha {
                0 => 0,
                FULL => (value >> shift) as u8,
                _ => ((((value >> shift) & FULL) * FULL + alpha / 2) / alpha).min(FULL) as u8,
            };
            out.extend([channel(16), channel(8), channel(0), alpha as u8]);
        }
    }
    out
}
