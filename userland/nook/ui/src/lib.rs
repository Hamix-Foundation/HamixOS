#![no_std]

extern crate alloc;

#[cfg(target_os = "hamixos")]
pub mod app;
mod arc;
pub mod css;
pub mod cursor;
pub mod desktop;
mod edit;
pub mod fonts;
pub mod icons;
mod motion;
mod paint;
mod roller;
#[cfg(target_os = "hamixos")]
pub mod session;
pub mod snap;
pub mod style;
pub mod svg;
#[cfg(target_os = "hamixos")]
pub mod system;
pub mod terminal;
pub mod theme;
pub mod ui;
pub mod value;
pub mod wallpaper;
pub mod wav;
pub mod widgets;
pub mod zones;

pub use cursor::Cursor;
pub use fonts::{Face, Fonts};
pub use hxkeymap::{Key, Layout, LayoutNumber, MAX_GROUPS as MAX_LAYOUTS, Shortcut};
pub use roller::Roller;
pub use style::Style;
pub use theme::{Element, State, Theme, ThemeError};
pub use ui::{Level, NodeId, ROOT, Response, Role, ScrollStep, Spec, Ui, Wheel};
pub use widgets::Tabs;

pub const DEFAULT_THEME_NAME: &str = "Nook-Walnut";
pub const DEFAULT_THEME: &str = include_str!("../../themes/Nook/nook.css");
