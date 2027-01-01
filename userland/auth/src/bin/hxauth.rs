use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::time::Duration;

use hxauth::accounts::Standing;
use hxauth::doas::{self, Caller, Request, Rule};
use hxauth::mode::Mode;
use hxauth::ticket::Ticket;
use hxauth::{accounts, attempt, password, session, tty};
use hxposix::system::{Severity, log_authentication};
use hxposix::user::User;
use hxposix::{confine, process, user};

const FAILURE_DELAY: Duration = Duration::from_secs(1);
const ROOT: &str = "root";
const DOAS_CONFIG: &str = "/etc/doas.conf";
const SAFE_PATH: &str = "/bin:/sbin:/usr/bin:/usr/sbin:/usr/local/bin:/usr/local/sbin";
const DOAS_KEPT: [&str; 2] = ["DISPLAY", "TERM"];
const SETTINGS_PROMISES: &str = "stdio rpath wpath cpath fattr chown flock getpw tty unix";
const IDENTITY_PROMISES: &str = "stdio rpath wpath cpath fattr chown flock getpw tty unix id proc exec";
const CHECK_PROMISES: &str = "stdio rpath getpw";
const SHARED_WRITE: u32 = 0o022;
const LOGIN_MODE_USAGE: &str = "usage: loginmode [graphical | console | text]";
const DOAS_USAGE: &str = "usage: doas [-Lns] [-C config] [-u user] command [args]";

fn limit(program: &str, promises: &str) {
    if let Err(e) = confine::pledge(promises) {
        hxauth::fail(program, &format!("cannot give up privileges: {}", e.describe()));
    }
}

fn su(args: &[String]) -> ! {
    let (login, rest) = match args.first().map(String::as_str) {
        Some("-" | "-l") => (true, &args[1..]),
        _ => (false, args),
    };
    let (name, shell_args) = match rest.first() {
        Some(n) if !n.starts_with('-') => (n.as_str(), &rest[1..]),
        _ => (ROOT, rest),
    };
    let Some(target) = user::by_name(name) else {
        hxauth::fail("su", &format!("unknown login: {name}"));
    };
    let caller = user::uid();
    if caller != 0 {
        let me = user::by_uid(caller).map(|u| u.name).unwrap_or_default();
        if target.uid == 0 && !accounts::in_wheel(&me) {
            hxauth::fail("su", &format!("you are not in the correct group (wheel) to su {name}."));
        }
        let password = match accounts::needs_password(&target) {
            true => tty::ask_secret("Password:").unwrap_or_default(),
            false => String::new(),
        };
        if !attempt::authenticate(&target, &password) {
            log_authentication(Severity::Warning, &format!("BAD SU {me} to {name}"));
            std::thread::sleep(FAILURE_DELAY);
            hxauth::fail("su", "Sorry");
        }
        if accounts::standing(&target) != Standing::Valid {
            log_authentication(Severity::Warning, &format!("BAD SU {me} to {name}: expired"));
            hxauth::fail("su", "the account or its password has expired");
        }
        log_authentication(Severity::Notice, &format!("{me} to {name}"));
    }
    let env = match login {
        true => {
            session::enter_home(&target);
            session::login_environment(&target)
        }
        false => session::kept_environment(&target),
    };
    session::start_shell("su", &target, login, env, shell_args)
}

fn passwd(args: &[String]) -> ! {
    let caller = user::uid();
    let name = match args.first() {
        Some(n) => n.clone(),
        None => user::by_uid(caller).map(|u| u.name).unwrap_or_default(),
    };
    let Some(target) = user::by_name(&name) else {
        hxauth::fail("passwd", &format!("unknown user {name}"));
    };
    if caller != 0 {
        if target.uid != caller {
            hxauth::fail("passwd", "permission denied");
        }
        let old = match accounts::needs_password(&target) {
            true => tty::ask_secret("Old Password:").unwrap_or_default(),
            false => String::new(),
        };
        if !attempt::authenticate(&target, &old) {
            std::thread::sleep(FAILURE_DELAY);
            hxauth::fail("passwd", "password incorrect");
        }
    }
    println!("Changing password for {name}.");
    let accepted = |new: &str| match caller {
        0 => Ok(()),
        _ => password::long_enough(new),
    };
    let Some(chosen) = password::choose(accepted) else {
        hxauth::fail("passwd", "password unchanged");
    };
    match password::store(&name, &chosen) {
        Ok(()) => process::exit_now(0),
        Err(e) => hxauth::fail("passwd", &e),
    }
}

struct DoasOptions {
    target: String,
    non_interactive: bool,
    shell: bool,
    forget: bool,
    check: Option<String>,
    command: Vec<String>,
}

fn doas_options(args: &[String]) -> DoasOptions {
    let mut options = DoasOptions {
        target: String::from(ROOT),
        non_interactive: false,
        shell: false,
        forget: false,
        check: None,
        command: Vec::new(),
    };
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "-n" => options.non_interactive = true,
            "-s" => options.shell = true,
            "-L" => options.forget = true,
            "-u" => options.target = rest.next().cloned().unwrap_or_else(|| hxauth::fail("doas", DOAS_USAGE)),
            "-C" => options.check = Some(rest.next().cloned().unwrap_or_else(|| hxauth::fail("doas", DOAS_USAGE))),
            "--" => break,
            a if a.starts_with('-') => hxauth::fail("doas", DOAS_USAGE),
            _ => {
                options.command.push(arg.clone());
                break;
            }
        }
    }
    options.command.extend(rest.cloned());
    if options.shell == !options.command.is_empty() && options.check.is_none() && !options.forget {
        hxauth::fail("doas", DOAS_USAGE);
    }
    options
}

fn parse_config(path: &str, text: &str) -> Vec<Rule> {
    doas::parse(text).unwrap_or_else(|e| hxauth::fail("doas", &format!("{path}: {e}")))
}

fn trusted_config() -> Vec<Rule> {
    let meta = std::fs::metadata(DOAS_CONFIG)
        .unwrap_or_else(|_| hxauth::fail("doas", &format!("{DOAS_CONFIG}: no configuration, doas is disabled")));
    if meta.uid() != 0 || meta.mode() & SHARED_WRITE != 0 {
        hxauth::fail(
            "doas",
            &format!("{DOAS_CONFIG} must be owned by root and not writable by others"),
        );
    }
    let text =
        std::fs::read_to_string(DOAS_CONFIG).unwrap_or_else(|e| hxauth::fail("doas", &format!("{DOAS_CONFIG}: {e}")));
    parse_config(DOAS_CONFIG, &text)
}

fn caller_groups() -> Vec<(String, u32)> {
    let mut gids = user::groups();
    gids.push(user::gid());
    gids.sort_unstable();
    gids.dedup();
    gids.into_iter()
        .map(|gid| (user::group_by_gid(gid).map(|g| g.name).unwrap_or_default(), gid))
        .collect()
}

fn former(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

fn doas_environment(rule: &Rule, caller: &User, target: &User) -> Vec<String> {
    let mut env: BTreeMap<String, String> = match rule.keepenv {
        true => hxposix::process::environment().into_iter().collect(),
        false => DOAS_KEPT
            .iter()
            .filter_map(|k| former(k).map(|v| (k.to_string(), v)))
            .collect(),
    };
    for (key, value) in [
        ("DOAS_USER", caller.name.as_str()),
        ("HOME", target.home.as_str()),
        ("LOGNAME", target.name.as_str()),
        ("PATH", SAFE_PATH),
        ("SHELL", session::shell_of(target)),
        ("USER", target.name.as_str()),
    ] {
        env.insert(key.to_string(), value.to_string());
    }
    for entry in &rule.setenv {
        if let Some(name) = entry.strip_prefix('-') {
            env.remove(name);
            continue;
        }
        let (name, value) = match entry.split_once('=') {
            Some((name, value)) => match value.strip_prefix('$') {
                Some(from) => (name, former(from)),
                None => (name, Some(value.to_string())),
            },
            None => (entry.as_str(), former(entry)),
        };
        match value {
            Some(v) => env.insert(name.to_string(), v),
            None => env.remove(name),
        };
    }
    env.into_iter().map(|(k, v)| format!("{k}={v}")).collect()
}

fn find_program(command: &str, search: &str) -> Option<String> {
    if command.contains('/') {
        return Some(command.to_string());
    }
    search
        .split(':')
        .filter(|dir| dir.starts_with('/'))
        .map(|dir| format!("{dir}/{command}"))
        .find(|path| std::fs::metadata(path).is_ok_and(|m| m.is_file()))
}

fn authorize(caller: &User, rule: &Rule, non_interactive: bool) {
    let ticket = match rule.persist {
        true => Ticket::of_session(caller.uid),
        false => None,
    };
    if ticket.as_ref().is_none_or(|t| !t.is_valid()) {
        ask_password(caller, non_interactive);
    }
    if let Some(ticket) = ticket {
        ticket.renew();
    }
}

fn ask_password(caller: &User, non_interactive: bool) {
    if non_interactive {
        hxauth::fail("doas", "Authentication required");
    }
    let password = tty::ask_secret(&format!("doas ({}) password:", caller.name)).unwrap_or_default();
    if !attempt::authenticate(caller, &password) {
        log_authentication(Severity::Notice, &format!("failed auth for {}", caller.name));
        std::thread::sleep(FAILURE_DELAY);
        hxauth::fail("doas", "Authentication failed");
    }
    if accounts::standing(caller) == Standing::AccountExpired {
        log_authentication(Severity::Notice, &format!("expired account {}", caller.name));
        hxauth::fail("doas", "your account has expired");
    }
}

fn check_only(path: &str, options: &DoasOptions, me: &User, caller: &Caller) -> ! {
    if let Err(e) = user::become_user(me) {
        hxauth::fail("doas", &format!("cannot drop privileges: {}", e.describe()));
    }
    limit("doas", CHECK_PROMISES);
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| hxauth::fail("doas", &format!("{path}: {e}")));
    let rules = parse_config(path, &text);
    let Some((command, args)) = options.command.split_first() else {
        process::exit_now(0);
    };
    let target_uid = user::by_name(&options.target).map_or(u32::MAX, |u| u.uid);
    let request = Request {
        target: &options.target,
        target_uid,
        command,
        args,
    };
    match doas::decide(&rules, caller, &request) {
        Some(rule) if rule.nopass => println!("permit nopass"),
        Some(_) => println!("permit"),
        None => {
            println!("deny");
            process::exit_now(1)
        }
    }
    process::exit_now(0)
}

fn doas_main(args: &[String]) -> ! {
    let options = doas_options(args);
    let uid = user::uid();
    let me = user::by_uid(uid).unwrap_or_else(|| hxauth::fail("doas", "who are you?"));
    let groups = caller_groups();
    let caller = Caller {
        name: &me.name,
        uid,
        groups: &groups,
    };
    if let Some(path) = &options.check {
        check_only(path, &options, &me, &caller);
    }
    if user::euid() != 0 {
        hxauth::fail("doas", "not installed setuid");
    }
    if options.forget {
        if let Some(ticket) = Ticket::of_session(uid) {
            ticket.revoke();
        }
        process::exit_now(0);
    }
    let target = user::by_name(&options.target)
        .or_else(|| options.target.parse().ok().and_then(user::by_uid))
        .unwrap_or_else(|| hxauth::fail("doas", &format!("unknown user {}", options.target)));
    let command = match options.shell {
        true => vec![former("SHELL").unwrap_or_else(|| session::shell_of(&me).to_string())],
        false => options.command.clone(),
    };
    let rules = trusted_config();
    let request = Request {
        target: &target.name,
        target_uid: target.uid,
        command: &command[0],
        args: &command[1..],
    };
    let Some(rule) = doas::decide(&rules, &caller, &request) else {
        log_authentication(
            Severity::Notice,
            &format!("command not permitted for {}: {}", me.name, command.join(" ")),
        );
        hxauth::fail("doas", "Operation not permitted");
    };
    if !rule.nopass {
        authorize(&me, rule, options.non_interactive);
    }
    if !rule.nolog {
        log_authentication(
            Severity::Notice,
            &format!("{} ran command {} as {}", me.name, command.join(" "), target.name),
        );
    }
    let search = match rule.command {
        Some(_) => SAFE_PATH.to_string(),
        None => former("PATH").unwrap_or_else(|| SAFE_PATH.to_string()),
    };
    let program = find_program(&command[0], &search)
        .unwrap_or_else(|| hxauth::fail("doas", &format!("{}: command not found", command[0])));
    let env = doas_environment(rule, &me, &target);
    if let Err(e) = user::become_user(&target) {
        hxauth::fail("doas", &format!("cannot become {}: {}", target.name, e.describe()));
    }
    let e = process::execute(&program, &command, &env);
    hxauth::fail("doas", &format!("{program}: {}", e.describe()))
}

fn login_mode(args: &[String]) -> ! {
    let [wanted] = args else {
        println!("{}", Mode::current().name());
        process::exit_now(0);
    };
    let Some(mode) = Mode::parse(wanted) else {
        hxauth::fail("loginmode", LOGIN_MODE_USAGE);
    };
    if user::uid() != 0 {
        let me = caller_of("loginmode");
        if !accounts::in_wheel(&me.name) {
            hxauth::fail("loginmode", "only administrators may change this");
        }
        let password = tty::ask_secret("Password:").unwrap_or_default();
        if !attempt::authenticate(&me, &password) || accounts::standing(&me) != Standing::Valid {
            log_authentication(Severity::Warning, &format!("BAD LOGINMODE {}", me.name));
            std::thread::sleep(FAILURE_DELAY);
            hxauth::fail("loginmode", "wrong password");
        }
    }
    match mode.save() {
        Ok(()) => println!("The login mode is {} from the next start.", mode.name()),
        Err(e) => hxauth::fail("loginmode", &format!("cannot save: {e}")),
    }
    process::exit_now(0)
}

fn caller_of(program: &str) -> User {
    user::by_uid(user::uid()).unwrap_or_else(|| hxauth::fail(program, "you have no account"))
}

fn main() {
    let args: Vec<String> = hxposix::process::arguments();
    let program = args.first().map_or("su", |a| hxauth::program_name(a));
    let promises = match program {
        "passwd" | "loginmode" => SETTINGS_PROMISES,
        _ => IDENTITY_PROMISES,
    };
    limit(program, promises);
    match program {
        "passwd" => passwd(&args[1..]),
        "loginmode" => login_mode(&args[1..]),
        "doas" => doas_main(&args[1..]),
        _ => su(&args[1..]),
    }
}
