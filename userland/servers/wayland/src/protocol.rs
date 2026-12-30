#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interface {
    Display,
    Registry,
    Callback,
    Compositor,
    Region,
    Surface,
    Shm,
    Pool,
    Buffer,
    Seat,
    Pointer,
    Keyboard,
    Output,
    WmBase,
    Positioner,
    XdgSurface,
    Toplevel,
    Popup,
    Subcompositor,
    Subsurface,
    DataDeviceManager,
    DataSource,
    DataDevice,
    DataOffer,
    DecorationManager,
    Decoration,
    CursorShapeManager,
    CursorShapeDevice,
    RelativePointerManager,
    RelativePointer,
    PointerConstraints,
    LockedPointer,
    ConfinedPointer,
}

pub struct Global {
    pub name: u32,
    pub interface: Interface,
    pub text: &'static str,
    pub version: u32,
}

pub const GLOBALS: [Global; 11] = [
    Global {
        name: 1,
        interface: Interface::Compositor,
        text: "wl_compositor",
        version: 4,
    },
    Global {
        name: 2,
        interface: Interface::Shm,
        text: "wl_shm",
        version: 1,
    },
    Global {
        name: 3,
        interface: Interface::Seat,
        text: "wl_seat",
        version: 5,
    },
    Global {
        name: 4,
        interface: Interface::Output,
        text: "wl_output",
        version: 2,
    },
    Global {
        name: 5,
        interface: Interface::WmBase,
        text: "xdg_wm_base",
        version: 3,
    },
    Global {
        name: 6,
        interface: Interface::Subcompositor,
        text: "wl_subcompositor",
        version: 1,
    },
    Global {
        name: 7,
        interface: Interface::DataDeviceManager,
        text: "wl_data_device_manager",
        version: 3,
    },
    Global {
        name: 8,
        interface: Interface::DecorationManager,
        text: "zxdg_decoration_manager_v1",
        version: 1,
    },
    Global {
        name: 9,
        interface: Interface::CursorShapeManager,
        text: "wp_cursor_shape_manager_v1",
        version: 1,
    },
    Global {
        name: 10,
        interface: Interface::RelativePointerManager,
        text: "zwp_relative_pointer_manager_v1",
        version: 1,
    },
    Global {
        name: 11,
        interface: Interface::PointerConstraints,
        text: "zwp_pointer_constraints_v1",
        version: 1,
    },
];

pub const DISPLAY_ID: u32 = 1;
pub const DISPLAY_ERROR: u16 = 0;
pub const DISPLAY_DELETE_ID: u16 = 1;
pub const ERROR_INVALID_OBJECT: u32 = 0;
pub const ERROR_INVALID_METHOD: u32 = 1;
pub const ERROR_IMPLEMENTATION: u32 = 3;

pub const REGISTRY_GLOBAL: u16 = 0;
pub const CALLBACK_DONE: u16 = 0;
pub const SHM_FORMAT: u16 = 0;
pub const FORMAT_ARGB8888: u32 = 0;
pub const FORMAT_XRGB8888: u32 = 1;
pub const BUFFER_RELEASE: u16 = 0;
pub const SURFACE_ENTER: u16 = 0;

pub const SEAT_CAPABILITIES: u16 = 0;
pub const SEAT_NAME: u16 = 1;
pub const SEAT_POINTER: u32 = 1;
pub const SEAT_KEYBOARD: u32 = 2;

pub const POINTER_ENTER: u16 = 0;
pub const POINTER_LEAVE: u16 = 1;
pub const POINTER_MOTION: u16 = 2;
pub const POINTER_BUTTON: u16 = 3;
pub const POINTER_AXIS: u16 = 4;
pub const POINTER_FRAME: u16 = 5;
pub const POINTER_AXIS_SOURCE: u16 = 6;
pub const POINTER_AXIS_STOP: u16 = 7;
pub const POINTER_FRAME_SINCE: u32 = 5;
pub const AXIS_SOURCE_WHEEL: u32 = 0;
pub const AXIS_SOURCE_FINGER: u32 = 1;
pub const AXIS_HORIZONTAL: u32 = 1;
pub const AXIS_VERTICAL: u32 = 0;

pub const KEYBOARD_KEYMAP: u16 = 0;
pub const KEYBOARD_ENTER: u16 = 1;
pub const KEYBOARD_LEAVE: u16 = 2;
pub const KEYBOARD_KEY: u16 = 3;
pub const KEYBOARD_MODIFIERS: u16 = 4;
pub const KEYBOARD_REPEAT_INFO: u16 = 5;
pub const KEYBOARD_REPEAT_SINCE: u32 = 4;
pub const XDG_SURFACE_UNCONFIGURED_BUFFER: u32 = 3;
pub const REPEAT_RATE: i32 = 25;
pub const REPEAT_DELAY: i32 = 500;

pub const OUTPUT_GEOMETRY: u16 = 0;
pub const OUTPUT_MODE: u16 = 1;
pub const OUTPUT_DONE: u16 = 2;
pub const OUTPUT_SCALE: u16 = 3;
pub const MODE_CURRENT: u32 = 1;
pub const REFRESH_MILLIHERTZ: i32 = 60_000;

pub const XDG_SURFACE_CONFIGURE: u16 = 0;
pub const TOPLEVEL_CONFIGURE: u16 = 0;
pub const TOPLEVEL_CLOSE: u16 = 1;
pub const TOPLEVEL_STATE_MAXIMIZED: u32 = 1;
pub const TOPLEVEL_STATE_FULLSCREEN: u32 = 2;
pub const TOPLEVEL_STATE_ACTIVATED: u32 = 4;
pub const POPUP_CONFIGURE: u16 = 0;
pub const POPUP_DONE: u16 = 1;
pub const POPUP_REPOSITIONED: u16 = 2;
pub const XDG_ERROR_ROLE: u32 = 0;
pub const XDG_ERROR_INVALID_POSITIONER: u32 = 5;

pub const RELATIVE_POINTER_MOTION: u16 = 0;
pub const LOCKED_POINTER_LOCKED: u16 = 0;
pub const LOCKED_POINTER_UNLOCKED: u16 = 1;
pub const CONFINED_POINTER_CONFINED: u16 = 0;
pub const CONFINED_POINTER_UNCONFINED: u16 = 1;
pub const DECORATION_CONFIGURE: u16 = 0;
pub const DECORATION_SERVER_SIDE: u32 = 2;

pub const DATA_DEVICE_DATA_OFFER: u16 = 0;
pub const DATA_DEVICE_SELECTION: u16 = 5;
pub const DATA_OFFER_OFFER: u16 = 0;
pub const DATA_SOURCE_SEND: u16 = 1;
pub const DATA_SOURCE_CANCELLED: u16 = 2;
pub const TEXT_TYPES: [&str; 4] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING"];
