#![no_std]
#![feature(core_float_math)]

mod bessel;
mod bits;
mod exp;
mod fused;
mod hyper;
mod inverse;
mod log;
mod misc;
mod parse;
mod pow;
mod round;
mod special;
mod table;
mod trig;

pub use bessel::{j0, j1, jn, y0, y1, yn};
pub use exp::{exp, exp2, expm1};
pub use fused::{fma, fmaf};
pub use hyper::{acosh, asinh, atanh, cosh, sinh, tanh};
pub use inverse::{acos, asin, atan, atan2};
pub use log::{log, log1p, log2, log10};
pub use misc::{cbrt, hypot};
pub use parse::{Float, Parsed, parse};
pub use pow::pow;
pub use round::{
    ceil, copysign, fabs, fdim, floor, fmax, fmin, fmod, frexp, ilogb, ldexp, logb, modf, nextafter, remainder, rint,
    round, scalbn, sqrt, trunc,
};
pub use special::{erf, erfc, lgamma, lgamma_r, tgamma};
pub use trig::{cos, sin, sincos, tan};

pub const ILOGB_ZERO: i32 = -i32::MAX;
pub const ILOGB_NAN: i32 = i32::MAX;
