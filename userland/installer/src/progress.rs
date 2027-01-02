use std::fs::{self, File, Permissions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use hxinstall_plan::PROGRESS_FILE;
use hxposix::fd;

use crate::fault::{Fault, at};

const LOCK_FILE: &str = "/var/run/hxinstall.lock";
const PUBLIC_MODE: u32 = 0o644;
pub const WHOLE: u64 = 1000;

pub fn publish(path: &str, text: &str) -> Result<(), Fault> {
    let staged = format!("{path}.new");
    let (path, staged) = (Path::new(path), Path::new(&staged));
    fs::write(staged, text).map_err(at(staged))?;
    fs::set_permissions(staged, Permissions::from_mode(PUBLIC_MODE)).map_err(at(staged))?;
    fs::rename(staged, path).map_err(at(path))
}

pub struct Progress {
    _lock: File,
    shown: u64,
}

impl Progress {
    pub fn start() -> Result<Self, Fault> {
        let path = Path::new(LOCK_FILE);
        let lock = File::create(path).map_err(at(path))?;
        fd::try_lock_exclusive(lock.as_raw_fd()).map_err(|_| Fault::AlreadyRunning)?;
        Ok(Self { _lock: lock, shown: 0 })
    }

    pub fn show(&mut self, permille: u64, text: &str) {
        self.shown = permille;
        let _ = publish(PROGRESS_FILE, &format!("{permille} {text}\n"));
        println!("[{:3}%] {text}", permille / 10);
        let _ = std::io::stdout().flush();
    }

    pub fn advance(&mut self, permille: u64, text: &str) {
        if permille >= self.shown + 10 {
            self.show(permille, text);
        }
    }

    pub fn finish(&self) {
        let _ = publish(PROGRESS_FILE, "done\n");
    }
}

pub fn fail(fault: &Fault) {
    let _ = publish(PROGRESS_FILE, &format!("failed {fault}\n"));
}
