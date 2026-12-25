use alloc::string::String;
use alloc::vec::Vec;

use hxproto::vfs::{self, READY_READ};
use hxproto::{Bytes, Cap};
use hxrt::ipc::Notification;
use hxrt::println;
use hxrt::sys::abi::CPtr;
use nook_ui::app::{resolve_program, vfs_root};
use nook_ui::desktop::Entry;
use nook_ui::session::{Child, Launch, Session, SpawnError};

const TERMINAL: &str = "/bin/nook-terminal";
const TERMINAL_COMMAND: &str = "-e";
const HOME: &str = "HOME=";
const WAYLAND: &str = "/bin/hxwayland";
const WAYLAND_SOCKET_MODE: u16 = 0o600;
const WAYLAND_BACKLOG: u32 = 16;
pub const WAYLAND_WAKER_BIT: u32 = 1;

#[derive(Debug)]
pub enum LaunchError {
    NoProcessServer,
    NotFound(String),
    Spawn(SpawnError),
}

impl core::fmt::Display for LaunchError {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Self::NoProcessServer => write!(f, "no process server"),
            Self::NotFound(program) => write!(f, "{program} not found"),
            Self::Spawn(e) => write!(f, "{e}"),
        }
    }
}

pub struct Launcher {
    session: Option<Session>,
    children: Vec<Child>,
    wayland: Option<Wayland>,
}

struct Wayland {
    listener: vfs::Client,
    waker: Notification,
    armed: bool,
    served_by: Option<u64>,
}

fn command_of(entry: &Entry) -> Vec<String> {
    match entry.terminal {
        true => [String::from(TERMINAL), String::from(TERMINAL_COMMAND)]
            .into_iter()
            .chain(entry.exec.iter().cloned())
            .collect(),
        false => entry.exec.clone(),
    }
}

impl Launcher {
    pub fn new() -> Self {
        Self {
            session: Session::connect(),
            children: Vec::new(),
            wayland: None,
        }
    }

    pub fn home(&self) -> Option<String> {
        let session = self.session.as_ref()?;
        let environment = session.environment(&[]);
        environment.iter().find_map(|e| e.strip_prefix(HOME)).map(String::from)
    }

    pub fn listen_for_wayland(&mut self, waker: Notification) {
        let Some(runtime) = self.session.as_ref().and_then(Session::prepare_runtime) else {
            println!("nook: no runtime directory, Wayland stays off");
            return;
        };
        let path = alloc::format!("{runtime}/{}", Session::WAYLAND_DISPLAY);
        match wayland_listener(&path) {
            Some(listener) => {
                println!("nook: waiting for Wayland clients on {path}");
                self.wayland = Some(Wayland {
                    listener,
                    waker,
                    armed: false,
                    served_by: None,
                });
            }
            None => println!("nook: cannot listen on {path}, Wayland stays off"),
        }
    }

    pub fn wayland_fired(&mut self, badges: usize) {
        if let Some(wayland) = &mut self.wayland
            && badges & 1 << WAYLAND_WAKER_BIT != 0
        {
            wayland.armed = false;
        }
    }

    pub fn watch_wayland(&mut self) {
        let Some(wayland) = &mut self.wayland else {
            return;
        };
        if wayland.served_by.is_some() || wayland.armed {
            return;
        }
        let ready = wayland.listener.poll(READY_READ, Some(Cap::Slot(wayland.waker.0)));
        if ready.unwrap_or(READY_READ) == 0 {
            wayland.armed = true;
            return;
        }
        let stdio = [Some(wayland.listener.endpoint().0), None, None];
        match self.spawn(&[String::from(WAYLAND)], None, stdio) {
            Ok(pid) => {
                if let Some(w) = &mut self.wayland {
                    w.served_by = Some(pid);
                }
            }
            Err(e) => {
                println!("nook: cannot start {WAYLAND}: {e}, Wayland stays off");
                if let Some(w) = self.wayland.take() {
                    let _ = w.listener.release();
                }
            }
        }
    }

    pub fn start(&mut self, entry: &Entry) -> Result<u64, LaunchError> {
        self.run(&command_of(entry), None)
    }

    pub fn run(&mut self, command: &[String], directory: Option<&str>) -> Result<u64, LaunchError> {
        self.spawn(command, directory, [None; 3])
    }

    fn spawn(
        &mut self,
        command: &[String],
        directory: Option<&str>,
        stdio: [Option<CPtr>; 3],
    ) -> Result<u64, LaunchError> {
        let session = self.session.as_ref().ok_or(LaunchError::NoProcessServer)?;
        let program = command.first().ok_or_else(|| LaunchError::NotFound(String::new()))?;
        let path = resolve_program(program).ok_or_else(|| LaunchError::NotFound(program.clone()))?;
        let environment = session.environment(&[]);
        let home = environment.iter().find_map(|e| e.strip_prefix(HOME));
        let launch = Launch {
            path: &path,
            argv: command,
            environment: &environment,
            directory: directory.or(home),
            stdio,
        };
        let child = session.spawn(&launch).map_err(LaunchError::Spawn)?;
        let pid = child.pid;
        self.children.push(child);
        println!("nook: started {path} as {pid}");
        Ok(pid)
    }

    pub fn reap(&mut self) {
        if let Some(session) = &self.session {
            for exit in session.reap(&mut self.children) {
                println!("nook: process {} exited with {}", exit.pid, exit.code);
                if let Some(w) = &mut self.wayland
                    && w.served_by == Some(exit.pid)
                {
                    w.served_by = None;
                }
            }
        }
    }
}

fn wayland_listener(path: &str) -> Option<vfs::Client> {
    let root = vfs_root()?;
    let wire = Bytes::<{ vfs::PATH_BYTES }>::from_slice(path.as_bytes())?;
    let _ = root.remove(wire, false);
    let listener = root.open_socket().ok()?;
    let bound = root
        .bind_socket(Cap::Slot(listener.endpoint().0), wire, WAYLAND_SOCKET_MODE)
        .and_then(|()| listener.listen(WAYLAND_BACKLOG));
    match bound {
        Ok(()) => Some(listener),
        Err(_) => {
            let _ = listener.release();
            None
        }
    }
}
