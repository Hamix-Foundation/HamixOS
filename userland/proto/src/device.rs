use crate::platform::{Framebuffer, Rtc, WallClock};
use crate::{Bytes, Cap};

pub const DISPLAY: &str = "/svc/dev/display";
pub const INPUT: &str = "/svc/dev/input";
pub const USB: &str = "/svc/dev/usb";
pub const NET: &str = "/svc/dev/net";
pub const AUDIO: &str = "/svc/dev/audio";
pub const DISK: &str = "/svc/dev/disk";
pub const CLOCK: &str = "/svc/dev/clock";
pub const CONSOLE: &str = "/svc/dev/console";

pub const PS2_DATA: u16 = 0x60;
pub const PS2_COMMAND: u16 = 0x64;

pub const CONFIG_BYTES: usize = 256;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Address {
        pub bus: u8,
        pub device: u8,
        pub function: u8,
    }
}

crate::protocol! {
    name "hxdevice";
    version (1, 2);
    errors {
        Absent = 1,
        Denied = 2,
        NoMemory = 3,
        Unsupported = 4,
        Exhausted = 5,
        Malformed = 6,
    }
    messages {
        16 functions() -> u32;
        17 address(function: u32) -> Address;
        18 config(function: u32) -> Bytes<CONFIG_BYTES>;
        19 enable(function: u32) -> ();
        20 page(function: u32, bar: u8, index: u32) -> Cap;
        21 interrupt(function: u32) -> Cap;
        22 framebuffer() -> Framebuffer;
        23 screen_page(index: u32) -> Cap;
        24 rtc() -> Rtc;
        25 rtc_page() -> Cap;
        26 rtc_ports() -> Cap;
        27 wall_clock() -> WallClock;
        28 splash() -> u8;
        29 ps2_port(port: u16) -> Cap;
        30 ps2_interrupt(of_pointer: bool) -> Cap;
        31 io_space() -> Cap;
    }
}
