use crate::{Bytes, Cap};

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Framebuffer {
        pub base: u64,
        pub size: u64,
        pub width: u32,
        pub height: u32,
        pub stride: u32,
        pub format: u32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct PciHost {
        pub ecam: u64,
        pub first_bus: u8,
        pub last_bus: u8,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Msi {
        pub address: u64,
        pub data: u32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Rtc {
        pub kind: u8,
        pub base: u64,
        pub century: u8,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct WallClock {
        pub unix_ns: i64,
        pub ticks: u64,
    }
}

pub const CLIENT_PAGES: usize = 1024;
pub const CLIENT_INTERRUPTS: usize = 64;
pub const CLIENT_PORT_RANGES: usize = 16;
pub const CLIENT_IO_DEVICES: usize = 256;
pub const ISA_INTERRUPTS: u8 = 16;
pub const BOARD_BYTES: usize = 64;
pub const RTC_CMOS: u8 = 1;
pub const RTC_PL031: u8 = 2;
pub const RTC_GOLDFISH: u8 = 3;

crate::protocol! {
    name "hxplatform";
    version (1, 7);
    errors {
        Absent = 1,
        NotDevice = 2,
        NoMemory = 3,
        Unsupported = 4,
        Exhausted = 5,
        Quota = 6,
    }
    messages {
        16 framebuffer() -> Framebuffer;
        17 pci_host() -> PciHost;
        18 device_page(paddr: u64) -> Cap;
        19 msi(requester: u16) -> (Cap, Msi);
        20 rtc() -> Rtc;
        21 io_ports(first: u16, last: u16) -> Cap;
        22 wall_clock() -> WallClock;
        23 splash() -> u8;
        24 isa_interrupt(line: u8) -> Cap;
        25 io_device(requester: u16) -> Cap;
        26 board() -> Bytes<BOARD_BYTES>;
        27 acpi_root() -> u64;
    }
}
