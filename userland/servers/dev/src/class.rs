use hxproto::device::{AUDIO, CLOCK, CONSOLE, DISK, DISPLAY, INPUT, NET, USB};

const BASE_STORAGE: u32 = 0x01;
const BASE_NETWORK: u32 = 0x02;
const BASE_DISPLAY: u32 = 0x03;
const BASE_MULTIMEDIA: u32 = 0x04;
const BASE_INPUT: u32 = 0x09;
const SUBCLASS_USB: u32 = 0x0c03;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Display,
    Input,
    Usb,
    Net,
    Audio,
    Disk,
    Clock,
    Console,
}

impl Class {
    pub const ALL: [Self; 8] = [
        Self::Display,
        Self::Input,
        Self::Usb,
        Self::Net,
        Self::Audio,
        Self::Disk,
        Self::Clock,
        Self::Console,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Display => DISPLAY,
            Self::Input => INPUT,
            Self::Usb => USB,
            Self::Net => NET,
            Self::Audio => AUDIO,
            Self::Disk => DISK,
            Self::Clock => CLOCK,
            Self::Console => CONSOLE,
        }
    }

    pub const fn of_pci(class_code: u32) -> Option<Self> {
        match (class_code >> 16, class_code >> 8) {
            (_, SUBCLASS_USB) => Some(Self::Usb),
            (BASE_STORAGE, _) => Some(Self::Disk),
            (BASE_NETWORK, _) => Some(Self::Net),
            (BASE_DISPLAY, _) => Some(Self::Display),
            (BASE_MULTIMEDIA, _) => Some(Self::Audio),
            (BASE_INPUT, _) => Some(Self::Input),
            _ => None,
        }
    }
}
