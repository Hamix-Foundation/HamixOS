use std::fs::File;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hxposix::fd;
use hxposix::user::{self, User};

use crate::database::{Database, Fault, NEVER};

pub const MASTER: &str = "/etc/master.passwd";
pub const PUBLIC: &str = "/etc/passwd";
const GROUPS: &str = "/etc/group";
const MASTER_MODE: u32 = 0o600;
const PUBLIC_MODE: u32 = 0o644;
const LOCKED_PREFIX: &str = "*";
const NO_LOGIN_SHELLS: [&str; 2] = ["/sbin/nologin", "/usr/sbin/nologin"];
pub const WHEEL: u32 = 0;

#[derive(Debug)]
pub enum AccountError {
    Read(std::io::Error),
    Write(std::io::Error),
    Refused(Fault),
    Busy,
}

impl std::fmt::Display for AccountError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Read(e) => write!(f, "cannot read {MASTER}: {e}"),
            Self::Write(e) => write!(f, "cannot update the password files: {e}"),
            Self::Refused(fault) => write!(f, "{fault}"),
            Self::Busy => write!(f, "the password file is busy"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Valid,
    PasswordExpired,
    AccountExpired,
}

fn passed(moment: i64, now: i64) -> bool {
    moment > 0 && now >= moment
}

fn standing_at(change: i64, expire: i64, now: i64) -> Standing {
    match (passed(expire, now), passed(change, now)) {
        (true, _) => Standing::AccountExpired,
        (_, true) => Standing::PasswordExpired,
        _ => Standing::Valid,
    }
}

pub fn standing(u: &User) -> Standing {
    standing_at(u.change, u.expire, now())
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs().cast_signed())
}

pub fn locked(u: &User) -> bool {
    u.password.starts_with(LOCKED_PREFIX)
}

pub fn may_log_in(u: &User) -> bool {
    !NO_LOGIN_SHELLS.contains(&u.shell.as_str())
}

pub fn authenticate(u: &User, password: &str) -> bool {
    if locked(u) {
        user::refuse_password(password);
        return false;
    }
    user::password_matches(password, &u.password)
}

pub fn authenticated(found: Option<User>, password: &str) -> Option<User> {
    if found.is_none() {
        user::refuse_password(password);
    }
    found.filter(|u| authenticate(u, password))
}

pub fn needs_password(u: &User) -> bool {
    !u.password.is_empty()
}

pub fn in_wheel(name: &str) -> bool {
    user::all_groups_of(name).contains(&WHEEL)
}

fn replace(path: &str, text: &str, mode: u32) -> std::io::Result<()> {
    let staged = format!("{path}.new");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(&staged)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&staged, path)
}

const LOCK_ATTEMPTS: usize = 50;
const LOCK_PAUSE: Duration = Duration::from_millis(100);

fn lock_master() -> Result<File, AccountError> {
    for _ in 0..LOCK_ATTEMPTS {
        let file = File::open(MASTER).map_err(AccountError::Read)?;
        if fd::try_lock_exclusive(file.as_raw_fd()).is_err() {
            std::thread::sleep(LOCK_PAUSE);
            continue;
        }
        let locked = file.metadata().map_err(AccountError::Read)?;
        let current = std::fs::metadata(MASTER).map_err(AccountError::Read)?;
        if locked.dev() == current.dev() && locked.ino() == current.ino() {
            return Ok(file);
        }
    }
    Err(AccountError::Busy)
}

pub fn read() -> Result<Database, AccountError> {
    let master = std::fs::read_to_string(MASTER).map_err(AccountError::Read)?;
    let groups = std::fs::read_to_string(GROUPS).map_err(AccountError::Read)?;
    Database::parse(&master, &groups).map_err(AccountError::Refused)
}

pub fn change<T>(edit: impl FnOnce(&mut Database) -> Result<T, Fault>) -> Result<T, AccountError> {
    let _lock = lock_master()?;
    let mut database = read()?;
    let groups_before = database.group_text();
    let outcome = edit(&mut database).map_err(AccountError::Refused)?;
    let groups = database.group_text();
    if groups != groups_before {
        replace(GROUPS, &groups, PUBLIC_MODE).map_err(AccountError::Write)?;
    }
    replace(MASTER, &database.master_text(), MASTER_MODE).map_err(AccountError::Write)?;
    replace(PUBLIC, &database.public_text(), PUBLIC_MODE).map_err(AccountError::Write)?;
    Ok(outcome)
}

pub fn set_password(name: &str, hash: &str) -> Result<(), AccountError> {
    change(|database| {
        let account = database.account_mut(name)?;
        account.password = hash.to_string();
        account.change = NEVER.to_string();
        Ok(())
    })
}
