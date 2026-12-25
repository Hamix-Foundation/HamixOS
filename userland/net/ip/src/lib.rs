#![no_std]
#![deny(unsafe_code)]
#![allow(clippy::match_like_matches_macro)]
#![allow(clippy::redundant_field_names)]
#![allow(clippy::identity_op)]
#![allow(clippy::option_map_unit_fn)]
#![allow(clippy::unit_arg)]
#![allow(clippy::new_without_default)]

extern crate alloc;

#[macro_use]
mod macros;
mod parsers;
mod rand;

mod bounded;
mod byteorder;
pub mod config;
mod managed;

pub mod fragments;
pub mod iface;

pub mod phy;

pub mod socket;
pub mod storage;
pub mod time;
pub mod wire;
