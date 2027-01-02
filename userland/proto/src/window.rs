use crate::{Bytes, Cap, role};

pub const SERVICE: &str = "/svc/display";
pub const MAX_SESSIONS: usize = 32;
pub const MAX_SURFACES: usize = 16;
pub const MAX_EDGE: u32 = 8192;
pub const CLIP_CHUNK: usize = 768;
pub const CLIP_MAX: usize = 64 * 1024;
pub const DRAG_MAX: usize = 16 * 1024;
pub const TITLE_MAX: usize = 96;
pub const APP_MAX: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShellRight {
    appointed: Option<usize>,
}

impl ShellRight {
    pub fn appoint(&mut self, process: u64) {
        self.appointed = (process != 0).then(|| role::process_tag(process));
    }

    pub fn admits(&self, lobby: usize) -> bool {
        self.appointed
            .is_none_or(|appointed| role::process_of(lobby) == Some(appointed))
    }
}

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
pub const SCROLL: u8 = 13;
pub const DESKTOP: u8 = 14;
pub const SWITCH: u8 = 15;
pub const CLOSE_ASKED: u8 = 16;
pub const SPECIAL_KEY: u8 = 17;
pub const SCREEN: u8 = 18;
pub const DRAG_AWAY: u8 = 19;
pub const DRAG_OVER: u8 = 20;
pub const DRAG_LEAVE: u8 = 21;
pub const DROP: u8 = 22;
pub const DRAG_DONE: u8 = 23;

pub const SCROLL_MOVED: u16 = 0;
pub const SCROLL_RELEASED: u16 = 1;
pub const SCROLL_TOUCHED: u16 = 2;
pub const SCROLL_COASTS: u16 = 1 << 8;
pub const SCROLL_UNIT: i32 = 16;
pub const WHEEL_GLIDES: u16 = 1 << 15;
pub const WHEEL_PERCENT: u16 = WHEEL_GLIDES - 1;
pub const PLAIN_PERCENT: u16 = 100;

pub const MAX_DESKTOPS: u8 = 9;

pub const MOTION_NONE: u8 = 0;
pub const MOTION_GLIDE: u8 = 1;
pub const MOTION_ZOOM: u8 = 2;
pub const MOTION_UNFOLD: u8 = 3;

pub const MAX_LAYOUTS: usize = 4;

pub const CONFINE_NONE: u8 = 0;
pub const CONFINE_LOCK: u8 = 1;
pub const CONFINE_AREA: u8 = 2;

pub const TOPLEVEL_FOCUSED: u8 = 1;
pub const TOPLEVEL_MINIMIZED: u8 = 2;
pub const TOPLEVEL_DESKTOP_SHIFT: u8 = 4;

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

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Effects {
        pub motion: u8,
        pub accent: u32,
        pub desktops: u8,
        pub switches_everywhere: bool,
        pub lifts_windows: bool,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Pointing {
        pub pointer_speed: u16,
        pub is_left_handed: bool,
        pub wheel_speed: u16,
        pub is_wheel_reversed: bool,
        pub wheel_glides: bool,
        pub touchpad_speed: u16,
        pub scroll_speed: u16,
        pub is_scroll_natural: bool,
        pub scroll_coasts: bool,
        pub taps_click: bool,
    }
}

crate::structure! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Desktops {
        pub count: u8,
        pub current: u8,
        pub marked: u8,
        pub is_overview: bool,
        pub pointed: u32,
        pub spot_x: i32,
        pub spot_y: i32,
        pub corner_x: i32,
        pub corner_y: i32,
    }
}

impl Default for Pointing {
    fn default() -> Self {
        Self {
            pointer_speed: PLAIN_PERCENT,
            is_left_handed: false,
            wheel_speed: PLAIN_PERCENT,
            is_wheel_reversed: false,
            wheel_glides: true,
            touchpad_speed: PLAIN_PERCENT,
            scroll_speed: PLAIN_PERCENT,
            is_scroll_natural: true,
            scroll_coasts: true,
            taps_click: true,
        }
    }
}

impl Toplevel {
    pub const fn desktop(&self) -> u8 {
        self.state >> TOPLEVEL_DESKTOP_SHIFT
    }
}

impl Event {
    pub const fn packed_scroll(dx: i32, dy: i32) -> u32 {
        (dx as u16 as u32) << 16 | dy as u16 as u32
    }

    pub const fn scroll(&self) -> (i32, i32) {
        ((self.value >> 16) as u16 as i16 as i32, self.value as u16 as i16 as i32)
    }

    pub const fn scroll_phase(&self) -> u16 {
        self.code & !SCROLL_COASTS
    }

    pub const fn coasts(&self) -> bool {
        self.code & SCROLL_COASTS != 0
    }

    pub const fn wheel_glides(&self) -> bool {
        self.code & WHEEL_GLIDES != 0
    }

    pub const fn wheel_percent(&self) -> i32 {
        match self.code & WHEEL_PERCENT {
            0 => PLAIN_PERCENT as i32,
            percent => percent as i32,
        }
    }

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
    version (1, 16);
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
        BadEffects = 19,
        BadPointing = 20,
        BadDesktop = 21,
        Unsupported = 22,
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
        48 set_effects(effects: Effects) -> ();
        49 set_pointing(pointing: Pointing) -> ();
        50 desktops() -> Desktops;
        51 choose_desktop(desktop: u8) -> ();
        52 replace(old: u32, new: u32) -> ();
        53 fill_screen(surface: u32, is_filling: bool) -> ();
        54 candidate(index: u32) -> Option<u32>;
        55 show_desktops() -> ();
        56 brightness() -> u8;
        57 set_brightness(percent: u8) -> ();
        58 set_rest(idle_seconds: u32) -> ();
        59 appoint_shell(process: u64) -> ();
        60 resolution(index: u32) -> Option<Size>;
        61 set_resolution(width: u32, height: u32) -> ();
        62 reserve_sides(surface: u32, left: u32, right: u32) -> ();
        63 drag_write(surface: u32, offset: u32, data: Bytes<CLIP_CHUNK>, last: bool) -> ();
        64 drop_read(offset: u32) -> Bytes<CLIP_CHUNK>;
        65 drop_done() -> ();
    }
}
