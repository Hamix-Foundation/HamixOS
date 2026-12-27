use super::names::NAMED;
use super::value::CssValue;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgba(pub u32);

impl Rgba {
    pub const BLACK: Self = Self(0xff00_0000);
    pub const WHITE: Self = Self(0xffff_ffff);
    pub const CLEAR: Self = Self(0);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self((a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32)
    }

    pub const fn parts(self) -> [u8; 4] {
        [
            (self.0 >> 16) as u8,
            (self.0 >> 8) as u8,
            self.0 as u8,
            (self.0 >> 24) as u8,
        ]
    }

    pub const fn alpha(self) -> u8 {
        (self.0 >> 24) as u8
    }

    pub const fn is_clear(self) -> bool {
        self.alpha() == 0
    }

    fn from_floats(rgb: [f32; 3], a: f32) -> Self {
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Self::new(byte(rgb[0]), byte(rgb[1]), byte(rgb[2]), byte(a))
    }

    pub fn from_hex(digits: &str) -> Option<Self> {
        let value = u32::from_str_radix(digits, 16).ok()?;
        let wide = |shift: u32| ((value >> shift) & 15) as u8 * 17;
        let byte = |shift: u32| (value >> shift) as u8;
        Some(match digits.len() {
            3 => Self::new(wide(8), wide(4), wide(0), 255),
            4 => Self::new(wide(12), wide(8), wide(4), wide(0)),
            6 => Self::new(byte(16), byte(8), byte(0), 255),
            8 => Self::new(byte(24), byte(16), byte(8), byte(0)),
            _ => return None,
        })
    }

    pub fn named(name: &str) -> Option<Self> {
        if name.eq_ignore_ascii_case("transparent") {
            return Some(Self::CLEAR);
        }
        let name = name.to_ascii_lowercase();
        let index = NAMED.binary_search_by(|(n, _)| (*n).cmp(&name)).ok()?;
        Some(Self(0xff00_0000 | NAMED[index].1))
    }

    pub fn is_dark(self) -> bool {
        let [r, g, b, _] = self.parts().map(u32::from);
        r * 299 + g * 587 + b * 114 < 128_000
    }

    fn mix(self, other: Self, weight: f32) -> Self {
        let (a, b) = (self.parts().map(f32::from), other.parts().map(f32::from));
        let alpha = a[3] * weight + b[3] * (1.0 - weight);
        if alpha <= 0.0 {
            return Self::CLEAR;
        }
        let channel = |i: usize| (a[i] * a[3] * weight + b[i] * b[3] * (1.0 - weight)) / alpha / 255.0;
        Self::from_floats([channel(0), channel(1), channel(2)], alpha / 255.0)
    }
}

fn hue_channel(p: f32, q: f32, t: f32) -> f32 {
    let t = t.rem_euclid(1.0);
    match t {
        _ if t < 1.0 / 6.0 => p + (q - p) * 6.0 * t,
        _ if t < 0.5 => q,
        _ if t < 2.0 / 3.0 => p + (q - p) * (2.0 / 3.0 - t) * 6.0,
        _ => p,
    }
}

fn from_hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    [h + 1.0 / 3.0, h, h - 1.0 / 3.0].map(|t| hue_channel(p, q, t))
}

fn from_oklab(l: f32, a: f32, b: f32) -> [f32; 3] {
    let cube = |v: f32| v * v * v;
    let x = cube(l + 0.396_337_78 * a + 0.215_803_76 * b);
    let y = cube(l - 0.105_561_346 * a - 0.063_854_17 * b);
    let z = cube(l - 0.089_484_18 * a - 1.291_485_5 * b);
    let linear = [
        4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z,
        -1.268_438 * x + 2.609_757_4 * y - 0.341_319_4 * z,
        -0.004_196_086 * x - 0.703_418_6 * y + 1.707_614_7 * z,
    ];
    linear.map(|v| match v <= 0.003_130_8 {
        true => 12.92 * v,
        false => 1.055 * v.powf(1.0 / 2.4) - 0.055,
    })
}

fn component(value: &CssValue, full: f32) -> Option<f32> {
    match value {
        CssValue::Number(n) => Some(*n),
        CssValue::Percent(p) => Some(p / 100.0 * full),
        CssValue::Length(v, unit) => match unit.as_str() {
            "deg" => Some(*v),
            "turn" => Some(v * 360.0),
            "rad" => Some(v.to_degrees()),
            "grad" => Some(v * 0.9),
            _ => None,
        },
        CssValue::Keyword(k) if *k == "none" => Some(0.0),
        CssValue::Math(m) => m.plain_number(),
        _ => None,
    }
}

fn mixed(args: &[CssValue], current: Rgba, dark: bool) -> Option<Rgba> {
    let mut parts = args.split(|a| matches!(a, CssValue::Comma)).skip(1);
    let mut side = || {
        let part = parts.next()?;
        let color = part.iter().find_map(|v| resolve(v, current, dark))?;
        let share = part.iter().find_map(|v| match v {
            CssValue::Percent(p) => Some(p / 100.0),
            _ => None,
        });
        Some((color, share))
    };
    let ((a, share_a), (b, share_b)) = (side()?, side()?);
    let (wa, wb) = match (share_a, share_b) {
        (Some(x), Some(y)) => (x, y),
        (Some(x), None) => (x, 1.0 - x),
        (None, Some(y)) => (1.0 - y, y),
        (None, None) => (0.5, 0.5),
    };
    let total = wa + wb;
    if total <= 0.0 {
        return None;
    }
    let color = a.mix(b, wa / total);
    let [r, g, bl, alpha] = color.parts();
    let alpha = f32::from(alpha) * total.min(1.0);
    Some(Rgba::new(r, g, bl, alpha.round() as u8))
}

fn function(name: &str, args: &[CssValue], current: Rgba, dark: bool) -> Option<Rgba> {
    if name == "color-mix" {
        return mixed(args, current, dark);
    }
    if name == "light-dark" {
        let part = args.split(|a| matches!(a, CssValue::Comma)).nth(usize::from(dark))?;
        return part.iter().find_map(|v| resolve(v, current, dark));
    }
    let values: Vec<&CssValue> = args
        .iter()
        .filter(|a| !matches!(a, CssValue::Comma | CssValue::Slash))
        .collect();
    let at = |i: usize, full: f32| values.get(i).and_then(|v| component(v, full));
    let alpha = if values.len() > 3 { at(3, 1.0)? } else { 1.0 };
    let rgb = match name {
        "rgb" | "rgba" => [at(0, 255.0)? / 255.0, at(1, 255.0)? / 255.0, at(2, 255.0)? / 255.0],
        "hsl" | "hsla" => from_hsl(at(0, 360.0)? / 360.0, at(1, 100.0)? / 100.0, at(2, 100.0)? / 100.0),
        "hwb" => {
            let (w, b) = (at(1, 100.0)? / 100.0, at(2, 100.0)? / 100.0);
            let scale = (w + b).max(1.0);
            from_hsl(at(0, 360.0)? / 360.0, 1.0, 0.5).map(|c| c * (1.0 - w / scale - b / scale) + w / scale)
        }
        "oklab" => from_oklab(at(0, 1.0)?, at(1, 0.4)?, at(2, 0.4)?),
        "oklch" => {
            let (l, c, h) = (at(0, 1.0)?, at(1, 0.4)?, at(2, 360.0)?.to_radians());
            from_oklab(l, c * h.cos(), c * h.sin())
        }
        _ => return None,
    };
    Some(Rgba::from_floats(rgb, alpha))
}

pub fn resolve(value: &CssValue, current: Rgba, dark: bool) -> Option<Rgba> {
    match value {
        CssValue::Color(color) => Some(*color),
        CssValue::Keyword(name) => match name.as_str() {
            "currentcolor" => Some(current),
            "canvas" => Some(if dark {
                Rgba::new(0x12, 0x12, 0x12, 255)
            } else {
                Rgba::WHITE
            }),
            "canvastext" | "windowtext" | "buttontext" => Some(if dark { Rgba::WHITE } else { Rgba::BLACK }),
            name => Rgba::named(name),
        },
        CssValue::Function(name, args) => function(name, args, current, dark),
        _ => None,
    }
}

pub fn color_from_text(text: &str) -> Option<Rgba> {
    let values = super::value::parse_values(&super::token::tokenize(text))?;
    values.first().and_then(|v| resolve(v, Rgba::BLACK, false))
}
