#![forbid(unsafe_code)]

use std::io;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use hxlibc_link as _;
use hxweb_scene::Typefaces;
use nook_browser_wayland::{Helper, Host, hamixos_look};

const PAGE: &str = "/usr/libexec/hxweb-page";
const MEDIA: &str = "/usr/libexec/hxweb-media";
const FILES: &str = "nook-files";
const SANS: &str = "/usr/share/fonts/noto/NotoSans-Regular.ttf";
const BOLD: &str = "/usr/share/fonts/noto/NotoSans-Bold.ttf";
const MONO: &str = "/usr/share/fonts/noto/NotoSansMono-Regular.ttf";

fn font(path: &str) -> io::Result<&'static [u8]> {
    std::fs::read(path).map(|bytes| &*bytes.leak())
}

fn helper(helper: Helper) -> Option<PathBuf> {
    match helper {
        Helper::Media => Some(PathBuf::from(MEDIA)).filter(|p| p.is_file()),
        Helper::Gpu => None,
    }
}

fn run() -> io::Result<()> {
    let faces = Typefaces::parse(font(SANS)?, font(BOLD)?, font(MONO)?).ok_or(io::ErrorKind::InvalidData)?;
    let host = Host {
        faces: Box::leak(Box::new(faces)),
        connections: "hxweb-tls, written in Rust",
        page: || Command::new(PAGE),
        helper,
        opener: FILES,
        look: Some(hamixos_look),
    };
    nook_browser_wayland::run(host, std::env::args().nth(1).as_deref())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nook-browser: {e}");
            ExitCode::FAILURE
        }
    }
}
