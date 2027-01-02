#![no_std]

extern crate alloc;

mod color;
mod damage;
mod fit;
mod image;
mod lanes;
pub mod math;
mod path;
mod rect;
pub mod row;
mod scale;
mod shape;
mod sizes;
mod spread;
mod text;

pub use color::Color;
pub use damage::{Damage, MAX_DAMAGE};
pub use fit::Fit;
pub use image::{Axis, Image, ImageMut, SizeError};
pub use path::{Cap, Join, Mask, Nib, Path, Transform};
pub use rect::Rect;
pub use scale::shrink;
pub use shape::{Radii, Shape};
pub use sizes::screen_sizes;
pub use spread::{spread, whole_scale};
pub use text::{Font, text_width};
