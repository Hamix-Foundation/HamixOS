use hxposix::user::{self, User};

use crate::{accounts, tty};

const MIN_LENGTH: usize = 4;

pub fn choose(accepted: impl Fn(&str) -> Result<(), &'static str>) -> Option<String> {
    loop {
        let first = tty::ask_secret("New Password:")?;
        if let Err(reason) = accepted(&first) {
            println!("{reason}");
            continue;
        }
        if tty::ask_secret("Retype New Password:")? == first {
            return Some(first);
        }
        println!("Mismatch; try again, EOF to quit.");
    }
}

pub fn long_enough(password: &str) -> Result<(), &'static str> {
    match password.chars().count() < MIN_LENGTH {
        true => Err("Please enter a longer password."),
        false => Ok(()),
    }
}

pub fn store(name: &str, password: &str) -> Result<(), String> {
    let hash = user::new_password_hash(password).map_err(|e| format!("cannot hash the password: {}", e.describe()))?;
    accounts::set_password(name, &hash).map_err(|e| e.to_string())
}

pub fn renew_expired(u: &User) -> Result<(), String> {
    println!("Your password has expired. Choose a new one.");
    let accepted = |new: &str| match accounts::authenticate(u, new) {
        true => Err("The new password must differ from the old one."),
        false => long_enough(new),
    };
    let password = choose(accepted).ok_or("password unchanged")?;
    store(&u.name, &password)
}
