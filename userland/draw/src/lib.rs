#![no_std]

extern crate alloc;

mod color;
mod damage;
mod image;
pub mod math;
mod path;
mod rect;
mod shape;
mod text;

pub use color::Color;
pub use damage::{Damage, MAX_DAMAGE};
pub use image::{Axis, Image, ImageMut, SizeError};
pub use path::{Cap, Join, Mask, Nib, Path, Transform};
pub use rect::Rect;
pub use shape::{Radii, Shape};
pub use text::{Font, text_width};
