use core::fmt;

use hxdisplay::WindowError;
use hxproto::vfs;
use nook_ui::session::SpawnError;

#[derive(Debug)]
pub enum BrowserError {
    NoService,
    NoMemory,
    NoFonts,
    Window(WindowError),
    Pipe(vfs::Error),
    Spawn(SpawnError),
}

impl From<WindowError> for BrowserError {
    fn from(e: WindowError) -> Self {
        Self::Window(e)
    }
}

impl From<vfs::Error> for BrowserError {
    fn from(e: vfs::Error) -> Self {
        Self::Pipe(e)
    }
}

impl fmt::Display for BrowserError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::NoService => write!(f, "a system service is missing"),
            Self::NoMemory => write!(f, "out of memory"),
            Self::NoFonts => write!(f, "the fonts cannot be loaded"),
            Self::Window(e) => write!(f, "window error: {e:?}"),
            Self::Pipe(e) => write!(f, "pipe error: {e:?}"),
            Self::Spawn(e) => write!(f, "{e}"),
        }
    }
}
