#![no_std]
#![no_main]

extern crate alloc;

mod browser;
mod chrome;
mod engine;
mod error;
mod settings;
mod tabs;
mod transfer;
mod view;

use alloc::string::String;

use hxdisplay::Connection;
use hxrt::println;
use hxweb_scene::Typefaces;
use nook_ui::app::read_bytes;
use nook_ui::session::Session;

use browser::Browser;
use error::BrowserError;

hxrt::main!(main);

const SANS: &str = "/usr/share/fonts/noto/NotoSans-Regular.ttf";
const BOLD: &str = "/usr/share/fonts/noto/NotoSans-Bold.ttf";
const MONO: &str = "/usr/share/fonts/noto/NotoSansMono-Regular.ttf";

fn run() -> Result<(), BrowserError> {
    hxproto::proc::grow_from_parent();
    let connection = Connection::open()?;
    let session = Session::connect().ok_or(BrowserError::NoService)?;
    let load = |path: &str| read_bytes(path).ok_or(BrowserError::NoFonts);
    let (sans, bold, mono) = (load(SANS)?, load(BOLD)?, load(MONO)?);
    let faces = Typefaces::parse(&sans, &bold, &mono).ok_or(BrowserError::NoFonts)?;
    if let Ok(waker) = connection.waker() {
        session.watch(waker);
    }
    let asked = hxrt::args()
        .nth(1)
        .and_then(|a| core::str::from_utf8(a).ok())
        .map(String::from);
    Browser::open(&connection, &session, &faces)?.run(asked.as_deref())
}

fn main() -> i32 {
    match run() {
        Ok(()) => 0,
        Err(e) => {
            println!("nook-browser: {e}");
            1
        }
    }
}
