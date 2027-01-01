use std::io::Write;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hxposix::priority::{self, Scope};
use hxposix::{process, signal, system, user};

use crate::util::{Flags, MONTHS, Status, Tool, WEEKDAYS, civil, describe, finish, group_name, output, user_name};

pub fn uname(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "asnrvmp") {
        Ok(f) if f.operands.is_empty() => f,
        _ => return tool.usage("[-amnprsv]"),
    };
    let u = match system::uname() {
        Ok(u) => u,
        Err(e) => {
            tool.warn(e.describe());
            return 1;
        }
    };
    let all = flags.has('a');
    let mut parts = Vec::new();
    let wanted = |c: char| all || flags.has(c);
    if wanted('s') || !(all || ['n', 'r', 'v', 'm', 'p'].iter().any(|&c| flags.has(c))) {
        parts.push(u.sysname.clone());
    }
    if wanted('n') {
        parts.push(u.nodename.clone());
    }
    if wanted('r') {
        parts.push(u.release.clone());
    }
    if wanted('v') {
        parts.push(u.version.clone());
    }
    if wanted('m') {
        parts.push(u.machine.clone());
    }
    if flags.has('p') && !all {
        parts.push(u.machine);
    }
    println!("{}", parts.join(" "));
    0
}

pub fn id(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "ugGnr") {
        Ok(f) => f,
        Err(_) => return tool.usage("[-Gn] [-g | -u] [-r] [user]"),
    };
    let named =
        flags.operands.first().map(
            |n| match user::by_name(n).or_else(|| n.parse().ok().and_then(user::by_uid)) {
                Some(u) => Ok(u),
                None => Err(n.clone()),
            },
        );
    let (uid, euid, gid, egid, groups) = match named {
        Some(Ok(u)) => {
            let mut groups = vec![u.gid];
            groups.extend(user::all_groups_of(&u.name).into_iter().filter(|&g| g != u.gid));
            (u.uid, u.uid, u.gid, u.gid, groups)
        }
        Some(Err(name)) => {
            tool.warn(format!("{name}: no such user"));
            return 1;
        }
        None => (user::uid(), user::euid(), user::gid(), user::egid(), {
            let mut g = vec![user::egid()];
            g.extend(user::groups().into_iter().filter(|&x| x != user::egid()));
            g
        }),
    };
    let names = flags.has('n');
    let real = flags.has('r');
    let show_user = |id: u32| if names { user_name(id) } else { id.to_string() };
    let show_group = |id: u32| if names { group_name(id) } else { id.to_string() };
    let line = if flags.has('u') {
        show_user(if real { uid } else { euid })
    } else if flags.has('g') {
        show_group(if real { gid } else { egid })
    } else if flags.has('G') {
        groups.iter().map(|&g| show_group(g)).collect::<Vec<_>>().join(" ")
    } else {
        let mut line = format!("uid={uid}({}) gid={gid}({})", user_name(uid), group_name(gid));
        if euid != uid {
            line.push_str(&format!(" euid={euid}({})", user_name(euid)));
        }
        if egid != gid {
            line.push_str(&format!(" egid={egid}({})", group_name(egid)));
        }
        let listed: Vec<String> = groups.iter().map(|&g| format!("{g}({})", group_name(g))).collect();
        line.push_str(&format!(" groups={}", listed.join(",")));
        line
    };
    println!("{line}");
    0
}

pub fn whoami(_: &mut Tool, _: &[String]) -> Status {
    println!("{}", user_name(user::euid()));
    0
}

pub fn groups(tool: &mut Tool, args: &[String]) -> Status {
    let mut list = vec!["-Gn".to_string()];
    list.extend(args.iter().cloned());
    id(tool, &list)
}

pub fn env(tool: &mut Tool, args: &[String]) -> Status {
    let mut clear = false;
    let mut i = 0;
    while let Some(a) = args.get(i) {
        match a.as_str() {
            "-i" | "-" => clear = true,
            _ => break,
        }
        i += 1;
    }
    let mut vars: Vec<(String, String)> = match clear {
        true => Vec::new(),
        false => hxposix::process::environment(),
    };
    while let Some((k, v)) = args.get(i).and_then(|a| a.split_once('=')) {
        vars.retain(|(key, _)| key != k);
        vars.push((k.to_string(), v.to_string()));
        i += 1;
    }
    let Some(program) = args.get(i) else {
        let mut out = output();
        for (k, v) in vars {
            let _ = writeln!(out, "{k}={v}");
        }
        return finish(&mut out, tool);
    };
    become_program(tool, Command::new(program).args(&args[i + 1..]).env_clear().envs(vars))
}

fn become_program(tool: &mut Tool, command: &mut Command) -> Status {
    let e = command.exec();
    tool.fail(&command.get_program().to_string_lossy(), &e);
    match e.kind() {
        std::io::ErrorKind::NotFound => 127,
        _ => 126,
    }
}

const USUAL_INCREMENT: i32 = 10;

fn increment_of(args: &[String]) -> Option<(i32, &[String])> {
    match args {
        [flag, value, rest @ ..] if flag == "-n" => Some((value.parse().ok()?, rest)),
        [flag, rest @ ..] if flag == "--" => Some((USUAL_INCREMENT, rest)),
        [flag, rest @ ..] if flag.starts_with("-n") => Some((flag[2..].parse().ok()?, rest)),
        [flag, rest @ ..] if flag.starts_with('-') => Some((flag[1..].parse().ok()?, rest)),
        rest => Some((USUAL_INCREMENT, rest)),
    }
}

pub fn nice(tool: &mut Tool, args: &[String]) -> Status {
    let Some((increment, rest)) = increment_of(args) else {
        return tool.usage("[-n increment] [utility [argument ...]]");
    };
    let own = Scope::Process(0);
    let Some((program, arguments)) = rest.split_first() else {
        println!("{}", priority::of(own).unwrap_or_default());
        return 0;
    };
    let wanted = priority::of(own).map(|now| now.saturating_add(increment));
    if let Err(e) = wanted.and_then(|wanted| priority::set(own, wanted)) {
        tool.warn(e.describe());
    }
    become_program(tool, Command::new(program).args(arguments))
}

fn user_id(name: &str) -> Option<u32> {
    user::by_name(name).map(|u| u.uid).or_else(|| name.parse().ok())
}

pub fn renice(tool: &mut Tool, args: &[String]) -> Status {
    const USAGE: &str = "[-n] priority | -n increment [[-p] pid ...] [[-g] pgrp ...] [[-u] user ...]";
    let (is_increment, value, targets) = match args {
        [flag, value, rest @ ..] if flag == "-n" => (true, value, rest),
        [value, rest @ ..] => (false, value, rest),
        [] => return tool.usage(USAGE),
    };
    let Ok(value) = value.parse::<i32>() else {
        return tool.usage(USAGE);
    };
    let mut to_scope: fn(&str) -> Option<Scope> = |pid| pid.parse().ok().map(Scope::Process);
    let mut status = 0;
    for target in targets {
        match target.as_str() {
            "-p" => to_scope = |pid| pid.parse().ok().map(Scope::Process),
            "-g" => to_scope = |group| group.parse().ok().map(Scope::Group),
            "-u" => to_scope = |name| user_id(name).map(Scope::User),
            named => {
                let changed = to_scope(named).ok_or(hxposix::EINVAL).and_then(|scope| {
                    let before = priority::of(scope)?;
                    let wanted = if is_increment {
                        before.saturating_add(value)
                    } else {
                        value
                    };
                    priority::set(scope, wanted)?;
                    Ok((before, priority::of(scope)?))
                });
                match changed {
                    Ok((before, after)) => println!("{named}: old priority {before}, new priority {after}"),
                    Err(e) => {
                        tool.warn(format!("{named}: {}", e.describe()));
                        status = 1;
                    }
                }
            }
        }
    }
    status
}

pub fn printenv(_: &mut Tool, args: &[String]) -> Status {
    match args.first() {
        Some(name) => match std::env::var(name) {
            Ok(v) => {
                println!("{v}");
                0
            }
            Err(_) => 1,
        },
        None => {
            for (k, v) in hxposix::process::environment() {
                println!("{k}={v}");
            }
            0
        }
    }
}

pub fn sleep(tool: &mut Tool, args: &[String]) -> Status {
    let Some(seconds) = args.first().and_then(|a| a.parse::<f64>().ok()).filter(|s| *s >= 0.0) else {
        return tool.usage("seconds");
    };
    std::thread::sleep(Duration::from_secs_f64(seconds));
    0
}

fn format_date(format: &str, seconds: i64) -> String {
    let (year, month, day, hour, minute, second) = civil(seconds);
    let weekday = WEEKDAYS[seconds.div_euclid(86_400).rem_euclid(7) as usize];
    let month_name = MONTHS[(month - 1) as usize];
    let day_of_year = seconds.div_euclid(86_400) - days_from_civil(year, 1, 1) + 1;
    let mut out = String::new();
    let mut chars = format.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('Y') => out.push_str(&year.to_string()),
            Some('y') => out.push_str(&format!("{:02}", year.rem_euclid(100))),
            Some('m') => out.push_str(&format!("{month:02}")),
            Some('d') => out.push_str(&format!("{day:02}")),
            Some('e') => out.push_str(&format!("{day:>2}")),
            Some('H') => out.push_str(&format!("{hour:02}")),
            Some('M') => out.push_str(&format!("{minute:02}")),
            Some('S') => out.push_str(&format!("{second:02}")),
            Some('j') => out.push_str(&format!("{day_of_year:03}")),
            Some('a') => out.push_str(weekday),
            Some('b' | 'h') => out.push_str(month_name),
            Some('s') => out.push_str(&seconds.to_string()),
            Some('Z') => out.push_str("UTC"),
            Some('T') => out.push_str(&format!("{hour:02}:{minute:02}:{second:02}")),
            Some('D') => out.push_str(&format!("{month:02}/{day:02}/{:02}", year.rem_euclid(100))),
            Some('F') => out.push_str(&format!("{year}-{month:02}-{day:02}")),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (i64::from(month) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

const DATE_FORMAT: &str = "%a %b %e %H:%M:%S %Z %Y";

fn seconds_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn wanted_date(text: &str, now: i64) -> Option<i64> {
    const LONGEST_MONTH: i64 = 31;
    let (digits, second) = match text.split_once('.') {
        Some((digits, second)) if second.len() == 2 => (digits, second.parse::<i64>().ok()?),
        Some(_) => return None,
        None => (text, 0),
    };
    if !digits.bytes().all(|b| b.is_ascii_digit()) || !matches!(digits.len(), 2 | 4 | 6 | 8 | 10 | 12) {
        return None;
    }
    let (year, month, day, hour, _, _) = civil(now);
    let mut fields = [
        year.div_euclid(100),
        year.rem_euclid(100),
        i64::from(month),
        i64::from(day),
        i64::from(hour),
        0,
    ];
    let first = fields.len() - digits.len() / 2;
    for (field, pair) in fields[first..].iter_mut().zip(digits.as_bytes().chunks(2)) {
        *field = pair.iter().fold(0, |n, b| n * 10 + i64::from(b - b'0'));
    }
    let [century, short, month, day, hour, minute] = fields;
    let year = century * 100 + short;
    let sane = (1..=12).contains(&month)
        && (1..=LONGEST_MONTH).contains(&day)
        && hour < 24
        && minute < 60
        && (0..=60).contains(&second);
    let seconds = days_from_civil(year, month as u32, day as u32) * 86_400 + hour * 3600 + minute * 60 + second;
    (sane && i64::from(civil(seconds).2) == day).then_some(seconds)
}

pub fn date(tool: &mut Tool, args: &[String]) -> Status {
    let args: Vec<&String> = args.iter().filter(|a| *a != "-u").collect();
    let format = match args.first() {
        None => DATE_FORMAT,
        Some(f) if f.starts_with('+') => &f[1..],
        Some(wanted) => {
            let Some(seconds) = wanted_date(wanted, seconds_now()) else {
                return tool.usage("[-u] [[[[[cc]yy]mm]dd]HH]MM[.SS] | [+format]");
            };
            if let Err(e) = system::set_clock(seconds, 0) {
                tool.warn(format!("cannot set the clock: {}", e.describe()));
                return 1;
            }
            DATE_FORMAT
        }
    };
    println!("{}", format_date(format, seconds_now()));
    0
}

pub fn kill(tool: &mut Tool, args: &[String]) -> Status {
    let mut number = signal::SIGTERM;
    let mut targets = args;
    match args.first().map(String::as_str) {
        Some("-l") => {
            let names: Vec<&str> = (1..signal::COUNT).filter_map(signal::name).collect();
            println!("{}", names.join(" "));
            return 0;
        }
        Some("-s") => match args.get(1).and_then(|s| signal::number(s)) {
            Some(n) => {
                number = n;
                targets = &args[2..];
            }
            None => return tool.usage("[-s signal | -signal] pid ..."),
        },
        Some(flag) if flag.starts_with('-') && flag.len() > 1 && flag != "--" => match signal::number(&flag[1..]) {
            Some(n) => {
                number = n;
                targets = &args[1..];
            }
            None => {
                tool.warn(format!("{flag}: unknown signal"));
                return 2;
            }
        },
        _ => {}
    }
    if targets.is_empty() {
        return tool.usage("[-s signal | -signal] pid ...");
    }
    for target in targets {
        match target.parse::<i32>() {
            Ok(pid) => {
                if let Err(e) = process::signal(pid, number) {
                    tool.warn(format!("{target}: {e}"));
                }
            }
            Err(_) => tool.warn(format!("{target}: illegal process id")),
        }
    }
    tool.status
}

const ANSWER_ERROR: &str = "error ";
const ANSWER_DONE: &str = "ok\n";

fn ask_init(tool: &mut Tool, request: &str) -> Option<String> {
    match system::ask_init(request) {
        Ok(answer) => match answer.strip_prefix(ANSWER_ERROR) {
            Some(problem) => tool.warn(problem.trim_end()),
            None => return Some(answer),
        },
        Err(e) => tool.warn(format!("cannot reach hxinit: {}", describe(&e))),
    }
    None
}

pub fn power(tool: &mut Tool, args: &[String], request: &str, howto: i32) -> Status {
    match args {
        [] => {
            println!("Stopping services...");
            ask_init(tool, request);
        }
        [flag] if flag == "-q" => {
            if let Err(e) = system::reboot(howto) {
                tool.warn(format!("failed: {}", e.describe()));
            }
        }
        _ => return tool.usage("[-q]"),
    }
    tool.status
}

pub fn hxctl(tool: &mut Tool, args: &[String]) -> Status {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let request = match words.as_slice() {
        [] | ["status"] => "status".to_string(),
        [verb @ ("status" | "start" | "stop" | "restart"), name] => format!("{verb} {name}"),
        _ => return tool.usage("[status [service] | start service | stop service | restart service]"),
    };
    if let Some(answer) = ask_init(tool, &request).filter(|a| a != ANSWER_DONE) {
        print!("{answer}");
    }
    tool.status
}

pub fn sync(_: &mut Tool, _: &[String]) -> Status {
    system::sync();
    0
}

const KIBIBYTE: u64 = 1024;
const PERCENT: u64 = 100;

pub fn human(bytes: u64) -> String {
    const UNITS: [char; 6] = ['K', 'M', 'G', 'T', 'P', 'E'];
    let mut size = bytes as f64;
    let mut unit = 'B';
    for next in UNITS {
        if size < KIBIBYTE as f64 {
            break;
        }
        size /= KIBIBYTE as f64;
        unit = next;
    }
    match unit != 'B' && size < 10.0 {
        true => format!("{size:.1}{unit}"),
        false => format!("{size:.0}{unit}"),
    }
}

pub fn df(tool: &mut Tool, args: &[String]) -> Status {
    let Ok(flags) = Flags::parse(args, "hk") else {
        return tool.usage("[-hk] [file ...]");
    };
    let found: Vec<system::Mount> = match flags.operands.is_empty() {
        true => match system::mounts() {
            Ok(mounts) => mounts,
            Err(e) => {
                tool.warn(e.describe());
                return 1;
            }
        },
        false => flags
            .operands
            .iter()
            .filter_map(|path| match system::mount_of(path) {
                Ok(mount) => Some(mount),
                Err(e) => {
                    tool.warn(format!("{path}: {}", e.describe()));
                    None
                }
            })
            .collect(),
    };
    let show = |bytes: u64| match flags.has('h') {
        true => human(bytes),
        false => (bytes / KIBIBYTE).to_string(),
    };
    let size = if flags.has('h') { "Size" } else { "1K-blocks" };
    println!(
        "{:<10} {size:>12} {:>12} {:>12} {:>8} Mounted on",
        "Filesystem", "Used", "Avail", "Capacity"
    );
    for mount in found {
        let used = mount.total.saturating_sub(mount.free);
        let capacity = (used * PERCENT).div_ceil((used + mount.available).max(1));
        println!(
            "{:<10} {:>12} {:>12} {:>12} {capacity:>7}% {}",
            mount.from,
            show(mount.total),
            show(used),
            show(mount.available),
            mount.on
        );
    }
    tool.status
}

pub fn mount(tool: &mut Tool, args: &[String]) -> Status {
    if !args.is_empty() {
        return tool.usage("");
    }
    match system::mounts() {
        Ok(mounts) => {
            for mount in mounts {
                let options = [mount.kind.as_str()].into_iter().chain(mount.options);
                let options = options.collect::<Vec<_>>().join(", ");
                println!("{} on {} ({options})", mount.from, mount.on);
            }
            0
        }
        Err(e) => {
            tool.warn(e.describe());
            1
        }
    }
}

pub fn uptime(tool: &mut Tool, _: &[String]) -> Status {
    match system::uptime_ms() {
        Ok(ms) => {
            let seconds = ms / 1000;
            let load = system::load_average().map_or_else(String::new, |[one, five, fifteen]| {
                format!(", load averages: {one:.2} {five:.2} {fifteen:.2}")
            });
            println!(
                "up {}:{:02}:{:02}.{:03}{load}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60,
                ms % 1000
            );
            0
        }
        Err(e) => {
            tool.warn(e.describe());
            1
        }
    }
}

pub fn basename(tool: &mut Tool, args: &[String]) -> Status {
    let Some(path) = args.first() else {
        return tool.usage("string [suffix]");
    };
    let trimmed = path.trim_end_matches('/');
    let mut base = match trimmed.is_empty() {
        true => if path.is_empty() { "" } else { "/" }.to_string(),
        false => trimmed.rsplit('/').next().unwrap_or(trimmed).to_string(),
    };
    if let Some(suffix) = args.get(1)
        && base != *suffix
        && let Some(stripped) = base.strip_suffix(suffix.as_str())
    {
        base = stripped.to_string();
    }
    println!("{base}");
    0
}

pub fn dirname(tool: &mut Tool, args: &[String]) -> Status {
    let Some(path) = args.first() else {
        return tool.usage("string");
    };
    let trimmed = path.trim_end_matches('/');
    let dir = match trimmed.rfind('/') {
        None if path.starts_with('/') => "/",
        None => ".",
        Some(at) => match trimmed[..at].trim_end_matches('/') {
            "" => "/",
            d => d,
        },
    };
    println!("{dir}");
    0
}

pub fn pwd(tool: &mut Tool, _: &[String]) -> Status {
    match std::env::current_dir() {
        Ok(p) => {
            println!("{}", p.display());
            0
        }
        Err(e) => {
            tool.fail(".", &e);
            1
        }
    }
}

pub fn echo(tool: &mut Tool, args: &[String]) -> Status {
    let (newline, words) = match args.first().map(String::as_str) {
        Some("-n") => (false, &args[1..]),
        _ => (true, args),
    };
    let mut out = output();
    let _ = out.write_all(words.join(" ").as_bytes());
    if newline {
        let _ = out.write_all(b"\n");
    }
    finish(&mut out, tool)
}

pub fn yes(tool: &mut Tool, args: &[String]) -> Status {
    let line = match args.is_empty() {
        true => "y\n".to_string(),
        false => format!("{}\n", args.join(" ")),
    };
    let mut out = output();
    while out.write_all(line.as_bytes()).is_ok() {}
    tool.status
}

pub fn seq(tool: &mut Tool, args: &[String]) -> Status {
    let numbers: Option<Vec<i64>> = args.iter().map(|a| a.parse().ok()).collect();
    let (first, step, last) = match numbers.as_deref() {
        Some([last]) => (1, 1, *last),
        Some([first, last]) => (*first, 1, *last),
        Some([first, step, last]) if *step != 0 => (*first, *step, *last),
        _ => return tool.usage("[first [incr]] last"),
    };
    let mut out = output();
    let mut n = first;
    while (step > 0 && n <= last) || (step < 0 && n >= last) {
        if writeln!(out, "{n}").is_err() {
            break;
        }
        n += step;
    }
    finish(&mut out, tool)
}

pub fn tty(_: &mut Tool, _: &[String]) -> Status {
    match hxposix::terminal::is_terminal(0) {
        true => {
            println!("/dev/console");
            0
        }
        false => {
            println!("not a tty");
            1
        }
    }
}

pub fn hostname(tool: &mut Tool, args: &[String]) -> Status {
    match args {
        [] => {}
        [name] => {
            return match system::set_host_name(name) {
                Ok(()) => 0,
                Err(e) => {
                    tool.warn(format!("cannot name the host '{name}': {}", e.describe()));
                    1
                }
            };
        }
        _ => return tool.usage("[name]"),
    }
    match system::uname() {
        Ok(u) => {
            println!("{}", u.nodename);
            0
        }
        Err(_) => 1,
    }
}

pub fn test(tool: &mut Tool, args: &[String]) -> Status {
    match hxposix::test::run(&hxposix::test::OwnProcess, tool.name, args) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => {
            tool.warn(e);
            2
        }
    }
}

enum Kind {
    Text,
    Int,
    Long,
    Longs,
    Time,
}

const SYSCTLS: [(&str, Kind); 19] = [
    ("kern.ostype", Kind::Text),
    ("kern.osrelease", Kind::Text),
    ("kern.hostname", Kind::Text),
    ("kern.argmax", Kind::Int),
    ("kern.boottime", Kind::Time),
    ("kern.cp_time", Kind::Longs),
    ("kern.cp_times", Kind::Longs),
    ("hw.machine", Kind::Text),
    ("hw.model", Kind::Text),
    ("hw.ncpu", Kind::Int),
    ("hw.pagesize", Kind::Int),
    ("hw.physmem", Kind::Long),
    ("hw.usermem", Kind::Long),
    ("hw.realmem", Kind::Long),
    ("hw.gpu.names", Kind::Text),
    ("hw.gpu.loads", Kind::Longs),
    ("hw.energy", Kind::Long),
    ("vm.stats.vm.v_page_count", Kind::Int),
    ("vm.stats.vm.v_free_count", Kind::Int),
];

fn words<const N: usize>(bytes: &[u8]) -> impl Iterator<Item = [u8; N]> + '_ {
    bytes.as_chunks::<N>().0.iter().copied()
}

fn show_sysctl(kind: &Kind, bytes: &[u8]) -> String {
    match kind {
        Kind::Text => String::from_utf8_lossy(bytes.split(|&b| b == 0).next().unwrap_or(&[])).into_owned(),
        Kind::Int => words::<4>(bytes)
            .map(|w| i32::from_ne_bytes(w).to_string())
            .collect::<Vec<_>>()
            .join(" "),
        Kind::Long | Kind::Longs => words::<8>(bytes)
            .map(|w| i64::from_ne_bytes(w).to_string())
            .collect::<Vec<_>>()
            .join(" "),
        Kind::Time => {
            let seconds = bytes
                .get(..8)
                .and_then(|b| b.try_into().ok())
                .map_or(0, i64::from_ne_bytes);
            let micros = bytes
                .get(8..16)
                .and_then(|b| b.try_into().ok())
                .map_or(0, i64::from_ne_bytes);
            format!("{{ sec = {seconds}, usec = {micros} }}")
        }
    }
}

pub fn sysctl(tool: &mut Tool, args: &[String]) -> Status {
    let flags = match Flags::parse(args, "an") {
        Ok(f) if f.has('a') || !f.operands.is_empty() => f,
        _ => return tool.usage("[-n] name ... | -a"),
    };
    let names: Vec<&str> = match flags.has('a') {
        true => SYSCTLS.iter().map(|(n, _)| *n).collect(),
        false => flags.operands.iter().map(String::as_str).collect(),
    };
    let mut out = output();
    for name in names {
        let Some((_, kind)) = SYSCTLS.iter().find(|(n, _)| *n == name) else {
            tool.warn(format!("unknown oid '{name}'"));
            continue;
        };
        match system::sysctl(name) {
            Ok(bytes) => {
                let value = show_sysctl(kind, &bytes);
                let line = match flags.has('n') {
                    true => format!("{value}\n"),
                    false => format!("{name}: {value}\n"),
                };
                let _ = out.write_all(line.as_bytes());
            }
            Err(_) if flags.has('a') => {}
            Err(e) => tool.warn(format!("{name}: {}", e.describe())),
        }
    }
    finish(&mut out, tool)
}
