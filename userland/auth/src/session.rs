use hxposix::sessions::{self, Session};
use hxposix::user::{self, User};
use hxposix::{fd, process, terminal};

const ROOT_PATH: &str = "/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/bin";
const USER_PATH: &str = "/bin:/usr/bin:/usr/local/bin";
const DEFAULT_SHELL: &str = "/bin/sh";
const KEPT: [&str; 1] = ["TERM"];

pub fn shell_of(u: &User) -> &str {
    match u.shell.is_empty() {
        true => DEFAULT_SHELL,
        false => &u.shell,
    }
}

pub fn login_environment(u: &User) -> Vec<String> {
    let path = match u.uid {
        0 => ROOT_PATH,
        _ => USER_PATH,
    };
    let mut env: Vec<String> = KEPT
        .iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| format!("{k}={v}")))
        .collect();
    env.extend([
        format!("HOME={}", u.home),
        format!("SHELL={}", shell_of(u)),
        format!("USER={}", u.name),
        format!("LOGNAME={}", u.name),
        format!("PATH={path}"),
    ]);
    env
}

pub fn kept_environment(u: &User) -> Vec<String> {
    let mut env: Vec<String> = hxposix::process::environment()
        .into_iter()
        .filter(|(k, _)| !matches!(k.as_str(), "HOME" | "SHELL" | "USER" | "LOGNAME"))
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    env.extend([format!("HOME={}", u.home), format!("SHELL={}", shell_of(u))]);
    if u.uid != 0 {
        env.extend([format!("USER={}", u.name), format!("LOGNAME={}", u.name)]);
    }
    env
}

fn note(user: &str, is_open: bool) {
    let Some(line) = terminal::name(fd::STDIN) else {
        return;
    };
    let session = Session {
        is_open,
        seconds: crate::accounts::now(),
        user: user.to_string(),
        line,
        pid: std::process::id().cast_signed(),
    };
    let _ = sessions::note(&session);
}

pub fn note_login(u: &User) {
    note(&u.name, true);
}

pub fn note_logout() {
    let line = terminal::name(fd::STDIN).unwrap_or_default();
    let open = sessions::read(sessions::Journal::Active).unwrap_or_default();
    if let Some(ended) = open.iter().find(|s| s.is_open && s.line == line) {
        note(&ended.user, false);
    }
}

pub fn enter_home(u: &User) {
    if std::env::set_current_dir(&u.home).is_err() {
        println!("No home directory {}, logging in with HOME=/", u.home);
        let _ = std::env::set_current_dir("/");
    }
}

pub fn start_shell(program: &str, u: &User, login: bool, env: Vec<String>, args: &[String]) -> ! {
    if let Err(e) = user::become_user(u) {
        crate::fail(program, &format!("cannot become {}: {}", u.name, e.describe()));
    }
    let shell = shell_of(u);
    let base = crate::program_name(shell);
    let argv0 = match login {
        true => format!("-{base}"),
        false => base.to_string(),
    };
    let argv: Vec<String> = std::iter::once(argv0).chain(args.iter().cloned()).collect();
    let e = process::execute(shell, &argv, &env);
    crate::fail(program, &format!("{shell}: {}", e.describe()))
}
