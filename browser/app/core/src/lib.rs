#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod address;
mod canvas;
pub mod commands;
mod files;
mod find;
mod icon;
mod offers;
mod shelf;
mod tab;
mod zoom;

pub use address::{SEARCH, START, Trust, is_web, resolve, shown, trust};
pub use canvas::Canvas;
pub use commands::{Action, Looks, Row, SHORTCUTS, Switch, Task};
pub use files::{kind_of_name, safe_name};
pub use find::Found;
pub use icon::Icon;
pub use offers::{Offer, Offers};
pub use shelf::{Page, Settings, Shelf};
pub use tab::{Changes, Life, Link, Pick, Save, Tab};
pub use zoom::{PLAIN_ZOOM, next_zoom};
