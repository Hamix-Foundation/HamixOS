use std::io::Write;

use hxposix::{swap, user};

use crate::accounts::{self, AccountError};
use crate::database::{self, Account, NEVER};
use crate::{home, password, tty};

const PENDING_MARK: &str = "/etc/setup-pending";
const HOST_NAME_FILE: &str = "/etc/hostname";
const DEFAULT_HOST_NAME: &str = "hamixos";
const LONGEST_HOST_NAME: usize = 63;
const FIRST_PERSON: u32 = 1000;
const NOBODY: u32 = 65534;
const ADMINISTRATORS: &str = "wheel";
const LEAST_SWAP: u64 = 64;
const MOST_SWAP_OFFERED: u64 = 4096;
const COMPRESSED_SHARE: u64 = 4;
const SHELL: &str = "/bin/hxsh";
const WELCOME: &str = "
Welcome to HamixOS

This is the first start: no account exists yet, so no password is asked.
Create your account now. It may run administrator commands through doas.
From then on the system asks for its password.
";

fn is_person(account: &Account) -> bool {
    (FIRST_PERSON..NOBODY).contains(&account.uid) && account.password.starts_with('$')
}

fn has_person() -> Result<bool, AccountError> {
    Ok(accounts::read()?.accounts().any(is_person))
}

pub fn is_pending() -> bool {
    if !std::path::Path::new(PENDING_MARK).exists() {
        return false;
    }
    match has_person() {
        Ok(true) => {
            finish();
            false
        }
        Ok(false) => true,
        Err(e) => {
            eprintln!("setup: {e}");
            false
        }
    }
}

fn finish() {
    if let Err(e) = std::fs::remove_file(PENDING_MARK) {
        eprintln!("setup: cannot remove {PENDING_MARK}: {e}");
    }
}

fn valid_host_name(name: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
    !name.is_empty()
        && name.len() <= LONGEST_HOST_NAME
        && name.chars().all(is_plain)
        && !name.starts_with('-')
        && !name.ends_with('-')
}

fn ask_host_name() -> Option<String> {
    loop {
        let answer = tty::ask(&format!("Computer name [{DEFAULT_HOST_NAME}]: "))?;
        match answer.trim() {
            "" => return Some(DEFAULT_HOST_NAME.to_string()),
            name if valid_host_name(name) => return Some(name.to_string()),
            _ => println!("Use letters, digits and - between them, up to {LONGEST_HOST_NAME} characters."),
        }
    }
}

fn save_host_name(name: &str) -> std::io::Result<()> {
    let mut file = std::fs::File::create(HOST_NAME_FILE)?;
    writeln!(file, "{name}")?;
    file.sync_all()
}

fn ask_user_name() -> Option<String> {
    loop {
        let name = tty::ask("User name: ")?;
        if let Err(e) = database::valid_name(&name) {
            println!("{e}");
            continue;
        }
        match accounts::read() {
            Ok(known) if known.account(&name).is_ok() || known.group(&name).is_ok() => {
                println!("{name} is a system name, choose another.");
            }
            _ => return Some(name),
        }
    }
}

fn create(name: &str, secret: &str) -> Result<(), String> {
    let hash = user::new_password_hash(secret).map_err(|e| format!("cannot hash the password: {}", e.describe()))?;
    let uid = accounts::read().map_err(|e| e.to_string())?;
    let uid = match uid.uid_is_free(FIRST_PERSON) && uid.gid_is_free(FIRST_PERSON) {
        true => FIRST_PERSON,
        false => uid.next_uid().map_err(|e| e.to_string())?,
    };
    let account = Account {
        name: name.to_string(),
        password: hash,
        uid,
        gid: uid,
        class: String::new(),
        change: NEVER.to_string(),
        expire: NEVER.to_string(),
        gecos: name.to_string(),
        home: home::path_of(name),
        shell: SHELL.to_string(),
    };
    home::create(&account).map_err(|e| format!("cannot create {}: {e}", account.home))?;
    accounts::change(|database| {
        let gid = database.add_login_group(name, uid)?;
        database.add_account(Account { gid, ..account })?;
        database.set_extra_groups(name, &[ADMINISTRATORS.to_string()])
    })
    .map_err(|e| e.to_string())
}

fn offered_swap(room: u64) -> u64 {
    let memory = swap::usage().map_or(MOST_SWAP_OFFERED, |usage| (usage.memory_limit >> 20) * COMPRESSED_SHARE);
    memory.clamp(LEAST_SWAP, MOST_SWAP_OFFERED).min(room)
}

fn ask_swap_size(room: u64) -> Option<u64> {
    let offered = offered_swap(room);
    println!("Swap is encrypted disk space that the system uses only when memory runs out.");
    loop {
        let answer = tty::ask(&format!("Swap size in MiB, 0 for none [{offered}]: "))?;
        match answer.trim() {
            "" => return Some(offered),
            text => match text.parse() {
                Ok(size) if size == 0 || (LEAST_SWAP..=room).contains(&size) => return Some(size),
                _ => println!("Use 0 or a number from {LEAST_SWAP} to {room}."),
            },
        }
    }
}

fn set_up_swap() -> Option<()> {
    let room = swap::room().unwrap_or(0);
    if room < LEAST_SWAP {
        return Some(());
    }
    let size = ask_swap_size(room)?;
    match size {
        0 => {}
        size => match swap::create(size) {
            Ok(()) => println!("Swap of {size} MiB is ready."),
            Err(e) => println!("The swap is not created: {}", e.describe()),
        },
    }
    Some(())
}

pub fn run() -> Option<String> {
    println!("{WELCOME}");
    let host = ask_host_name()?;
    let applied = save_host_name(&host).map_err(|e| e.to_string());
    if let Err(e) = applied.and_then(|()| hxposix::system::set_host_name(&host).map_err(|e| e.describe())) {
        println!("The computer name is not set: {e}");
    }
    set_up_swap()?;
    let name = ask_user_name()?;
    let secret = password::choose(password::long_enough)?;
    match create(&name, &secret) {
        Ok(()) => {
            finish();
            Some(name)
        }
        Err(e) => {
            println!("The account is not created: {e}");
            None
        }
    }
}
