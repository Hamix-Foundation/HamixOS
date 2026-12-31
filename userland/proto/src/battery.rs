use crate::Cap;

pub const SERVICE: &str = "/svc/battery";
pub const BATTERIES_MAX: u8 = 4;

pub const IDLE: u8 = 0;
pub const DISCHARGING: u8 = 1;
pub const CHARGING: u8 = 2;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Supply {
        pub batteries: u8,
        pub has_adapter: bool,
        pub on_adapter: bool,
        pub has_lid: bool,
        pub lid_closed: bool,
        pub power_presses: u32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Battery {
        pub state: u8,
        pub percent: u8,
        pub health: u8,
        pub cycles: u32,
        pub milliwatts: u32,
        pub charge: u32,
        pub full: u32,
        pub design: u32,
        pub minutes: u32,
    }
}

crate::protocol! {
    name "hxbattery";
    version (1, 0);
    errors {
        NotFound = 1,
        Invalid = 2,
        NoMemory = 3,
    }
    messages {
        16 supply() -> Supply;
        17 battery(index: u8) -> Battery;
        18 watch(signal: Cap) -> ();
    }
}
