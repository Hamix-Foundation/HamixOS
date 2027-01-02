use core::fmt;

pub const RESOLUTION_KEY: &str = "resolution";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

impl Resolution {
    pub fn parse(text: &str) -> Option<Self> {
        let (width, height) = text.trim().split_once('x')?;
        let size = Self {
            width: width.parse().ok()?,
            height: height.parse().ok()?,
        };
        (size.width > 0 && size.height > 0).then_some(size)
    }

    pub fn shape(self) -> &'static str {
        match f64::from(self.width) / f64::from(self.height.max(1)) {
            ratio if ratio > 2.0 => "ultrawide",
            ratio if ratio > 1.7 => "16:9",
            ratio if ratio > 1.55 => "16:10",
            ratio if ratio > 1.4 => "3:2",
            ratio if ratio > 1.3 => "4:3",
            ratio if ratio > 1.2 => "5:4",
            _ => "square or upright",
        }
    }
}

impl fmt::Display for Resolution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}
