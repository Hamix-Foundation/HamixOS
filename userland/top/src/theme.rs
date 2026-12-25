#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

const fn hex(v: u32) -> Rgb {
    Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn mix(a: u8, b: u8, t: f32) -> u8 {
    (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8
}

impl Rgb {
    fn blend(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self(
            mix(self.0, other.0, t),
            mix(self.1, other.1, t),
            mix(self.2, other.2, t),
        )
    }
}

pub const ACCENT: Rgb = hex(0x3d8fd1);
pub const ON_ACCENT: Rgb = hex(0xffffff);
pub const DIM: Rgb = hex(0x8a919c);
pub const TRACK: Rgb = hex(0x5d6570);
pub const SYSTEM: Rgb = hex(0x7d93b0);
pub const DIALOG: Rgb = hex(0x2b3340);
pub const WARN: Rgb = hex(0xe0525a);
pub const DOWN: Rgb = hex(0x3d8fd1);
pub const UP: Rgb = hex(0xb07ad8);

const CALM: Rgb = hex(0x3fb39b);
const BUSY: Rgb = hex(0xe0a83a);
const HOT: Rgb = hex(0xe0525a);

pub fn level(t: f32) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    match t < 0.6 {
        true => CALM.blend(BUSY, t / 0.6),
        false => BUSY.blend(HOT, (t - 0.6) / 0.4),
    }
}
