mod chrome;
mod display;
mod engine;
mod player;
mod socket;
mod window;

use std::process::ExitCode;
use std::sync::mpsc;

use nook_browser_core::{START, resolve};
use nook_scene::Typefaces;

const SANS: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSans-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSans-Bold.ttf");
const MONO: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSansMono-Regular.ttf");

pub enum Event {
    Display(u32, u16, Vec<u8>),
    Input(display::Input),
    Page,
    Gone,
}

fn faces() -> Option<&'static Typefaces<'static>> {
    Some(Box::leak(Box::new(Typefaces::parse(SANS, BOLD, MONO)?)))
}

fn run() -> std::io::Result<()> {
    let faces = faces().ok_or(std::io::ErrorKind::InvalidData)?;
    let (sender, events) = mpsc::channel();
    let url = std::env::args().nth(1).map_or_else(|| START.into(), |a| resolve(&a));
    window::Window::new(faces, sender)?.run(&events, &url)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nook-window: {e}");
            ExitCode::FAILURE
        }
    }
}
