#![forbid(unsafe_code)]

mod atom;
mod controls;
pub mod css;
pub mod dom;
mod edit;
mod forms;
mod hints;
pub mod html;
pub mod layout;
mod page;
mod paint;
mod pictures;
mod resources;
mod script;
mod svg;
mod tab;

pub use css::Medium;
pub use page::{Frameful, Page, Storage};
pub use tab::Tab;

pub const STACK_SIZE: usize = 16 << 20;

#[cfg(test)]
mod tests;
