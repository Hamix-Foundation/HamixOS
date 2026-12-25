#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Default,
    Text,
    Pointer,
    Wait,
    Crosshair,
    Move,
    ResizeEw,
    ResizeNs,
    ResizeNwse,
    ResizeNesw,
    NotAllowed,
    Hidden,
}

impl Cursor {
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value.trim() {
            "default" | "auto" => Self::Default,
            "text" | "vertical-text" => Self::Text,
            "pointer" => Self::Pointer,
            "wait" | "progress" => Self::Wait,
            "crosshair" | "cell" => Self::Crosshair,
            "move" | "grab" | "grabbing" | "all-scroll" => Self::Move,
            "ew-resize" | "e-resize" | "w-resize" | "col-resize" => Self::ResizeEw,
            "ns-resize" | "n-resize" | "s-resize" | "row-resize" => Self::ResizeNs,
            "nwse-resize" | "nw-resize" | "se-resize" => Self::ResizeNwse,
            "nesw-resize" | "ne-resize" | "sw-resize" => Self::ResizeNesw,
            "not-allowed" | "no-drop" => Self::NotAllowed,
            "none" => Self::Hidden,
            _ => return None,
        })
    }

    pub const fn code(self) -> u8 {
        self as u8
    }
}
