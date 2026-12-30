use crate::{Bytes, Cap};

pub const SERVICE: &str = "/svc/display";
pub const MAX_SESSIONS: usize = 32;
pub const MAX_SURFACES: usize = 16;
pub const MAX_EDGE: u32 = 8192;
pub const CLIP_CHUNK: usize = 768;
pub const CLIP_MAX: usize = 64 * 1024;
pub const TITLE_MAX: usize = 96;
pub const APP_MAX: usize = 64;

pub const KEY: u8 = 1;
pub const MOTION: u8 = 2;
pub const BUTTONS: u8 = 3;
pub const WHEEL: u8 = 4;
pub const ENTER: u8 = 5;
pub const LEAVE: u8 = 6;
pub const FOCUS_IN: u8 = 7;
pub const FOCUS_OUT: u8 = 8;
pub const FRAME: u8 = 9;
pub const WINDOWS: u8 = 10;
pub const RELATIVE: u8 = 11;
pub const LAYOUT: u8 = 12;

pub const MAX_LAYOUTS: usize = 4;

pub const CONFINE_NONE: u8 = 0;
pub const CONFINE_LOCK: u8 = 1;
pub const CONFINE_AREA: u8 = 2;

pub const TOPLEVEL_FOCUSED: u8 = 1;
pub const TOPLEVEL_MINIMIZED: u8 = 2;

pub const LAYER_BACKGROUND: u8 = 0;
pub const LAYER_NORMAL: u8 = 1;
pub const LAYER_PANEL: u8 = 2;
pub const LAYER_OVERLAY: u8 = 3;

pub const CURSOR_DEFAULT: u8 = 0;
pub const CURSOR_TEXT: u8 = 1;
pub const CURSOR_POINTER: u8 = 2;
pub const CURSOR_WAIT: u8 = 3;
pub const CURSOR_CROSSHAIR: u8 = 4;
pub const CURSOR_MOVE: u8 = 5;
pub const CURSOR_RESIZE_EW: u8 = 6;
pub const CURSOR_RESIZE_NS: u8 = 7;
pub const CURSOR_RESIZE_NWSE: u8 = 8;
pub const CURSOR_RESIZE_NESW: u8 = 9;
pub const CURSOR_NOT_ALLOWED: u8 = 10;
pub const CURSOR_HIDDEN: u8 = 11;

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Size {
        pub width: u32,
        pub height: u32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Point {
        pub x: i32,
        pub y: i32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Area {
        pub x: i32,
        pub y: i32,
        pub width: u32,
        pub height: u32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Event {
        pub kind: u8,
        pub surface: u32,
        pub x: i32,
        pub y: i32,
        pub code: u16,
        pub value: u32,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Toplevel {
        pub surface: u32,
        pub state: u8,
        pub title: Bytes<TITLE_MAX>,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Keyboard {
        pub layouts: Bytes<MAX_LAYOUTS>,
        pub current: u8,
        pub shortcut: u8,
    }
}

impl Event {
    pub fn key(surface: u32, code: u16, action: u8, layout: u8) -> Self {
        Self {
            kind: KEY,
            surface,
            x: i32::from(layout),
            code,
            value: u32::from(action),
            ..Self::default()
        }
    }

    pub fn layout(&self) -> u8 {
        u8::try_from(self.x).unwrap_or_default()
    }
}

pub const ANYONE: u64 = 0;

crate::protocol! {
    name "hxwin";
    version (1, 11);
    errors {
        NoMemory = 1,
        NoScreen = 2,
        TooManySessions = 3,
        TooManySurfaces = 4,
        NoSurface = 5,
        BadSize = 6,
        OutOfRange = 7,
        BadSignal = 8,
        NoSession = 9,
        BadLayer = 10,
        BadCursor = 11,
        ClipTooLarge = 12,
        NotFocused = 13,
        Taken = 14,
        NotManager = 15,
        BadConfinement = 16,
        NotPermitted = 17,
        BadLayout = 18,
    }
    messages {
        16 session() -> Cap;
        17 screen() -> Size;
        18 create(width: u32, height: u32) -> u32;
        19 pages(surface: u32) -> u32;
        20 page(surface: u32, index: u32) -> Cap;
        21 place(surface: u32, x: i32, y: i32) -> ();
        22 show(surface: u32, visible: bool) -> ();
        23 commit(surface: u32, x: u32, y: u32, width: u32, height: u32) -> ();
        24 destroy(surface: u32) -> ();
        25 notify(signal: Cap) -> ();
        26 event() -> Option<Event>;
        27 layer(surface: u32, layer: u8) -> ();
        28 reserve(surface: u32, top: u32, bottom: u32) -> ();
        29 work_area() -> Area;
        30 cursor(surface: u32, shape: u8) -> ();
        31 clip_write(offset: u32, data: Bytes<CLIP_CHUNK>, last: bool) -> ();
        32 clip_read(offset: u32) -> Bytes<CLIP_CHUNK>;
        33 title(surface: u32, text: Bytes<TITLE_MAX>) -> ();
        34 minimize(surface: u32) -> ();
        35 manage(surface: u32) -> ();
        36 toplevel(index: u32) -> Option<Toplevel>;
        37 activate(surface: u32) -> ();
        38 pointer() -> Point;
        39 outline(surface: u32, x: i32, y: i32, width: u32, height: u32) -> ();
        40 confine(surface: u32, mode: u8) -> ();
        41 identify(surface: u32, app: Bytes<APP_MAX>) -> ();
        42 identity(surface: u32) -> Bytes<APP_MAX>;
        43 seat(user: u32) -> ();
        44 invite(process: u64) -> ();
        45 keyboard() -> Keyboard;
        46 set_keyboard(layouts: Bytes<MAX_LAYOUTS>, shortcut: u8) -> ();
        47 choose_layout(layout: u8) -> ();
    }
}
