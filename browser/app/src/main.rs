#![no_std]
#![no_main]

extern crate alloc;

mod browser;
mod chrome;
mod engine;
mod error;
mod menus;
mod rolling;
mod store;
mod tabs;
mod transfer;
mod view;

use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::Connection;
use hxrt::println;
use hxweb_scene::Typefaces;
use nook_ui::app::read_bytes;
use nook_ui::session::{Launch, Session};

use browser::Browser;
use error::BrowserError;

hxrt::main!(main);

const SANS: &str = "/usr/share/fonts/noto/NotoSans-Regular.ttf";
const BOLD: &str = "/usr/share/fonts/noto/NotoSans-Bold.ttf";
const MONO: &str = "/usr/share/fonts/noto/NotoSansMono-Regular.ttf";
const NAME: &str = "nook-browser";
const WAYLAND_FLAG: &str = "--wayland";
const WAYLAND_BROWSER: &str = "/usr/libexec/nook-browser-wayland";

fn arguments() -> impl Iterator<Item = String> {
    hxrt::args()
        .filter_map(|a| core::str::from_utf8(a).ok())
        .map(String::from)
}

fn become_wayland(session: &Session) -> BrowserError {
    let pages = arguments().skip(1).filter(|a| a != WAYLAND_FLAG);
    let argv: Vec<String> = core::iter::once(String::from(NAME)).chain(pages).collect();
    let launch = Launch {
        path: WAYLAND_BROWSER,
        argv: &argv,
        environment: &session.environment(&[]),
        directory: None,
        stdio: [None; 3],
    };
    BrowserError::Spawn(session.become_program(&launch))
}

fn run() -> Result<(), BrowserError> {
    let session = Session::connect().ok_or(BrowserError::NoService)?;
    if arguments().any(|a| a == WAYLAND_FLAG) {
        return Err(become_wayland(&session));
    }
    hxproto::proc::grow_from_parent();
    let connection = Connection::open()?;
    let load = |path: &str| read_bytes(path).ok_or(BrowserError::NoFonts);
    let (sans, bold, mono) = (load(SANS)?, load(BOLD)?, load(MONO)?);
    let faces = Typefaces::parse(&sans, &bold, &mono).ok_or(BrowserError::NoFonts)?;
    if let Ok(waker) = connection.waker() {
        session.watch(waker);
    }
    let asked = arguments().nth(1);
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
