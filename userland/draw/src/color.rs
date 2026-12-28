#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Color(pub u32);

const OPAQUE: u32 = 0xff;
const ALPHA_SHIFT: u32 = 24;
const RED_BLUE: u32 = 0x00ff_00ff;
const ALPHA_GREEN: u32 = 0xff00_ff00;

fn scale(value: u32, alpha: u32) -> u32 {
    let product = value * alpha + 0x80;
    (product + (product >> 8)) >> 8
}

impl Color {
    pub const TRANSPARENT: Self = Self(0);
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    pub const WHITE: Self = Self::rgb(0xff, 0xff, 0xff);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self((OPAQUE << ALPHA_SHIFT) | (r as u32) << 16 | (g as u32) << 8 | b as u32)
    }

    pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        let a32 = u32::from(a);
        let channel = |c: u8| scale(u32::from(c), a32);
        Self((a32 << ALPHA_SHIFT) | channel(r) << 16 | channel(g) << 8 | channel(b))
    }

    pub const fn alpha(self) -> u32 {
        self.0 >> ALPHA_SHIFT
    }

    pub const fn is_opaque(self) -> bool {
        self.alpha() == OPAQUE
    }

    pub fn fade(self, alpha: u32) -> Self {
        let rb = (self.0 & RED_BLUE) * alpha + 0x0080_0080;
        let rb = ((rb + ((rb >> 8) & RED_BLUE)) >> 8) & RED_BLUE;
        let ag = ((self.0 & ALPHA_GREEN) >> 8) * alpha + 0x0080_0080;
        let ag = (ag + ((ag >> 8) & RED_BLUE)) & ALPHA_GREEN;
        Self(rb | ag)
    }

    pub fn over(self, below: Self) -> Self {
        match self.alpha() {
            OPAQUE => self,
            0 => below,
            a => Self(self.0 + below.fade(OPAQUE - a).0),
        }
    }

    pub fn mix(self, other: Self, weight: u32) -> Self {
        let weight = weight.min(256);
        let rest = 256 - weight;
        let rb = (self.0 & RED_BLUE) * rest + (other.0 & RED_BLUE) * weight + 0x0080_0080;
        let ag = ((self.0 >> 8) & RED_BLUE) * rest + ((other.0 >> 8) & RED_BLUE) * weight + 0x0080_0080;
        Self(((rb >> 8) & RED_BLUE) | (ag & ALPHA_GREEN))
    }

    pub const fn swap_red_blue(self) -> Self {
        let v = self.0;
        Self((v & ALPHA_GREEN) | (v >> 16) & 0xff | (v & 0xff) << 16)
    }
}
