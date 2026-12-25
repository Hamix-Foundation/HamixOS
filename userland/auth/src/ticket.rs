use std::io::{ErrorKind, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

use hxposix::{fd, process, system, terminal};

const DIRECTORY: &str = "/var/run/doas";
const DIRECTORY_MODE: u32 = 0o700;
const TICKET_MODE: u32 = 0o600;
const PERMISSIONS: u32 = 0o777;
const LIFETIME_MS: u64 = 5 * 60 * 1000;

pub struct Ticket {
    path: PathBuf,
}

fn trusted_directory() -> bool {
    match std::fs::DirBuilder::new().mode(DIRECTORY_MODE).create(DIRECTORY) {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => return false,
        _ => {}
    }
    std::fs::symlink_metadata(DIRECTORY)
        .is_ok_and(|m| m.is_dir() && m.uid() == 0 && m.mode() & PERMISSIONS == DIRECTORY_MODE)
}

impl Ticket {
    pub fn of_session(uid: u32) -> Option<Self> {
        if !terminal::is_terminal(fd::STDIN) || !trusted_directory() {
            return None;
        }
        let session = process::session().ok()?;
        let input = std::io::stdin().as_fd().try_clone_to_owned().ok()?;
        let terminal = std::fs::File::from(input).metadata().ok()?;
        let name = format!("{uid}.{session}.{}.{}", terminal.dev(), terminal.ino());
        Some(Self {
            path: PathBuf::from(DIRECTORY).join(name),
        })
    }

    pub fn is_valid(&self) -> bool {
        let expiry = std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|text| text.trim_end().parse::<u64>().ok());
        match (expiry, system::uptime_ms()) {
            (Some(expiry), Ok(now)) => expiry > now && expiry - now <= LIFETIME_MS,
            _ => false,
        }
    }

    pub fn renew(&self) {
        let Ok(now) = system::uptime_ms() else {
            return;
        };
        let _ = std::fs::remove_file(&self.path);
        let written = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(TICKET_MODE)
            .open(&self.path)
            .and_then(|mut file| writeln!(file, "{}", now + LIFETIME_MS));
        if written.is_err() {
            self.revoke();
        }
    }

    pub fn revoke(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
