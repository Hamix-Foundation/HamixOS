use crate::Cap;

pub const MAX_CLIENTS: usize = 4;
pub const BYTES_PER_PIXEL: u32 = 4;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Mode {
        pub width: u32,
        pub height: u32,
        pub format: u32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Preset {
        pub width: u32,
        pub height: u32,
        pub is_stretched: bool,
    }
}

crate::protocol! {
    name "hxgpu";
    version (1, 2);
    errors {
        NoMemory = 1,
        NoOutput = 2,
        TooManyClients = 3,
        NotAttached = 4,
        NotActive = 5,
        OutOfRange = 6,
        Unsupported = 7,
    }
    messages {
        16 outputs() -> u8;
        17 mode(output: u8) -> Mode;
        18 attach(output: u8) -> u32;
        19 page(output: u8, index: u32) -> Cap;
        20 present(output: u8) -> ();
        21 flush(output: u8, x: u32, y: u32, width: u32, height: u32) -> ();
        22 notify(output: u8, signal: Cap) -> ();
        23 active(output: u8) -> bool;
        24 detach(output: u8) -> ();
        25 brightness(output: u8) -> u8;
        26 set_brightness(output: u8, percent: u8) -> ();
        27 rest(output: u8, is_resting: bool) -> ();
        28 preset(output: u8, index: u8) -> Option<Preset>;
        29 resize(output: u8, width: u32, height: u32) -> ();
    }
}
