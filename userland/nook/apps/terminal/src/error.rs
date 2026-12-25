use alloc::string::String;

use hxdisplay::WindowError;
use hxproto::vfs;
use nook_ui::session::SpawnError;

pub enum TerminalError {
    Window(WindowError),
    NoService,
    Pty(vfs::Error),
    NoShell(String),
    Spawn(SpawnError),
}
impl core::fmt::Display for TerminalError {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Self::Window(e) => write!(f, "display: {e:?}"),
            Self::NoService => write!(f, "no system services"),
            Self::Pty(e) => write!(f, "cannot open a pseudo-terminal: {e:?}"),
            Self::NoShell(program) => write!(f, "{program} not found"),
            Self::Spawn(e) => write!(f, "{e}"),
        }
    }
}

impl From<WindowError> for TerminalError {
    fn from(e: WindowError) -> Self {
        Self::Window(e)
    }
}

impl From<vfs::Error> for TerminalError {
    fn from(e: vfs::Error) -> Self {
        Self::Pty(e)
    }
}
