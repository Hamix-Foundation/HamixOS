use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::Duration;

use hxposix::user::User;
use hxposix::{fd, system, user};

use crate::accounts;
use crate::private::trusted_directory;

const DIRECTORY: &str = "/var/run/attempts";
const RECORD_MODE: u32 = 0o600;
const PAUSE_MS: u64 = 1_000;
const POLL: Duration = Duration::from_millis(50);

struct Turn {
    record: File,
}

impl Turn {
    fn take(caller: u32) -> Option<Self> {
        if !trusted_directory(DIRECTORY) {
            return None;
        }
        let record = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(RECORD_MODE)
            .open(PathBuf::from(DIRECTORY).join(caller.to_string()))
            .ok()?;
        while fd::try_lock_exclusive(record.as_raw_fd()).is_err() {
            std::thread::sleep(POLL);
        }
        Some(Self { record })
    }

    fn wait(&mut self) {
        let mut text = String::new();
        let allowed_at = match self.record.read_to_string(&mut text) {
            Ok(_) => text.trim_end().parse::<u64>().unwrap_or(0),
            Err(_) => 0,
        };
        let now = system::uptime_ms().unwrap_or(0);
        let left = allowed_at.saturating_sub(now).min(PAUSE_MS);
        std::thread::sleep(Duration::from_millis(left));
    }

    fn write(&mut self, allowed_at: u64) -> std::io::Result<()> {
        self.record.set_len(0)?;
        self.record.seek(SeekFrom::Start(0))?;
        writeln!(self.record, "{allowed_at}")
    }

    fn charge(&mut self) -> bool {
        let next = system::uptime_ms().map(|now| now + PAUSE_MS);
        next.is_ok_and(|next| self.write(next).is_ok())
    }
}

pub fn authenticate(target: &User, password: &str) -> bool {
    let mut turn = Turn::take(user::uid());
    let is_charged = turn.as_mut().is_some_and(|turn| {
        turn.wait();
        turn.charge()
    });
    if !is_charged {
        std::thread::sleep(Duration::from_millis(PAUSE_MS));
    }
    let accepted = accounts::authenticate(target, password);
    if accepted && let Some(turn) = &mut turn {
        let _ = turn.write(0);
    }
    accepted
}
