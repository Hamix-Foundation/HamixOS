mod brush;
mod card;
mod chrome;
mod commands;
mod display;
mod engine;
mod field;
mod finder;
mod frame;
mod host;
mod icons;
mod keyboard;
mod memory;
mod menu;
mod picker;
pub mod pipes;
mod player;
mod sheet;
mod shelf;
mod socket;
mod system;
mod theme;
mod window;

use std::io;
use std::os::fd::OwnedFd;
use std::sync::mpsc;

use nook_browser_core::{START, resolve};

pub use engine::Engine;
pub use host::{Helper, Host};
pub use system::hamixos_look;

pub enum Event {
    Descriptor(OwnedFd),
    Display(u32, u16, Vec<u8>),
    Input(display::Input),
    Page,
    Look,
    Gone,
}

pub fn run(host: Host, address: Option<&str>) -> io::Result<()> {
    let (sender, events) = mpsc::channel();
    let url = address.map_or_else(|| START.into(), resolve);
    window::Window::new(host, sender)?.run(&events, &url)
}
