use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxproto::proc::{self, ANY_CHILD, Exit, LAUNCH_BYTES, SAME_GROUP, STAGE_BYTES};
use hxproto::{Bytes, Cap, vfs};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::sys::abi::CPtr;

use crate::app::{config_value, read_file, vfs_root};
use crate::zones::{ZONE_KEY, Zone};

const PASSWD: &str = "/etc/passwd";
const DEFAULT_SHELL: &str = "/bin/hxsh";
const ROOT_PATH: &str = "/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/bin";
const USER_PATH: &str = "/bin:/usr/bin:/usr/local/bin";
const RUNTIME_BASE: &str = "/tmp/runtime-";
const RUNTIME_MODE: u16 = 0o700;
const RUNTIME_VARIABLE: &str = "XDG_RUNTIME_DIR";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub uid: u32,
    pub name: String,
    pub home: String,
    pub shell: String,
}

#[derive(Debug)]
pub enum SpawnError {
    TooLong,
    Stage(proc::Error),
    Spawn(proc::Error),
}

impl core::fmt::Display for SpawnError {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Self::TooLong => write!(f, "command too long"),
            Self::Stage(e) | Self::Spawn(e) => write!(f, "spawn failed: {e:?}"),
        }
    }
}

pub struct Launch<'a> {
    pub path: &'a str,
    pub argv: &'a [String],
    pub environment: &'a [String],
    pub directory: Option<&'a str>,
    pub stdio: [Option<CPtr>; 3],
}

pub struct Child {
    pub pid: u64,
    lent: Vec<vfs::Client>,
}

impl Child {
    pub fn lend(&mut self, stream: vfs::Client) {
        self.lent.push(stream);
    }
}

fn variable(name: &str) -> Option<String> {
    hxrt::environment().find_map(|entry| {
        let (key, value) = core::str::from_utf8(entry).ok()?.split_once('=')?;
        (key == name && !value.is_empty()).then(|| String::from(value))
    })
}

fn account_line(line: &str, uid: u32) -> Option<Account> {
    let fields: Vec<&str> = line.split(':').collect();
    let [name, _, id, _, _, home, shell] = fields.as_slice() else {
        return None;
    };
    (id.parse::<u32>().ok()? == uid).then(|| Account {
        uid,
        name: String::from(*name),
        home: String::from(*home),
        shell: match shell.is_empty() {
            true => String::from(DEFAULT_SHELL),
            false => String::from(*shell),
        },
    })
}

fn set(environment: &mut Vec<String>, key: &str, value: &str, replace: bool) {
    let prefix = format!("{key}=");
    let present = environment.iter().position(|e| e.starts_with(&prefix));
    match (present, replace) {
        (Some(_), false) => {}
        (Some(i), true) => environment[i] = format!("{prefix}{value}"),
        (None, _) => environment.push(format!("{prefix}{value}")),
    }
}

pub struct Session {
    proc: proc::Client,
}

pub fn processor_name() -> Option<String> {
    let system = proc::Client::connect(Endpoint(hxrt::start_info()?.parent))
        .ok()?
        .system()
        .ok()?;
    let name = String::from_utf8_lossy(system.model.as_slice());
    (!name.trim().is_empty()).then(|| name.trim().into())
}

impl Session {
    pub fn connect() -> Option<Self> {
        let proc = proc::Client::connect(Endpoint(hxrt::start_info()?.parent)).ok()?;
        Some(Self { proc })
    }

    pub fn account(&self) -> Option<Account> {
        let uid = self.proc.credentials().ok()?.uid;
        read_file(PASSWD)?.lines().find_map(|line| account_line(line, uid))
    }

    pub const WAYLAND_DISPLAY: &'static str = "wayland-0";

    pub fn runtime_dir(&self) -> Option<String> {
        let uid = self.proc.credentials().ok()?.uid;
        let root = vfs_root()?;
        let assigned = variable(RUNTIME_VARIABLE).filter(|path| root.is_private_directory(path, uid));
        Some(assigned.unwrap_or_else(|| format!("{RUNTIME_BASE}{uid}")))
    }

    pub fn prepare_runtime(&self) -> Option<String> {
        let path = self.runtime_dir()?;
        let wire = Bytes::<{ vfs::PATH_BYTES }>::from_slice(path.as_bytes())?;
        let root = vfs_root()?;
        match root.make_dir(wire, RUNTIME_MODE) {
            Ok(()) | Err(vfs::Error::Exists) => {}
            Err(_) => return None,
        }
        let uid = self.proc.credentials().ok()?.uid;
        root.is_private_directory(&path, uid).then_some(path)
    }

    pub fn environment(&self, overrides: &[(&str, &str)]) -> Vec<String> {
        let mut environment: Vec<String> = hxrt::environment()
            .filter_map(|e| core::str::from_utf8(e).ok())
            .filter(|e| e.contains('='))
            .map(String::from)
            .collect();
        let account = self.account();
        if let Some(a) = &account {
            set(&mut environment, "HOME", &a.home, false);
            set(&mut environment, "SHELL", &a.shell, false);
            set(&mut environment, "USER", &a.name, false);
            set(&mut environment, "LOGNAME", &a.name, false);
        }
        let path = match account.map(|a| a.uid) {
            Some(0) => ROOT_PATH,
            _ => USER_PATH,
        };
        set(&mut environment, "PATH", path, false);
        if let Some(runtime) = self.runtime_dir() {
            set(&mut environment, RUNTIME_VARIABLE, &runtime, true);
        }
        if let Some(zone) = config_value(ZONE_KEY).as_deref().and_then(Zone::named) {
            set(&mut environment, "TZ", zone.rules, true);
        }
        set(&mut environment, "WAYLAND_DISPLAY", Self::WAYLAND_DISPLAY, false);
        for (key, value) in overrides {
            set(&mut environment, key, value, true);
        }
        environment
    }

    fn stage(&self, launch: &Launch) -> Result<(), SpawnError> {
        let mut staged = Vec::new();
        let path = core::iter::once(launch.path);
        let entries = launch.argv.iter().chain(launch.environment);
        for entry in path.chain(entries.map(AsRef::as_ref)) {
            staged.extend_from_slice(entry.as_bytes());
            staged.push(0);
        }
        if staged.len() > LAUNCH_BYTES {
            return Err(SpawnError::TooLong);
        }
        for (i, part) in staged.chunks(STAGE_BYTES).enumerate() {
            let part = Bytes::from_slice(part).ok_or(SpawnError::TooLong)?;
            self.proc.stage(part, i == 0).map_err(SpawnError::Stage)?;
        }
        Ok(())
    }

    pub fn become_program(&self, launch: &Launch) -> SpawnError {
        let replaced = self.stage(launch).and_then(|()| {
            let stdio = proc::STDIO.map(|name| hxrt::lookup(name).map(Cap::Slot));
            let argc = launch.argv.len() as u32;
            self.proc.replace(stdio, argc).map_err(SpawnError::Spawn)
        });
        match replaced {
            Ok(()) => hxrt::abort(),
            Err(e) => e,
        }
    }

    pub fn spawn(&self, launch: &Launch) -> Result<Child, SpawnError> {
        self.stage(launch)?;
        let directory = launch
            .directory
            .and_then(|d| vfs_root()?.open_path(d, vfs::SEARCH | vfs::DIRECTORY, 0).ok());
        if let Some(d) = &directory {
            self.proc
                .stage_directory(Cap::Slot(d.endpoint().0))
                .map_err(SpawnError::Stage)?;
        }
        let stdio = launch.stdio.map(|s| s.map(Cap::Slot));
        let argc = launch.argv.len() as u32;
        match self.proc.launch(stdio, SAME_GROUP, argc) {
            Ok(pid) => Ok(Child {
                pid,
                lent: directory.into_iter().collect(),
            }),
            Err(e) => {
                if let Some(d) = directory {
                    let _ = d.release();
                }
                Err(SpawnError::Spawn(e))
            }
        }
    }

    pub fn is_memory_low(&self) -> bool {
        self.proc.memory_state().is_ok_and(|s| s != proc::MEMORY_PLENTY)
    }

    pub fn watch(&self, waker: Notification) -> bool {
        self.proc.notify(Cap::Slot(waker.0)).is_ok()
    }

    pub fn reap(&self, children: &mut Vec<Child>) -> Vec<Exit> {
        let mut exits = Vec::new();
        while let Ok(Some(exit)) = self.proc.wait(ANY_CHILD) {
            if let Some(i) = children.iter().position(|c| c.pid == exit.pid) {
                let child = children.swap_remove(i);
                for lent in child.lent {
                    let _ = lent.release();
                }
            }
            exits.push(exit);
        }
        exits
    }
}
