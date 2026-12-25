use crate::logo;

pub const PARAMETER: &str = "splash=";
pub const PERMILLE: u16 = 1000;
pub const KERNEL_READ: u16 = 60;
pub const MODULE_READ: u16 = 120;
pub const KERNEL_STARTED: u16 = 150;
pub const ROOT_TASK: u16 = 250;
pub const CONSOLE_STARTED: u16 = 300;
pub const INIT_STARTED: u16 = 400;
const SUBROWS: i64 = 4;
const FIXED: i64 = 1 << 16;
const MAX_LOGO: usize = 512;
const MIN_LOGO: usize = 48;
const LOGO_SHARE: usize = 5;
const BAR_TRACK: Rgb = Rgb(0x3a, 0x3a, 0x38);
pub const BLACK: Rgb = Rgb(0, 0, 0);
const OPAQUE: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn encode(self, format: u32) -> u32 {
        let (r, g, b) = (self.0 as u32, self.1 as u32, self.2 as u32);
        match format {
            crate::pixel::BGRX8888 => b | g << 8 | r << 16,
            _ => r | g << 8 | b << 16,
        }
    }

    pub const fn decode(value: u32, format: u32) -> Self {
        let (low, high) = (value as u8, (value >> 16) as u8);
        match format {
            crate::pixel::BGRX8888 => Self(high, (value >> 8) as u8, low),
            _ => Self(low, (value >> 8) as u8, high),
        }
    }

    fn mix(self, over: Rgb, alpha: u32) -> Rgb {
        let blend = |a: u8, b: u8| ((u32::from(a) * (256 - alpha) + u32::from(b) * alpha) / 256) as u8;
        Rgb(blend(self.0, over.0), blend(self.1, over.1), blend(self.2, over.2))
    }
}

pub struct Shape {
    pub facet: bool,
    pub points: &'static [(i64, i64)],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Console,
    Logo,
    Mixed,
}

impl Mode {
    pub const fn wire(self) -> u8 {
        match self {
            Self::Console => 0,
            Self::Logo => 1,
            Self::Mixed => 2,
        }
    }

    pub const fn from_wire(value: u8) -> Self {
        match value {
            1 => Self::Logo,
            2 => Self::Mixed,
            _ => Self::Console,
        }
    }

    pub fn from_cmdline(cmdline: &str) -> Self {
        let named = cmdline
            .split_ascii_whitespace()
            .rev()
            .find_map(|a| a.strip_prefix(PARAMETER));
        match named {
            Some("logo") => Self::Logo,
            Some("mixed") => Self::Mixed,
            _ => Self::Console,
        }
    }

    pub const fn shows_logo(self) -> bool {
        !matches!(self, Self::Console)
    }

    pub const fn shows_text(self) -> bool {
        !matches!(self, Self::Logo)
    }
}

pub trait Surface {
    fn width(&self) -> usize;
    fn height(&self) -> usize;
    fn get(&self, x: usize, y: usize) -> Rgb;
    fn put(&mut self, x: usize, y: usize, colour: Rgb);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    pub logo_x: usize,
    pub logo_y: usize,
    pub logo_size: usize,
    pub bar_x: usize,
    pub bar_y: usize,
    pub bar_width: usize,
    pub bar_height: usize,
}

impl Geometry {
    pub fn new(width: usize, height: usize) -> Option<Self> {
        let logo_size = (width.min(height) / LOGO_SHARE).min(MAX_LOGO);
        if logo_size < MIN_LOGO {
            return None;
        }
        let bar_width = logo_size * 5 / 4;
        let bar_height = (logo_size / 40).max(4);
        let gap = logo_size / 3;
        let block = logo_size + gap + bar_height;
        let logo_y = height.checked_sub(block)? / 2;
        Some(Self {
            logo_x: (width - logo_size) / 2,
            logo_y,
            logo_size,
            bar_x: (width - bar_width) / 2,
            bar_y: logo_y + logo_size + gap,
            bar_width,
            bar_height,
        })
    }

    pub fn overlaps(&self, x: usize, y: usize, width: usize, height: usize) -> bool {
        let meets = |ax: usize, ay: usize, aw: usize, ah: usize| {
            x < ax + aw && x + width > ax && y < ay + ah && y + height > ay
        };
        meets(self.logo_x, self.logo_y, self.logo_size, self.logo_size)
            || meets(self.bar_x, self.bar_y, self.bar_width, self.bar_height)
    }
}

fn span_at(points: &[(i64, i64)], v: i64) -> Option<(i64, i64)> {
    let mut span: Option<(i64, i64)> = None;
    for i in 0..points.len() {
        let (a, b) = (points[i], points[(i + 1) % points.len()]);
        let (ay, by) = (a.1 * FIXED, b.1 * FIXED);
        if ay == by || v < ay.min(by) || v >= ay.max(by) {
            continue;
        }
        let x = a.0 * FIXED + (v - ay) * (b.0 - a.0) / (b.1 - a.1);
        span = Some(span.map_or((x, x), |(lo, hi)| (lo.min(x), hi.max(x))));
    }
    span
}

fn cover(row: &mut [u32], span: (i64, i64), scale: i64) {
    let (lo, hi) = (span.0 * scale / logo::SIZE, span.1 * scale / logo::SIZE);
    if hi <= lo {
        return;
    }
    let first = (lo / FIXED).max(0) as usize;
    let last = ((hi - 1) / FIXED).max(0) as usize;
    for (px, slot) in row.iter_mut().enumerate().take(last + 1).skip(first) {
        let left = (px as i64 * FIXED).max(lo);
        let right = ((px as i64 + 1) * FIXED).min(hi);
        if right > left {
            *slot += ((right - left) * 256 / FIXED / SUBROWS) as u32;
        }
    }
}

pub fn draw_logo(surface: &mut impl Surface, g: &Geometry) {
    let size = g.logo_size;
    let mut main = [0u32; MAX_LOGO];
    let mut facet = [0u32; MAX_LOGO];
    for y in 0..size {
        main[..size].fill(0);
        facet[..size].fill(0);
        for sub in 0..SUBROWS {
            let v = ((y as i64 * SUBROWS + sub) * 2 + 1) * logo::SIZE * FIXED / (2 * SUBROWS * size as i64);
            for shape in &logo::SHAPES {
                if let Some(span) = span_at(shape.points, v) {
                    let row = if shape.facet { &mut facet } else { &mut main };
                    cover(&mut row[..size], span, size as i64);
                }
            }
        }
        for x in 0..size {
            let (m, f) = (main[x].min(OPAQUE), facet[x].min(OPAQUE));
            if m == 0 && f == 0 {
                continue;
            }
            let (px, py) = (g.logo_x + x, g.logo_y + y);
            let colour = surface.get(px, py).mix(logo::MAIN, m).mix(logo::FACET, f);
            surface.put(px, py, colour);
        }
    }
}

pub fn draw_bar(surface: &mut impl Surface, g: &Geometry, permille: u16) {
    let filled = g.bar_width * usize::from(permille.min(PERMILLE)) / usize::from(PERMILLE);
    for y in 0..g.bar_height {
        let edge_row = y == 0 || y + 1 == g.bar_height;
        for x in 0..g.bar_width {
            let edge = edge_row && (x == 0 || x + 1 == g.bar_width);
            let colour = if x < filled { logo::MAIN } else { BAR_TRACK };
            let (px, py) = (g.bar_x + x, g.bar_y + y);
            let colour = if edge {
                surface.get(px, py).mix(colour, 96)
            } else {
                colour
            };
            surface.put(px, py, colour);
        }
    }
}

pub fn draw(surface: &mut impl Surface, g: &Geometry, permille: u16) {
    draw_logo(surface, g);
    draw_bar(surface, g, permille);
}
