pub use crate::input::PointerEvent;

pub const MAX_DEVICES: usize = 32;

crate::protocol! {
    name "hxinputfeed";
    version (1, 0);
    errors {
        NoMemory = 1,
        UnknownDevice = 2,
        TooManyDevices = 3,
    }
    messages {
        16 attach(repeats: bool) -> u32;
        17 key(device: u32, code: u16, pressed: bool) -> ();
        18 pointer(device: u32, event: PointerEvent) -> ();
        19 detach(device: u32) -> ();
    }
}
