use std::fs::{self, OpenOptions};
use std::io::{self, IsTerminal, Read};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use hxposix::mode;

use crate::util::{Flags, Status, Tool};

const NOT_FOUND: Status = 127;
const NOT_EXECUTABLE: Status = 126;
const SIGNALLED: Status = 128;
const NAME_LETTERS: &[u8; 62] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const NAME_ATTEMPTS: usize = 100;
const DEFAULT_TEMPLATE: &str = "tmp.XXXXXXXXXX";

fn start_failure(tool: &mut Tool, name: &str, e: &io::Error) -> Status {
    tool.fail(name, e);
    match e.kind() {
        io::ErrorKind::NotFound => NOT_FOUND,
        _ => NOT_EXECUTABLE,
    }
}

fn random_letters(count: usize) -> io::Result<String> {
    let mut bytes = vec![0; count];
    fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    let letters = bytes
        .iter()
        .map(|b| NAME_LETTERS[usize::from(*b) % NAME_LETTERS.len()] as char);
    Ok(letters.collect())
}

fn unique(template: &str, directory: bool, dry: bool) -> io::Result<String> {
    let stem = template.trim_end_matches('X');
    let letters = template.len() - stem.len();
    for _ in 0..NAME_ATTEMPTS {
        let path = format!("{stem}{}", random_letters(letters)?);
        let made = match (dry, directory) {
            (true, _) if fs::symlink_metadata(&path).is_err() => Ok(()),
            (true, _) => Err(io::ErrorKind::AlreadyExists.into()),
            (false, true) => fs::DirBuilder::new().mode(0o700).create(&path),
            (false, false) => OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
                .map(drop),
        };
        match made {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && letters > 0 => {}
            Err(e) => return Err(e),
            Ok(()) => return Ok(path),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

pub fn mktemp(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "dqup:t:") {
        Ok(flags) => flags,
        Err(_) => return tool.usage("[-dqu] [-p directory] [-t prefix] [template ...]"),
    };
    let base = flags
        .value('p')
        .map(str::to_string)
        .or_else(|| std::env::var("TMPDIR").ok().filter(|t| !t.is_empty()))
        .unwrap_or_else(|| "/tmp".to_string());
    let templates = match (flags.operands.is_empty(), flags.value('t')) {
        (true, Some(prefix)) => vec![format!("{base}/{prefix}.XXXXXXXXXX")],
        (true, None) => vec![format!("{base}/{DEFAULT_TEMPLATE}")],
        (false, _) if flags.has('p') => flags.operands.iter().map(|t| format!("{base}/{t}")).collect(),
        (false, _) => flags.operands.clone(),
    };
    for template in templates {
        match unique(&template, flags.has('d'), flags.has('u')) {
            Ok(path) => println!("{path}"),
            Err(_) if flags.has('q') => tool.status = 1,
            Err(e) => tool.fail(&template, &e),
        }
    }
    tool.status
}

pub fn mkfifo(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "m:") {
        Ok(flags) if !flags.operands.is_empty() => flags,
        _ => return tool.usage("[-m mode] fifo ..."),
    };
    let wanted = match flags.value('m').map(|spec| mode::apply(spec, 0o666, false, 0)) {
        None => None,
        Some(Ok(wanted)) => Some(wanted),
        Some(Err(_)) => {
            tool.warn("invalid file mode");
            return tool.status;
        }
    };
    for path in &flags.operands {
        let made = hxposix::fd::make_fifo(path, 0o666).map_err(|e| io::Error::from_raw_os_error(e.0));
        let settled = made.and_then(|()| match wanted {
            Some(wanted) => fs::set_permissions(path, fs::Permissions::from_mode(wanted)),
            None => Ok(()),
        });
        if let Err(e) = settled {
            tool.fail(path, &e);
        }
    }
    tool.status
}

pub fn realpath(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "q") {
        Ok(flags) => flags,
        Err(_) => return tool.usage("[-q] [path ...]"),
    };
    let here = [".".to_string()];
    let paths = match flags.operands.is_empty() {
        true => &here[..],
        false => &flags.operands,
    };
    for path in paths {
        match fs::canonicalize(path) {
            Ok(found) => println!("{}", found.display()),
            Err(_) if flags.has('q') => tool.status = 1,
            Err(e) => tool.fail(path, &e),
        }
    }
    tool.status
}

fn executable(path: &Path) -> bool {
    path.is_file() && hxposix::fd::access(&path.to_string_lossy(), hxposix::fd::X_OK).is_ok()
}

pub fn which(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "as") {
        Ok(flags) if !flags.operands.is_empty() => flags,
        _ => return tool.usage("[-as] program ..."),
    };
    let search = std::env::var("PATH").unwrap_or_default();
    for name in &flags.operands {
        let candidates: Vec<PathBuf> = match name.contains('/') {
            true => vec![PathBuf::from(name)],
            false => search.split(':').map(|dir| Path::new(dir).join(name)).collect(),
        };
        let mut found = candidates.iter().filter(|path| executable(path)).peekable();
        if found.peek().is_none() {
            tool.status = 1;
        }
        let shown = if flags.has('a') { usize::MAX } else { 1 };
        if !flags.has('s') {
            found.take(shown).for_each(|path| println!("{}", path.display()));
        }
    }
    tool.status
}

pub fn nohup(tool: &mut Tool, args: &[String]) -> Status {
    let args = args.strip_prefix(&["--".to_string()]).unwrap_or(args);
    let Some((name, rest)) = args.split_first() else {
        tool.usage("utility [argument ...]");
        return NOT_FOUND;
    };
    let mut command = Command::new(name);
    command.args(rest);
    if io::stdout().is_terminal() {
        let append = |path: &Path| OpenOptions::new().append(true).create(true).mode(0o600).open(path);
        let home = std::env::var("HOME").unwrap_or_default();
        let opened = append(Path::new("nohup.out")).or_else(|_| append(&Path::new(&home).join("nohup.out")));
        match opened {
            Ok(file) => {
                eprintln!("nohup: output goes to nohup.out");
                command.stdout(file);
            }
            Err(e) => {
                tool.fail("nohup.out", &e);
                return NOT_FOUND;
            }
        }
    }
    if let Err(e) = hxposix::signal::ignore(hxposix::signal::SIGHUP) {
        tool.warn(e.describe());
        return NOT_FOUND;
    }
    let e = command.exec();
    start_failure(tool, name, &e)
}

pub fn time(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "p") {
        Ok(flags) if !flags.operands.is_empty() => flags,
        _ => return tool.usage("[-p] utility [argument ...]"),
    };
    let (name, rest) = (&flags.operands[0], &flags.operands[1..]);
    let started = Instant::now();
    let ended = Command::new(name).args(rest).stdin(Stdio::inherit()).status();
    let real = started.elapsed().as_secs_f64();
    let status = match ended {
        Ok(status) => status,
        Err(e) => return start_failure(tool, name, &e),
    };
    let used = hxposix::resource::times();
    let seconds = |ticks: u64| ticks as f64 / used.ticks_per_second as f64;
    let (user, system) = (seconds(used.children_user), seconds(used.children_system));
    match flags.has('p') {
        true => eprintln!("real {real:.2}\nuser {user:.2}\nsys {system:.2}"),
        false => eprintln!("{real:9.2} real {user:9.2} user {system:9.2} sys"),
    }
    match (status.code(), status.signal()) {
        (Some(code), _) => code,
        (None, signal) => SIGNALLED + signal.unwrap_or(0),
    }
}

pub fn logger(tool: &mut Tool, args: &[String]) -> Status {
    const USAGE: &str = "[-is] [-f file] [-p priority] [-t tag] [message ...]";
    let flags = match Flags::parse(args, "isf:p:t:") {
        Ok(flags) => flags,
        Err(_) => return tool.usage(USAGE),
    };
    let priority = match flags.value('p').map(hxposix::log::priority) {
        None => hxposix::log::USER_NOTICE,
        Some(Some(priority)) => priority,
        Some(None) => {
            tool.warn("unknown priority name");
            return tool.status;
        }
    };
    let tag = flags.value('t').map_or_else(
        || hxposix::user::by_uid(hxposix::user::uid()).map_or("logger".to_string(), |user| user.name),
        str::to_string,
    );
    let log = match hxposix::log::Log::open(&tag, flags.has('i'), flags.has('s')) {
        Ok(log) => log,
        Err(e) => {
            tool.warn(e.describe());
            return tool.status;
        }
    };
    if !flags.operands.is_empty() {
        log.write(priority, &flags.operands.join(" "));
        return tool.status;
    }
    let path = flags.value('f').unwrap_or("-");
    match crate::util::read_all(path) {
        Ok(data) => String::from_utf8_lossy(&data)
            .lines()
            .filter(|line| !line.is_empty())
            .for_each(|line| log.write(priority, line)),
        Err(e) => tool.fail(path, &e),
    }
    tool.status
}
