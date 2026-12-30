#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod blend;
mod changes;
pub mod codec;
mod crew;
mod item;
mod paint;
mod scaled;
mod smear;
mod typeface;

pub use changes::{changes, picture_places, still_places};
pub use hxdraw::{Color, Radii, Rect};
pub use item::{Blend, Fill, FontStyle, Group, Item, Layer, MAX_BLUR, Matrix, Scene, Shade, Stop, TextRun, Tile, Veil};
pub use paint::{Bitmap, Layers, Offsets, Painter, Picture, View, sticky_shift, whole};
pub use scaled::Scale;
pub use typeface::{Glyph, Sketch, Sketches, Stroke, Typeface, Typefaces};

#[cfg(test)]
mod tests;
