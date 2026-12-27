#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod codec;
mod item;
mod paint;
mod typeface;

pub use hxdraw::{Color, Rect};
pub use item::{Fill, FontStyle, Item, Layer, Scene, Stop, TextRun};
pub use paint::{Bitmap, Offsets, Painter, Picture, View};
pub use typeface::{Typeface, Typefaces};

#[cfg(test)]
mod tests;
