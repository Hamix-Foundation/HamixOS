#![no_std]

extern crate alloc;

pub mod allwinner;
pub mod atheros;
mod board;
mod buffers;
pub mod intel;
pub mod intel_wireless;
pub mod realtek;
mod ring;
pub mod wireless;

use alloc::vec::Vec;

use wireless::Wireless;

pub use board::{Board, Fault, Memory, Signal};

pub type Station = [u8; 6];

pub const IP_MTU: usize = 1500;
pub const ETHERNET_HEADER_BYTES: usize = 14;
pub const ETHERNET_MTU: usize = IP_MTU + ETHERNET_HEADER_BYTES;

const GROUP_BIT: u8 = 1;

pub trait Card {
    fn name(&self) -> &'static str;
    fn station(&self) -> Station;
    fn carrier(&self) -> bool;
    fn acknowledge(&mut self);
    fn take_frame(&mut self) -> Option<Vec<u8>>;
    fn outgoing(&mut self) -> Option<&mut [u8]>;
    fn submit(&mut self, length: usize);

    fn wireless(&mut self) -> Option<&mut dyn Wireless> {
        None
    }

    fn wireless_ref(&self) -> Option<&dyn Wireless> {
        None
    }
}

fn is_station(address: &Station) -> bool {
    address[0] & GROUP_BIT == 0 && address.iter().any(|&byte| byte != 0)
}

fn choose_station(candidates: impl IntoIterator<Item = Station>, fallback: Station) -> Station {
    candidates.into_iter().find(is_station).unwrap_or(fallback)
}

fn station_of(low: u32, high: u32) -> Station {
    let ([a, b, c, d], [e, f, ..]) = (low.to_le_bytes(), high.to_le_bytes());
    [a, b, c, d, e, f]
}

fn station_words([a, b, c, d, e, f]: Station) -> (u32, u32) {
    (u32::from_le_bytes([a, b, c, d]), u32::from_le_bytes([e, f, 0, 0]))
}
