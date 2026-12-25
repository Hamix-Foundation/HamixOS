use alloc::vec::Vec;

use hxdraw::math::sin;
use hxdraw::{Color, ImageMut};

const TAU: f32 = core::f32::consts::TAU;

#[derive(Clone, Copy)]
struct Rgb(f32, f32, f32);

impl Rgb {
    const fn hex(value: u32) -> Self {
        Self(
            ((value >> 16) & 0xff) as f32,
            ((value >> 8) & 0xff) as f32,
            (value & 0xff) as f32,
        )
    }

    fn mix(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self(
            self.0 + (other.0 - self.0) * t,
            self.1 + (other.1 - self.1) * t,
            self.2 + (other.2 - self.2) * t,
        )
    }

    fn quantize(self, dither: f32) -> Color {
        let channel = |v: f32| (v + dither).clamp(0.0, 255.0) as u8;
        Color::rgb(channel(self.0), channel(self.1), channel(self.2))
    }
}

struct Wave {
    frequency: f32,
    phase: f32,
    amplitude: f32,
}

struct Ridge {
    base: f32,
    waves: [Wave; 3],
}

struct Palette {
    sky_top: Rgb,
    sky_horizon: Rgb,
    glow: Rgb,
    ridges: [(Rgb, Rgb); 5],
}

const fn ridges(colours: [(u32, u32); 5]) -> [(Rgb, Rgb); 5] {
    let mut out = [(Rgb(0.0, 0.0, 0.0), Rgb(0.0, 0.0, 0.0)); 5];
    let mut i = 0;
    while i < 5 {
        out[i] = (Rgb::hex(colours[i].0), Rgb::hex(colours[i].1));
        i += 1;
    }
    out
}

const HILLS: Palette = Palette {
    sky_top: Rgb::hex(0xe8e6e0),
    sky_horizon: Rgb::hex(0xc9ccd0),
    glow: Rgb::hex(0xf7f1e4),
    ridges: ridges([
        (0xbfc1c3, 0xb5b7b8),
        (0xa4a6a6, 0x999b9a),
        (0x858580, 0x75756f),
        (0x5d5d59, 0x4b4b47),
        (0x3a3a37, 0x2a2a28),
    ]),
};

const DUSK: Palette = Palette {
    sky_top: Rgb::hex(0x2a2c33),
    sky_horizon: Rgb::hex(0x5b5049),
    glow: Rgb::hex(0xd9a274),
    ridges: ridges([
        (0x4a4a52, 0x43434b),
        (0x3a3b43, 0x33343b),
        (0x2c2d33, 0x26272c),
        (0x202125, 0x1b1c1f),
        (0x141517, 0x0e0f10),
    ]),
};

const MIST: Palette = Palette {
    sky_top: Rgb::hex(0xe3e8e8),
    sky_horizon: Rgb::hex(0xbccacd),
    glow: Rgb::hex(0xf6f8f6),
    ridges: ridges([
        (0xaabbbe, 0xa1b2b5),
        (0x90a4a8, 0x88999e),
        (0x708589, 0x667b7f),
        (0x506366, 0x46585b),
        (0x314140, 0x273433),
    ]),
};

struct FacetPalette {
    top: Rgb,
    bottom: Rgb,
    light: Rgb,
    shade: Rgb,
}

const FACETS: FacetPalette = FacetPalette {
    top: Rgb::hex(0xe6e5e0),
    bottom: Rgb::hex(0xc4c3bd),
    light: Rgb::hex(0xf7f6f2),
    shade: Rgb::hex(0x6e6e68),
};

const GRAPHITE: FacetPalette = FacetPalette {
    top: Rgb::hex(0x34342f),
    bottom: Rgb::hex(0x1c1c1a),
    light: Rgb::hex(0x9c9c94),
    shade: Rgb::hex(0x0c0c0b),
};

struct Cut {
    normal: (f32, f32),
    offset: f32,
    tint: f32,
}

const BAR_X: f32 = 0.76;
const BAR_Y: f32 = 0.66;

const CUTS: [Cut; 6] = [
    Cut {
        normal: (BAR_X, -BAR_Y),
        offset: 0.52,
        tint: 0.16,
    },
    Cut {
        normal: (BAR_X, -BAR_Y),
        offset: 0.86,
        tint: -0.20,
    },
    Cut {
        normal: (BAR_X, BAR_Y),
        offset: 0.78,
        tint: 0.10,
    },
    Cut {
        normal: (BAR_X, BAR_Y),
        offset: 1.42,
        tint: -0.18,
    },
    Cut {
        normal: (-BAR_X, -BAR_Y),
        offset: -0.30,
        tint: 0.12,
    },
    Cut {
        normal: (-BAR_X, BAR_Y),
        offset: 0.42,
        tint: -0.08,
    },
];

enum Style {
    Ridges(&'static Palette),
    Facets(&'static FacetPalette),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wallpaper {
    #[default]
    Facets,
    Graphite,
    Hills,
    Dusk,
    Mist,
}

impl Wallpaper {
    pub const ALL: [Self; 5] = [Self::Facets, Self::Graphite, Self::Hills, Self::Dusk, Self::Mist];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Facets => "Facets",
            Self::Graphite => "Graphite",
            Self::Hills => "Hills",
            Self::Dusk => "Dusk",
            Self::Mist => "Mist",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|w| w.name().eq_ignore_ascii_case(name))
    }

    const fn style(self) -> Style {
        match self {
            Self::Facets => Style::Facets(&FACETS),
            Self::Graphite => Style::Facets(&GRAPHITE),
            Self::Hills => Style::Ridges(&HILLS),
            Self::Dusk => Style::Ridges(&DUSK),
            Self::Mist => Style::Ridges(&MIST),
        }
    }
}
const GLOW_CENTRE: (f32, f32) = (0.30, 0.40);
const GLOW_RADIUS: f32 = 0.22;
const GLOW_STRENGTH: f32 = 0.75;

const RIDGES: [Ridge; 5] = [
    Ridge {
        base: 0.52,
        waves: [
            Wave {
                frequency: 1.3,
                phase: 0.4,
                amplitude: 0.050,
            },
            Wave {
                frequency: 3.1,
                phase: 2.0,
                amplitude: 0.020,
            },
            Wave {
                frequency: 7.0,
                phase: 1.1,
                amplitude: 0.006,
            },
        ],
    },
    Ridge {
        base: 0.60,
        waves: [
            Wave {
                frequency: 1.7,
                phase: 1.9,
                amplitude: 0.045,
            },
            Wave {
                frequency: 4.2,
                phase: 0.3,
                amplitude: 0.018,
            },
            Wave {
                frequency: 9.0,
                phase: 2.6,
                amplitude: 0.005,
            },
        ],
    },
    Ridge {
        base: 0.68,
        waves: [
            Wave {
                frequency: 1.1,
                phase: 3.0,
                amplitude: 0.050,
            },
            Wave {
                frequency: 3.7,
                phase: 1.4,
                amplitude: 0.022,
            },
            Wave {
                frequency: 8.3,
                phase: 0.2,
                amplitude: 0.006,
            },
        ],
    },
    Ridge {
        base: 0.78,
        waves: [
            Wave {
                frequency: 1.5,
                phase: 0.9,
                amplitude: 0.045,
            },
            Wave {
                frequency: 2.9,
                phase: 2.4,
                amplitude: 0.025,
            },
            Wave {
                frequency: 6.1,
                phase: 1.7,
                amplitude: 0.008,
            },
        ],
    },
    Ridge {
        base: 0.89,
        waves: [
            Wave {
                frequency: 0.9,
                phase: 2.2,
                amplitude: 0.040,
            },
            Wave {
                frequency: 2.3,
                phase: 0.6,
                amplitude: 0.020,
            },
            Wave {
                frequency: 5.3,
                phase: 2.9,
                amplitude: 0.007,
            },
        ],
    },
];

const BAYER: [[f32; 4]; 4] = [
    [0.0, 8.0, 2.0, 10.0],
    [12.0, 4.0, 14.0, 6.0],
    [3.0, 11.0, 1.0, 9.0],
    [15.0, 7.0, 13.0, 5.0],
];

fn heights(ridge: &Ridge, width: u32, height: u32) -> Vec<f32> {
    let aspect = width as f32 / height.max(1) as f32;
    (0..width)
        .map(|x| {
            let u = x as f32 / width.max(1) as f32 * aspect;
            let offset: f32 = ridge
                .waves
                .iter()
                .map(|w| w.amplitude * sin(u * w.frequency * TAU / 2.0 + w.phase))
                .sum();
            (ridge.base + offset) * height as f32
        })
        .collect()
}

pub fn paint(target: &mut ImageMut, wallpaper: Wallpaper) {
    match wallpaper.style() {
        Style::Ridges(palette) => paint_ridges(target, palette),
        Style::Facets(palette) => paint_facets(target, palette),
    }
}

fn dither_at(x: u32, y: u32) -> f32 {
    BAYER[(y & 3) as usize][(x & 3) as usize] / 16.0
}

fn paint_facets(target: &mut ImageMut, palette: &FacetPalette) {
    let bounds = target.bounds();
    let (width, height) = (bounds.width, bounds.height);
    if width == 0 || height == 0 {
        return;
    }
    let scale = height as f32;
    for y in 0..height {
        let v = y as f32 / scale;
        let row = palette.top.mix(palette.bottom, v);
        for x in 0..width {
            let u = x as f32 / scale;
            let tint: f32 = CUTS
                .iter()
                .map(|c| {
                    let distance = c.normal.0 * u + c.normal.1 * v - c.offset;
                    c.tint * (distance * scale + 0.5).clamp(0.0, 1.0)
                })
                .sum();
            let colour = match tint >= 0.0 {
                true => row.mix(palette.light, tint),
                false => row.mix(palette.shade, -tint),
            };
            target.set(x as i32, y as i32, colour.quantize(dither_at(x, y)));
        }
    }
}

fn paint_ridges(target: &mut ImageMut, palette: &Palette) {
    let bounds = target.bounds();
    let (width, height) = (bounds.width, bounds.height);
    if width == 0 || height == 0 {
        return;
    }
    let heights_of: Vec<Vec<f32>> = RIDGES.iter().map(|r| heights(r, width, height)).collect();
    let (glow_x, glow_y) = (GLOW_CENTRE.0 * width as f32, GLOW_CENTRE.1 * height as f32);
    let radius = GLOW_RADIUS * height as f32;
    let radius_squared = radius * radius;
    for y in 0..height {
        let v = y as f32 / height as f32;
        let sky_row = palette.sky_top.mix(palette.sky_horizon, v / RIDGES[0].base);
        let dy = y as f32 - glow_y;
        for x in 0..width {
            let dx = x as f32 - glow_x;
            let glow = GLOW_STRENGTH / (1.0 + (dx * dx + dy * dy) / radius_squared);
            let mut colour = sky_row.mix(palette.glow, glow);
            let fy = y as f32;
            for ((top_colour, bottom_colour), tops) in palette.ridges.iter().zip(&heights_of) {
                let top = tops[x as usize];
                let cover = fy + 1.0 - top;
                if cover > 0.0 {
                    let depth = (fy - top) / (height as f32 - top).max(1.0);
                    colour = colour.mix(top_colour.mix(*bottom_colour, depth), cover);
                }
            }
            target.set(x as i32, y as i32, colour.quantize(dither_at(x, y)));
        }
    }
}
