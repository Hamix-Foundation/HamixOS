#![forbid(unsafe_code)]

mod atom;
mod blur;
mod controls;
pub mod css;
pub mod dom;
mod easel;
mod edit;
mod embeds;
mod family;
mod fonts;
mod forms;
mod hints;
pub mod html;
pub mod layout;
mod motion;
mod page;
mod paint;
mod pictures;
mod png;
mod reels;
mod resources;
mod script;
mod selection;
mod surfaces;
mod svg;
mod tab;

pub use css::Medium;
pub use fonts::Fonts;
pub use page::{Frameful, Page, Storage};
pub use tab::Tab;

pub const STACK_SIZE: usize = 16 << 20;

#[cfg(test)]
mod tests;
