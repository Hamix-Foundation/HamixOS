use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use hxposix::process;
use hxposix::sessions::{self, Journal};
use hxposix::system::{self, Severity, log_authentication};
use hxposix::user::{self, User};

use crate::accounts::{self, Standing};
use crate::mode::{DESKTOP, Mode};
use crate::setup;

pub const SERVICE: &str = "greeter";
pub const PROGRAM: &str = "/bin/hxdm";
pub const AS_GREETER: &str = "--greeter";
pub const SHOW_LOOK: &str = "--look";
const WINDOW: &str = "/bin/nook-dm";
const LOGIN: &str = "/bin/login";
const GREETER_USER: &str = "_dm";
const GREETER_HOME: &str = "/var/run/nook-dm";
const GREETER_CONFIG: &str = "/var/run/nook-dm/.config";
const LOOK_FILE: &str = "/var/run/nook-dm/.config/nook.conf";
const USER_LOOK_FILE: &str = ".config/nook.conf";
const HOME_MODE: u32 = 0o755;
const LOOK_KEYS: [&str; 3] = ["theme", "accent", "wallpaper"];
const LONGEST_LOOK_VALUE: usize = 64;
const LONGEST_REQUEST: usize = 1024;
const FIRST_PERSON: u32 = 1000;
const NOBODY: u32 = 65534;
const FAILURE_DELAY: Duration = Duration::from_secs(1);
const CRASH_DELAY: Duration = Duration::from_secs(2);
const MOST_CRASHES: u32 = 5;
const POWER_OFF_CODE: i32 = 70;
const RESTART_CODE: i32 = 71;

pub fn claims_display() -> bool {
    system::give_seat(0) == Ok(system::Seat::Given)
}

pub fn is_installed() -> bool {
    Path::new(WINDOW).exists() && user::by_name(GREETER_USER).is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Power {
    Off,
    Restart,
}

impl Power {
    fn request(self) -> &'static str {
        match self {
            Self::Off => "poweroff",
            Self::Restart => "reboot",
        }
    }
}

enum Request {
    Login { name: String, password: String },
    Power(Power),
}

fn read_line(from: &mut impl BufRead) -> Option<String> {
    let mut line = Vec::new();
    let read = std::io::Read::take(&mut *from, LONGEST_REQUEST as u64)
        .read_until(b'\n', &mut line)
        .ok()?;
    if read == 0 || line.pop() != Some(b'\n') {
        return None;
    }
    String::from_utf8(line).ok()
}

fn next_request(from: &mut impl BufRead) -> Option<Request> {
    let line = read_line(from)?;
    match line.split_once(' ')? {
        ("login", name) => Some(Request::Login {
            name: name.to_string(),
            password: read_line(from)?,
        }),
        ("power", "off") => Some(Request::Power(Power::Off)),
        ("power", "restart") => Some(Request::Power(Power::Restart)),
        _ => None,
    }
}

pub fn is_person(u: &User) -> bool {
    (FIRST_PERSON..NOBODY).contains(&u.uid) && accounts::may_log_in(u)
}

fn has_password_login(u: &User) -> bool {
    u.password.is_empty() || u.password.starts_with('$')
}

fn people() -> Vec<User> {
    user::all()
        .into_iter()
        .filter(|u| is_person(u) && has_password_login(u))
        .collect()
}

fn last_person() -> Option<User> {
    let logins = sessions::read(Journal::LastLogins).unwrap_or_default();
    let known = logins.into_iter().filter_map(|login| {
        let u = user::by_name(&login.user).filter(is_person)?;
        Some((login.seconds, u))
    });
    known.max_by_key(|(seconds, _)| *seconds).map(|(_, u)| u)
}

fn check(name: &str, password: &str) -> Result<User, &'static str> {
    let found = user::by_name(name).filter(|u| is_person(u) && accounts::authenticate(u, password));
    let Some(u) = found else {
        log_authentication(Severity::Warning, "LOGIN FAILURE");
        std::thread::sleep(FAILURE_DELAY);
        return Err("Wrong password. Try again.");
    };
    match accounts::standing(&u) {
        Standing::Valid => Ok(u),
        Standing::AccountExpired => Err("This account has expired."),
        Standing::PasswordExpired => Err("The password has expired. Sign in on the console to change it."),
    }
}

fn plain_value(value: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '#');
    !value.is_empty() && value.len() <= LONGEST_LOOK_VALUE && value.chars().all(is_plain)
}

fn look_lines(text: &str) -> String {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .filter(|(key, value)| LOOK_KEYS.contains(key) && plain_value(value))
        .map(|(key, value)| format!("{key} = {value}\n"))
        .collect()
}

pub fn show_look(name: &str) -> ! {
    let Some(u) = user::by_name(name).filter(is_person) else {
        process::exit_now(1);
    };
    if user::become_user(&u).is_err() {
        process::exit_now(1);
    }
    let path = format!("{}/{USER_LOOK_FILE}", u.home.trim_end_matches('/'));
    let text = std::fs::read_to_string(path).unwrap_or_default();
    print!("{}", look_lines(&text));
    let _ = std::io::stdout().flush();
    process::exit_now(0)
}

fn look_of(u: &User) -> String {
    let asked = Command::new(PROGRAM)
        .args([SHOW_LOOK, &u.name])
        .stdin(Stdio::null())
        .output();
    asked.map_or_else(
        |_| String::new(),
        |found| look_lines(&String::from_utf8_lossy(&found.stdout)),
    )
}

fn prepare_home(look: &str) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(HOME_MODE)
        .create(GREETER_CONFIG)?;
    std::fs::write(LOOK_FILE, look)
}

pub fn become_greeter() -> ! {
    let Some(u) = user::by_name(GREETER_USER) else {
        crate::fail("hxdm", &format!("no user {GREETER_USER}"));
    };
    if let Err(e) = system::give_seat(u.uid) {
        crate::fail("hxdm", &format!("no display: {}", e.describe()));
    }
    let environment = [format!("HOME={GREETER_HOME}"), "PATH=/bin".to_string()];
    crate::session::start_command("hxdm", &u, &environment, &[WINDOW.to_string()])
}

struct Window {
    child: Child,
}

impl Window {
    fn open(selected: Option<&User>) -> std::io::Result<Self> {
        let mut child = Command::new(PROGRAM)
            .arg(AS_GREETER)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut greeting = String::new();
        for u in people() {
            greeting.push_str(&format!(
                "user {}\t{}\n",
                u.name,
                u.gecos.split(',').next().unwrap_or_default()
            ));
        }
        if let Some(u) = selected {
            greeting.push_str(&format!("select {}\n", u.name));
        }
        greeting.push_str("ready\n");
        if let Some(to) = &mut child.stdin {
            to.write_all(greeting.as_bytes())?;
        }
        Ok(Self { child })
    }

    fn tell(&mut self, line: &str) {
        if let Some(to) = &mut self.child.stdin {
            let _ = writeln!(to, "{line}");
        }
    }

    fn ask(&mut self) -> Option<Answer> {
        let mut from = BufReader::new(self.child.stdout.take()?);
        loop {
            match next_request(&mut from)? {
                Request::Login { name, password } => match check(&name, &password) {
                    Ok(u) => {
                        self.tell("accepted");
                        return Some(Answer::Enter(u));
                    }
                    Err(reason) => self.tell(&format!("refused {reason}")),
                },
                Request::Power(power) => return Some(Answer::Power(power)),
            }
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

enum Answer {
    Enter(User),
    Power(Power),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Left,
    PowerOff,
    Restart,
    Failed,
}

pub fn start_desktop(u: &User) -> Ending {
    let session = Command::new(LOGIN).args(["-f", &u.name, DESKTOP]).status();
    match session.ok().and_then(|status| status.code()) {
        Some(0) => Ending::Left,
        Some(POWER_OFF_CODE) => Ending::PowerOff,
        Some(RESTART_CODE) => Ending::Restart,
        _ => Ending::Failed,
    }
}

fn turn(power: Power) {
    if let Err(e) = system::ask_init(power.request()) {
        eprintln!("hxdm: cannot reach hxinit: {e}");
        return;
    }
    loop {
        std::thread::sleep(CRASH_DELAY);
    }
}

pub fn power_off() {
    turn(Power::Off);
}

pub fn restart() {
    turn(Power::Restart);
}

pub fn run() -> ! {
    if user::euid() != 0 {
        crate::fail("hxdm", "must be run by root");
    }
    let _ = process::new_session();
    if setup::is_pending() || Mode::current() != Mode::Graphical || !claims_display() {
        process::exit_now(0);
    }
    let mut crashes = 0;
    while Mode::current() == Mode::Graphical && crashes < MOST_CRASHES {
        let selected = last_person();
        let look = selected.as_ref().map(look_of).unwrap_or_default();
        if let Err(e) = prepare_home(&look) {
            eprintln!("hxdm: {GREETER_HOME}: {e}");
        }
        let answer = Window::open(selected.as_ref()).ok().and_then(|mut window| window.ask());
        match answer {
            Some(Answer::Enter(u)) => {
                crashes = 0;
                match start_desktop(&u) {
                    Ending::Left => {}
                    Ending::PowerOff => turn(Power::Off),
                    Ending::Restart => turn(Power::Restart),
                    Ending::Failed => std::thread::sleep(CRASH_DELAY),
                }
            }
            Some(Answer::Power(power)) => turn(power),
            None => {
                crashes += 1;
                std::thread::sleep(CRASH_DELAY);
            }
        }
    }
    process::exit_now(0)
}
