use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::time::Duration;

use hxauth::accounts::Standing;
use hxauth::greeter::Ending;
use hxauth::mode::{DESKTOP, Mode};
use hxauth::{accounts, greeter, password, session, setup, tty};
use hxposix::system::{Severity, ask_init, log_authentication};
use hxposix::{confine, fd, process, terminal, user};

const LOGIN: &str = "/bin/login";
const ISSUE: &str = "/etc/issue";
const DEFAULT_ISSUE: &str = "\nHamixOS\n\n";
const ATTEMPTS: usize = 5;
const AUTOLOGIN_MARK: &str = "/var/run/autologin";
const PRIVATE_FILE: u32 = 0o600;
const PROMISES: &str = "stdio rpath wpath cpath fattr chown flock getpw tty unix id proc exec";
const FAILURE_DELAY: Duration = Duration::from_secs(1);

fn first_session_since_boot() -> bool {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(PRIVATE_FILE)
        .open(AUTOLOGIN_MARK)
        .is_ok()
}

fn after_setup(name: String) -> Vec<String> {
    let has_greeter = Mode::current() == Mode::Graphical && greeter::claims_display();
    match has_greeter && ask_init(&format!("start {}", greeter::SERVICE)).is_ok_and(|answer| answer.trim() == "ok") {
        true => Vec::new(),
        false => vec!["-f".to_string(), name],
    }
}

fn login_arguments(args: &[String]) -> Vec<String> {
    match args {
        [flag, name] if flag == "-a" => match first_session_since_boot() {
            true => vec!["-f".to_string(), name.clone()],
            false => Vec::new(),
        },
        [flag] if flag == "-s" => match setup::is_pending() {
            true => match setup::run() {
                Some(name) => after_setup(name),
                None => process::exit_now(1),
            },
            false => Vec::new(),
        },
        [] => Vec::new(),
        _ => hxauth::fail("getty", "usage: getty [-a user | -s]"),
    }
}

fn getty(args: &[String]) -> ! {
    let _ = process::new_session();
    let _ = terminal::make_controlling(fd::STDIN);
    session::note_logout();
    let login_args = login_arguments(args);
    if login_args.is_empty() {
        let issue = std::fs::read_to_string(ISSUE).unwrap_or_else(|_| DEFAULT_ISSUE.to_string());
        print!("{issue}");
    }
    let argv: Vec<String> = std::iter::once("login".to_string()).chain(login_args).collect();
    let env: Vec<String> = hxposix::process::environment()
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    let e = process::execute(LOGIN, &argv, &env);
    hxauth::fail("getty", &format!("{LOGIN}: {}", e.describe()))
}

fn attempt(name: &str) -> Option<user::User> {
    let found = user::by_name(name);
    let password = match found.as_ref().is_none_or(accounts::needs_password) {
        true => tty::ask_secret("Password:")?,
        false => String::new(),
    };
    let accepted = accounts::authenticated(found, &password);
    if accepted.is_none() {
        log_authentication(Severity::Warning, "LOGIN FAILURE");
    }
    accepted
}

fn enter(u: &user::User, command: &[String]) -> ! {
    if !accounts::may_log_in(u) {
        println!("This account is currently not available.");
        process::exit_now(1);
    }
    match accounts::standing(u) {
        Standing::Valid => {}
        Standing::AccountExpired => {
            log_authentication(Severity::Warning, &format!("LOGIN REFUSED {}: expired account", u.name));
            println!("Your account has expired.");
            std::thread::sleep(FAILURE_DELAY);
            process::exit_now(1);
        }
        Standing::PasswordExpired => {
            if let Err(e) = password::renew_expired(u) {
                hxauth::fail("login", &e);
            }
        }
    }
    let wants_desktop = command.is_empty() && Mode::current() == Mode::Console && greeter::is_person(u);
    if wants_desktop {
        match greeter::start_desktop(u) {
            Ending::Left => process::exit_now(0),
            Ending::PowerOff => greeter::power_off(),
            Ending::Restart => greeter::restart(),
            Ending::Failed => {}
        }
    }
    log_authentication(Severity::Notice, &format!("LOGIN {}", u.name));
    session::note_login(u);
    session::enter_home(u);
    let mut env = session::login_environment(u);
    env.extend(session::open_seat(u));
    match command {
        [] => session::appoint_shell(None),
        [program, ..] if program == DESKTOP => session::appoint_shell(Some(process::id())),
        _ => {}
    }
    match command {
        [] => session::start_shell("login", u, true, env, &[]),
        _ => session::start_command("login", u, &env, command),
    }
}

fn login(args: &[String]) -> ! {
    if user::euid() != 0 {
        hxauth::fail("login", "must be run by root");
    }
    if let [flag, name, command @ ..] = args
        && flag == "-f"
    {
        match user::by_name(name) {
            Some(u) => enter(&u, command),
            None => hxauth::fail("login", &format!("{name}: no such user")),
        }
    }
    let mut named = args.first().cloned();
    for _ in 0..ATTEMPTS {
        let name = match named.take() {
            Some(n) => n,
            None => match tty::ask("login: ") {
                Some(n) if n.is_empty() => continue,
                Some(n) => n,
                None => process::exit_now(1),
            },
        };
        match attempt(&name) {
            Some(u) => enter(&u, &[]),
            None => {
                std::thread::sleep(FAILURE_DELAY);
                println!("Login incorrect");
            }
        }
    }
    process::exit_now(1)
}

fn manage_display(args: &[String]) -> ! {
    match args {
        [] => greeter::run(),
        [flag] if flag == greeter::AS_GREETER => greeter::become_greeter(),
        [flag, name] if flag == greeter::SHOW_LOOK => greeter::show_look(name),
        _ => hxauth::fail("hxdm", "usage: hxdm"),
    }
}

fn main() {
    let args: Vec<String> = hxposix::process::arguments();
    let name = args
        .first()
        .map_or("login", |a| hxauth::program_name(a.trim_start_matches('-')));
    if let Err(e) = confine::pledge(PROMISES) {
        hxauth::fail(name, &format!("cannot give up privileges: {}", e.describe()));
    }
    match name {
        "getty" => getty(&args[1..]),
        "hxdm" => manage_display(&args[1..]),
        _ => login(&args[1..]),
    }
}
