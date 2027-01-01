use crate::Cap;

pub const RELEASED: u8 = 0;
pub const PRESSED: u8 = 1;
pub const REPEATED: u8 = 2;
pub const LOGO: u16 = 125;

pub const MUTE: u16 = 113;
pub const VOLUME_DOWN: u16 = 114;
pub const VOLUME_UP: u16 = 115;
pub const POWER: u16 = 116;
pub const BRIGHTNESS_DOWN: u16 = 224;
pub const BRIGHTNESS_UP: u16 = 225;

pub const BUTTON_LEFT: u8 = 1;
pub const BUTTON_RIGHT: u8 = 2;
pub const BUTTON_MIDDLE: u8 = 4;
pub const BUTTON_SIDE: u8 = 8;
pub const BUTTON_EXTRA: u8 = 16;

pub const TOUCHPAD: u8 = 1;
pub const TOUCH_TAP: u8 = 2;
pub const TOUCH_BEGAN: u8 = 4;
pub const TOUCH_ENDED: u8 = 8;
pub const TOUCH_SWIPE: u8 = 16;

pub const SCROLL_UNIT: i32 = 16;

pub const ABSOLUTE_MAX: i32 = 0xffff;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct KeyEvent {
        pub code: u16,
        pub action: u8,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct PointerEvent {
        pub absolute: bool,
        pub x: i32,
        pub y: i32,
        pub wheel: i32,
        pub buttons: u8,
        pub scroll_x: i32,
        pub scroll_y: i32,
        pub touch: u8,
    }
}

crate::protocol! {
    name "hxinput";
    version (2, 0);
    errors {
        NoMemory = 1,
        BadSignal = 2,
        TooManyClients = 3,
    }
    messages {
        16 next() -> Option<KeyEvent>;
        17 notify(signal: Cap) -> ();
        18 pointer() -> Option<PointerEvent>;
        19 notify_pointer(signal: Cap) -> ();
        20 grab() -> ();
        21 release() -> ();
    }
}
