use crate::Arch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Board {
    Generic,
    OrangePiZero2W,
}

const SUNXI_LOADER_OFFSET: u64 = 8 * 1024;
const ORANGE_PI_FEATURES: [&str; 4] = [
    "hxdev/orangepi-zero2w",
    "hxblk/orangepi-zero2w",
    "hxnet/orangepi-zero2w",
    "hxusb/orangepi-zero2w",
];

impl Board {
    pub const fn on(arch: Arch) -> &'static [Self] {
        match arch {
            Arch::Aarch64 => &[Self::Generic, Self::OrangePiZero2W],
            _ => &[Self::Generic],
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Generic => "skip",
            Self::OrangePiZero2W => "orangepi-zero2w",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Generic => "Skip (generic HamixOS, no board drivers)",
            Self::OrangePiZero2W => "Orange Pi Zero 2W (Allwinner H618)",
        }
    }

    pub const fn features(self) -> &'static [&'static str] {
        match self {
            Self::Generic => &[],
            Self::OrangePiZero2W => &ORANGE_PI_FEATURES,
        }
    }

    pub const fn firmware_offset(self) -> Option<u64> {
        match self {
            Self::Generic => None,
            Self::OrangePiZero2W => Some(SUNXI_LOADER_OFFSET),
        }
    }
}
