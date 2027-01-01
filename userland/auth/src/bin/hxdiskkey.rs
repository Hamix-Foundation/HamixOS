use hxauth::{fail, password, tty};
use hxposix::bootslot::{self, Keyhole};
use hxposix::{confine, process, random, user};
use hxvault::{
    Lock, LockError, MasterKey, PasswordError, RECOVERY_COST, TYPICAL_COST, check_password, recovery_secret,
    recovery_text,
};

const PROGRAM: &str = "diskkey";
const PROMISES: &str = "stdio rpath tty disklabel";
const USAGE: &str = "usage: diskkey status | password | recovery | forget-recovery";

fn give_up(reason: &str) -> ! {
    fail(PROGRAM, reason)
}

fn describe(e: LockError) -> &'static str {
    match e {
        LockError::NotLock => "the disk lock is damaged",
        LockError::BadCost => "the disk lock asks for too much work",
        LockError::NoMemory => "not enough memory to check the password",
        LockError::WrongPassword => "wrong password",
    }
}

fn refusal(e: PasswordError) -> &'static str {
    match e {
        PasswordError::TooShort => "Use at least 8 characters.",
        PasswordError::TooLong => "Use at most 128 characters.",
        PasswordError::NotTypable => {
            "Use only English letters, digits and signs: other keyboard layouts do not work at startup."
        }
    }
}

fn lock_in(keyhole: Keyhole) -> Option<Lock> {
    let bytes = bootslot::read_lock(keyhole).unwrap_or_else(|e| give_up(&e.describe()))?;
    Some(Lock::decode(&bytes).unwrap_or_else(|e| give_up(describe(e))))
}

fn password_lock() -> Lock {
    lock_in(Keyhole::Password).unwrap_or_else(|| give_up("the system disk is not encrypted"))
}

fn open(lock: &Lock) -> MasterKey {
    let typed = tty::ask_secret("Disk password or recovery key:").unwrap_or_else(|| give_up("nothing was changed"));
    let spare = recovery_secret(typed.as_bytes()).zip(lock_in(Keyhole::Recovery));
    if let Some(master) = spare.and_then(|(secret, lock)| lock.open(&secret).ok()) {
        return master;
    }
    lock.open(typed.as_bytes()).unwrap_or_else(|e| give_up(describe(e)))
}

fn install(keyhole: Keyhole, old: &Lock, master: &MasterKey, secret: &[u8]) {
    let cost = match keyhole {
        Keyhole::Password => TYPICAL_COST,
        Keyhole::Recovery => RECOVERY_COST,
    };
    let salt = random::bytes().unwrap_or_else(|e| give_up(&e.describe()));
    let lock = Lock::create(old.uuid(), master, secret, &salt, cost).unwrap_or_else(|e| give_up(describe(e)));
    if lock.open(secret).as_ref() != Ok(master) {
        give_up("the new lock does not open, nothing was changed");
    }
    bootslot::write_lock(keyhole, lock.bytes()).unwrap_or_else(|e| give_up(&e.describe()));
}

fn change_password() {
    let lock = password_lock();
    let master = open(&lock);
    let accepted = |new: &str| check_password(new).map_err(refusal);
    let new = password::choose(accepted).unwrap_or_else(|| give_up("nothing was changed"));
    install(Keyhole::Password, &lock, &master, new.as_bytes());
    println!("The disk password is changed.");
}

fn make_recovery_key() {
    let lock = password_lock();
    let master = open(&lock);
    let seed = random::bytes().unwrap_or_else(|e| give_up(&e.describe()));
    let text = recovery_text(&seed);
    let secret = recovery_secret(text.as_bytes()).unwrap_or_else(|| give_up("cannot make a recovery key"));
    install(Keyhole::Recovery, &lock, &master, &secret);
    println!("Recovery key: {text}");
    println!("Write it down and keep it away from this computer. It opens the disk instead of the password.");
    println!("An older recovery key no longer works.");
}

fn forget_recovery_key() {
    let lock = password_lock();
    open(&lock);
    bootslot::erase_recovery_lock().unwrap_or_else(|e| give_up(&e.describe()));
    println!("The recovery key no longer works.");
}

fn status() {
    password_lock();
    println!("The system disk is encrypted.");
    println!(
        "Recovery key: {}",
        match lock_in(Keyhole::Recovery) {
            Some(_) => "yes",
            None => "no",
        }
    );
}

fn main() {
    let args = process::arguments();
    if let Err(e) = confine::pledge(PROMISES) {
        give_up(&format!("cannot give up privileges: {}", e.describe()));
    }
    let action = match args.get(1..).unwrap_or_default() {
        [word] => match word.as_str() {
            "status" => status,
            "password" => change_password,
            "recovery" => make_recovery_key,
            "forget-recovery" => forget_recovery_key,
            _ => give_up(USAGE),
        },
        _ => give_up(USAGE),
    };
    if user::uid() != 0 {
        give_up("only root can do this");
    }
    action();
}
