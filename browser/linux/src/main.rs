mod brush;
mod card;
mod chrome;
mod commands;
mod display;
mod engine;
mod field;
mod finder;
mod frame;
mod icons;
mod keyboard;
mod memory;
mod menu;
mod picker;
mod pipes;
mod player;
mod roles;
mod sheet;
mod shelf;
mod socket;
mod theme;
mod training;
mod window;

use std::process::ExitCode;
use std::sync::mpsc;

use nook_browser_core::{START, resolve};

pub enum Event {
    Descriptor(std::os::fd::OwnedFd),
    Display(u32, u16, Vec<u8>),
    Input(display::Input),
    Page,
    Gone,
}

fn run() -> std::io::Result<()> {
    let faces = roles::faces().ok_or(std::io::ErrorKind::InvalidData)?;
    let (sender, events) = mpsc::channel();
    let url = std::env::args().nth(1).map_or_else(|| START.into(), |a| resolve(&a));
    window::Window::new(faces, sender)?.run(&events, &url)
}

fn main() -> ExitCode {
    if let Some(code) = roles::run() {
        return code;
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nook-browser-linux: {e}");
            ExitCode::FAILURE
        }
    }
}
