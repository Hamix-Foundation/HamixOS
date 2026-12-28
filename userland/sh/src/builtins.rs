use hxposix::fd;
use hxposix::process;
use hxposix::signal::{self, SIGCONT};
use hxposix::terminal;

use std::sync::Arc;

use crate::parser::Aliases;
use crate::shell::{Control, OPTION_LETTERS, Shell, join_path};
use crate::syntax::is_name;

type Ran = Result<i32, Control>;

const SPECIAL: [&str; 15] = [
    ":", ".", "break", "continue", "eval", "exec", "exit", "export", "readonly", "return", "set", "shift", "times",
    "trap", "unset",
];

const REGULAR: [&str; 23] = [
    "alias", "unalias", "bg", "cd", "command", "echo", "false", "fg", "getopts", "help", "jobs", "kill", "local",
    "pwd", "read", "test", "[", "true", "type", "ulimit", "umask", "wait", "source",
];

struct LimitKind {
    letter: char,
    resource: i32,
    unit: u64,
    title: &'static str,
}

const LIMITS: [LimitKind; 7] = [
    LimitKind {
        letter: 'c',
        resource: 4,
        unit: 512,
        title: "core file size (blocks)",
    },
    LimitKind {
        letter: 'd',
        resource: 2,
        unit: 1024,
        title: "data seg size (kbytes)",
    },
    LimitKind {
        letter: 'f',
        resource: 1,
        unit: 512,
        title: "file size (blocks)",
    },
    LimitKind {
        letter: 'n',
        resource: 8,
        unit: 1,
        title: "open files",
    },
    LimitKind {
        letter: 's',
        resource: 3,
        unit: 1024,
        title: "stack size (kbytes)",
    },
    LimitKind {
        letter: 't',
        resource: 0,
        unit: 1,
        title: "cpu time (seconds)",
    },
    LimitKind {
        letter: 'v',
        resource: 10,
        unit: 1024,
        title: "virtual memory (kbytes)",
    },
];

pub fn is_special(name: &str) -> bool {
    SPECIAL.contains(&name)
}

pub fn is_builtin(name: &str) -> bool {
    is_special(name) || REGULAR.contains(&name)
}

fn usage(sh: &Shell, text: &str) -> i32 {
    sh.error(&format!("usage: {text}"));
    2
}

fn put_out(sh: &mut Shell, name: &str, text: &str) -> i32 {
    match sh.fds.write(1, text.as_bytes()) {
        Ok(()) => 0,
        Err(e) => {
            sh.error(&format!("{name}: {e}"));
            1
        }
    }
}

pub fn run(sh: &mut Shell, name: &str, args: &[String]) -> Ran {
    match name {
        ":" | "true" => Ok(0),
        "false" => Ok(1),
        "." | "source" => dot(sh, args),
        "break" | "continue" => loop_jump(sh, name, args),
        "eval" => {
            sh.eval_text(&args.join(" "))?;
            Ok(sh.status)
        }
        "exec" => exec(sh, args),
        "exit" => {
            if let Some(code) = args.first() {
                sh.status = code.parse::<i32>().map(|c| c & 0xff).unwrap_or(2);
            }
            Err(Control::Exit)
        }
        "export" | "readonly" => export(sh, name, args),
        "return" => {
            if let Some(code) = args.first() {
                sh.status = code.parse::<i32>().map(|c| c & 0xff).unwrap_or(2);
            }
            Err(Control::Return)
        }
        "set" => set(sh, args),
        "shift" => {
            let n = args.first().map_or(Ok(1), |a| a.parse::<usize>());
            match n {
                Ok(n) if n <= sh.positional.len() => {
                    sh.positional.drain(..n);
                    Ok(0)
                }
                _ => {
                    sh.error("shift: bad count");
                    Ok(1)
                }
            }
        }
        "trap" => trap(sh, args),
        "times" => times(sh, args),
        "ulimit" => ulimit(sh, args),
        "unset" => unset(sh, args),
        "cd" => cd(sh, args),
        "pwd" => {
            let line = format!("{}\n", sh.pwd);
            Ok(put_out(sh, name, &line))
        }
        "echo" => {
            let (newline, words) = match args.first().map(String::as_str) {
                Some("-n") => (false, &args[1..]),
                _ => (true, args),
            };
            let mut text = words.join(" ");
            if newline {
                text.push('\n');
            }
            Ok(put_out(sh, name, &text))
        }
        "test" | "[" => Ok(match hxposix::test::run(sh, name, args) {
            Ok(true) => 0,
            Ok(false) => 1,
            Err(message) => {
                sh.error(&format!("{name}: {message}"));
                2
            }
        }),
        "read" => read(sh, args),
        "command" => command(sh, args),
        "type" => Ok(args.iter().fold(0, |status, a| status.max(describe(sh, a, true)))),
        "jobs" => jobs(sh, args),
        "fg" => fg(sh, args),
        "bg" => bg(sh, args),
        "wait" => wait(sh, args),
        "kill" => kill(sh, args),
        "umask" => umask(sh, args),
        "local" => local(sh, args),
        "getopts" => getopts(sh, args),
        "alias" => alias(sh, args),
        "unalias" => unalias(sh, args),
        "help" => {
            let mut names: Vec<&str> = SPECIAL.iter().chain(REGULAR.iter()).copied().collect();
            names.sort_unstable();
            sh.say(
                1,
                &format!(
                    "HamixOS shell (POSIX sh). Builtin commands:\n  {}\nOther commands live in /bin (see 'ls /bin').\n",
                    names.join(" ")
                ),
            );
            Ok(0)
        }
        _ => Ok(127),
    }
}

fn find_script(sh: &mut Shell, name: &str) -> Option<String> {
    if name.contains('/') {
        return Some(sh.resolve(name));
    }
    let path = sh.var("PATH").unwrap_or("").to_string();
    path.split(':')
        .map(|dir| sh.resolve(&join_path(dir, name)))
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file()))
}

fn dot(sh: &mut Shell, args: &[String]) -> Ran {
    let Some(name) = args.first() else {
        return Ok(usage(sh, ". file"));
    };
    let text = find_script(sh, name).and_then(|p| std::fs::read_to_string(p).ok());
    let Some(text) = text else {
        sh.error(&format!(".: {name}: not found"));
        sh.status = 1;
        return Err(Control::Error);
    };
    let positional = match args.len() > 1 {
        true => Some(std::mem::replace(&mut sh.positional, args[1..].to_vec())),
        false => None,
    };
    sh.functions_depth += 1;
    let result = sh.eval_text(&text);
    sh.functions_depth -= 1;
    if let Some(p) = positional {
        sh.positional = p;
    }
    match result {
        Ok(()) | Err(Control::Return) => Ok(sh.status),
        Err(other) => Err(other),
    }
}

fn loop_jump(sh: &mut Shell, name: &str, args: &[String]) -> Ran {
    let n = match args.first().map(|a| a.parse::<u32>()) {
        None => 1,
        Some(Ok(n)) if n > 0 => n,
        _ => return Ok(usage(sh, &format!("{name} [n]"))),
    };
    if sh.loops == 0 {
        return Ok(0);
    }
    let n = n.min(sh.loops);
    Err(match name {
        "break" => Control::Break(n),
        _ => Control::Continue(n),
    })
}

fn exec(sh: &mut Shell, args: &[String]) -> Ran {
    let Some(name) = args.first() else {
        return Ok(0);
    };
    let Some(path) = sh.find_command(name) else {
        sh.error(&format!("exec: {name}: not found"));
        sh.status = 127;
        return Err(Control::Exit);
    };
    if let Err(e) = sh.fds.install() {
        sh.error(&format!("exec: {e}"));
        return Ok(1);
    }
    let env = sh.environment(&[]);
    let e = process::execute(&path, args, &env);
    sh.error(&format!("exec: {name}: {e}"));
    sh.status = 126;
    Err(Control::Exit)
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn export(sh: &mut Shell, name: &str, args: &[String]) -> Ran {
    let names: Vec<&String> = args.iter().filter(|a| *a != "-p").collect();
    if names.is_empty() {
        let mut listed: Vec<(&String, &crate::shell::Var)> = sh
            .vars
            .iter()
            .filter(|(_, v)| if name == "export" { v.exported } else { v.readonly })
            .collect();
        listed.sort_by(|a, b| a.0.cmp(b.0));
        let text: String = listed
            .iter()
            .map(|(k, v)| format!("{name} {k}={}\n", quote(&v.value)))
            .collect();
        sh.say(1, &text);
        return Ok(0);
    }
    let mut status = 0;
    for arg in names {
        let (key, value) = match arg.split_once('=') {
            Some((k, v)) => (k, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        if !is_name(key) {
            sh.error(&format!("{name}: {key}: bad variable name"));
            status = 1;
            continue;
        }
        if let Some(value) = value
            && let Err(message) = sh.set_var(key, value)
        {
            sh.error(&message);
            status = 1;
            continue;
        }
        match name {
            "export" => sh.export(key),
            _ => {
                if !sh.vars.contains_key(key) {
                    let _ = sh.set_var(key, String::new());
                }
                if let Some(v) = sh.vars.get_mut(key) {
                    v.readonly = true;
                }
            }
        }
    }
    Ok(status)
}

fn set(sh: &mut Shell, args: &[String]) -> Ran {
    if args.is_empty() {
        let mut names: Vec<&String> = sh.vars.keys().collect();
        names.sort();
        let text: String = names
            .iter()
            .map(|k| format!("{k}={}\n", quote(&sh.vars[*k].value)))
            .collect();
        sh.say(1, &text);
        return Ok(0);
    }
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        let on = arg.starts_with('-');
        if arg == "--" {
            sh.positional = args[i + 1..].to_vec();
            return Ok(0);
        }
        if !(on || arg.starts_with('+')) || arg.len() == 1 {
            break;
        }
        if &arg[1..] == "o" {
            i += 1;
            match args.get(i) {
                None => {
                    let text: String = OPTION_LETTERS
                        .iter()
                        .map(|&(l, name)| {
                            let state = sh.options.flag(l).is_some_and(|f| *f);
                            format!("{name:<12}{}\n", if state { "on" } else { "off" })
                        })
                        .collect();
                    sh.say(1, &text);
                }
                Some(name) => match OPTION_LETTERS.iter().find(|(_, n)| n == name) {
                    Some(&(letter, _)) => {
                        if let Some(flag) = sh.options.flag(letter) {
                            *flag = on;
                        }
                    }
                    None => {
                        sh.error(&format!("set: {name}: bad option"));
                        return Ok(2);
                    }
                },
            }
            i += 1;
            continue;
        }
        for letter in arg[1..].chars() {
            match sh.options.flag(letter) {
                Some(flag) if letter != 'i' => *flag = on,
                _ => {
                    sh.error(&format!("set: -{letter}: bad option"));
                    return Ok(2);
                }
            }
        }
        i += 1;
    }
    if i < args.len() {
        sh.positional = args[i..].to_vec();
    }
    Ok(0)
}

fn signal_of(name: &str) -> Option<i32> {
    match name {
        "EXIT" | "0" => Some(0),
        other => signal::number(other).filter(|&n| n > 0),
    }
}

fn reset_disposition(sh: &Shell, number: i32) {
    let managed = [signal::SIGQUIT, signal::SIGTSTP, signal::SIGTTIN, signal::SIGTTOU];
    let _ = match number {
        signal::SIGINT if sh.options.interactive => signal::catch(number),
        n if sh.options.interactive && managed.contains(&n) => signal::ignore(n),
        n => signal::default(n),
    };
}

fn trap(sh: &mut Shell, args: &[String]) -> Ran {
    if args.is_empty() {
        let text: String = sh
            .traps
            .iter()
            .map(|(n, action)| {
                let name = match n {
                    0 => "EXIT",
                    n => signal::name(*n).unwrap_or("?"),
                };
                format!("trap -- {} {name}\n", quote(action))
            })
            .collect();
        sh.say(1, &text);
        return Ok(0);
    }
    let (action, signals) = match args[0].parse::<i32>() {
        Ok(_) => ("-", args),
        Err(_) => (args[0].as_str(), &args[1..]),
    };
    let mut status = 0;
    for name in signals {
        let Some(number) = signal_of(name) else {
            sh.error(&format!("trap: {name}: bad signal"));
            status = 1;
            continue;
        };
        match action {
            "-" => {
                sh.traps.remove(&number);
                if number > 0 {
                    reset_disposition(sh, number);
                }
            }
            action => {
                sh.traps.insert(number, action.to_string());
                if number > 0 {
                    let _ = match action.is_empty() {
                        true => signal::ignore(number),
                        false => signal::catch(number),
                    };
                }
            }
        }
    }
    Ok(status)
}

fn unset(sh: &mut Shell, args: &[String]) -> Ran {
    let (functions, names) = match args.first().map(String::as_str) {
        Some("-f") => (true, &args[1..]),
        Some("-v") => (false, &args[1..]),
        _ => (false, args),
    };
    let mut status = 0;
    for name in names {
        if functions {
            sh.functions.remove(name);
        } else if let Err(message) = sh.unset_var(name) {
            sh.error(&message);
            status = 1;
        }
    }
    Ok(status)
}

fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    format!("/{}", parts.join("/"))
}

fn cd(sh: &mut Shell, args: &[String]) -> Ran {
    let args: Vec<&String> = args.iter().filter(|a| *a != "-L" && *a != "-P").collect();
    let (target, show) = match args.first().map(|a| a.as_str()) {
        None => match sh.var("HOME") {
            Some(home) if !home.is_empty() => (home.to_string(), false),
            _ => {
                sh.error("cd: HOME not set");
                return Ok(1);
            }
        },
        Some("-") => match sh.var("OLDPWD") {
            Some(old) => (old.to_string(), true),
            None => {
                sh.error("cd: OLDPWD not set");
                return Ok(1);
            }
        },
        Some(dir) => (dir.to_string(), false),
    };
    let mut candidates = Vec::new();
    let relative = !target.starts_with('/') && !target.starts_with("./") && !target.starts_with("../");
    if relative && target != "." && target != ".." {
        for base in sh.var("CDPATH").unwrap_or("").split(':').filter(|b| !b.is_empty()) {
            candidates.push((normalize(&sh.resolve(&join_path(base, &target))), true));
        }
    }
    candidates.push((normalize(&sh.resolve(&target)), show));
    for (path, print) in candidates {
        if !std::fs::metadata(&path).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        if let Err(e) = fd::access(&path, fd::X_OK) {
            sh.error(&format!("cd: {target}: {e}"));
            return Ok(1);
        }
        let old = std::mem::replace(&mut sh.pwd, path.clone());
        let _ = sh.set_var("OLDPWD", old);
        let _ = sh.set_var("PWD", path.clone());
        sh.change_process_directory();
        if print {
            sh.say(1, &format!("{path}\n"));
        }
        return Ok(0);
    }
    let reason = match std::fs::metadata(sh.resolve(&target)) {
        Ok(_) => "not a directory",
        Err(_) => "no such file or directory",
    };
    sh.error(&format!("cd: {target}: {reason}"));
    Ok(1)
}

fn read(sh: &mut Shell, args: &[String]) -> Ran {
    let mut raw = false;
    let mut names = Vec::new();
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "-r" => raw = true,
            "-p" => {
                i += 1;
                if let Some(prompt) = args.get(i) {
                    sh.say(2, prompt);
                }
            }
            other => names.push(other.to_string()),
        }
        i += 1;
    }
    if names.is_empty() {
        names.push("REPLY".into());
    }
    let mut line = String::new();
    let mut ended = false;
    loop {
        match sh.fds.read_line(0) {
            Ok(Some(bytes)) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                if !raw && text.ends_with('\\') {
                    line.push_str(&text[..text.len() - 1]);
                    continue;
                }
                line.push_str(&text);
                break;
            }
            Ok(None) => {
                ended = true;
                break;
            }
            Err(e) => {
                sh.error(&format!("read: {e}"));
                return Ok(2);
            }
        }
    }
    let line = match raw {
        true => line,
        false => {
            let mut out = String::new();
            let mut chars = line.chars();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => out.extend(chars.next()),
                    c => out.push(c),
                }
            }
            out
        }
    };
    let ifs = sh.var("IFS").unwrap_or(" \t\n").to_string();
    let is_ifs = |c: char| ifs.contains(c);
    let mut rest = line.trim_start_matches(|c: char| is_ifs(c) && c.is_whitespace());
    for (k, name) in names.iter().enumerate() {
        let value = if k + 1 == names.len() {
            let v = rest.trim_end_matches(|c: char| is_ifs(c) && c.is_whitespace());
            rest = "";
            v.to_string()
        } else {
            let end = rest.find(is_ifs).unwrap_or(rest.len());
            let v = rest[..end].to_string();
            rest = rest[end..].trim_start_matches(|c: char| is_ifs(c) && c.is_whitespace());
            if let Some(stripped) = rest.strip_prefix(|c: char| is_ifs(c) && !c.is_whitespace()) {
                rest = stripped.trim_start_matches(|c: char| is_ifs(c) && c.is_whitespace());
            }
            v
        };
        if let Err(message) = sh.set_var(name, value) {
            sh.error(&message);
            return Ok(2);
        }
    }
    Ok(i32::from(ended && line.is_empty()))
}

fn describe(sh: &mut Shell, name: &str, verbose: bool) -> i32 {
    let text = if sh.functions.contains_key(name) {
        match verbose {
            true => format!("{name} is a function"),
            false => name.to_string(),
        }
    } else if is_builtin(name) {
        match verbose {
            true => format!("{name} is a shell builtin"),
            false => name.to_string(),
        }
    } else {
        match sh.find_command(name) {
            Some(path) if verbose => format!("{name} is {path}"),
            Some(path) => path,
            None => {
                if verbose {
                    sh.error(&format!("{name}: not found"));
                }
                return 1;
            }
        }
    };
    sh.say(1, &format!("{text}\n"));
    0
}

fn command(sh: &mut Shell, args: &[String]) -> Ran {
    match args.first().map(String::as_str) {
        Some("-v") => Ok(args[1..].iter().fold(0, |s, a| s.max(describe(sh, a, false)))),
        Some("-V") => Ok(args[1..].iter().fold(0, |s, a| s.max(describe(sh, a, true)))),
        None => Ok(0),
        Some(_) => {
            let args = match args[0].as_str() {
                "-p" => &args[1..],
                _ => args,
            };
            let Some(name) = args.first() else { return Ok(0) };
            if is_builtin(name) {
                return run(sh, name, &args[1..]);
            }
            sh.run_external(args)?;
            Ok(sh.status)
        }
    }
}

fn job_state(job: &crate::jobs::Job) -> &'static str {
    match (job.done(), job.stopped) {
        (true, _) => "Done",
        (false, true) => "Stopped",
        (false, false) => "Running",
    }
}

fn jobs(sh: &mut Shell, args: &[String]) -> Ran {
    let pids_only = args.iter().any(|a| a == "-p");
    let long = args.iter().any(|a| a == "-l");
    for job in &mut sh.jobs.list {
        job.poll();
    }
    let mut text = String::new();
    for job in &sh.jobs.list {
        if pids_only {
            for pid in job.pids() {
                text.push_str(&format!("{pid}\n"));
            }
            continue;
        }
        let pid = match long {
            true => job.group.map(|g| format!("{g} ")).unwrap_or_default(),
            false => String::new(),
        };
        text.push_str(&format!(
            "[{}]{} {pid}{:<10}\t{}\n",
            job.id,
            sh.jobs.marker(job.id),
            job_state(job),
            job.text
        ));
    }
    sh.say(1, &text);
    sh.jobs.list.retain(|j| !j.done());
    Ok(0)
}

fn chosen(sh: &mut Shell, name: &str, args: &[String]) -> Option<crate::jobs::Job> {
    let spec = args.first().map(String::as_str).unwrap_or("%+");
    let id = sh.jobs.find(spec);
    match id.and_then(|id| sh.jobs.take(id)) {
        Some(job) => Some(job),
        None => {
            sh.error(&format!("{name}: {spec}: no such job"));
            None
        }
    }
}

fn fg(sh: &mut Shell, args: &[String]) -> Ran {
    let Some(mut job) = chosen(sh, "fg", args) else {
        return Ok(1);
    };
    if let (Some(group), Some(t)) = (job.group, &sh.terminal)
        && sh.job_control
    {
        let _ = terminal::set_foreground(t.fd, group);
    }
    sh.say(1, &format!("{}\n", job.text));
    if job.stopped
        && let Some(group) = job.group
    {
        let _ = process::signal_group(group, SIGCONT);
    }
    job.stopped = false;
    sh.text.clone_from(&job.text);
    sh.wait_foreground(job)?;
    Ok(sh.status)
}

fn bg(sh: &mut Shell, args: &[String]) -> Ran {
    let Some(mut job) = chosen(sh, "bg", args) else {
        return Ok(1);
    };
    if let Some(group) = job.group {
        let _ = process::signal_group(group, SIGCONT);
    }
    job.stopped = false;
    sh.say(1, &format!("[{}] {} &\n", job.id, job.text));
    let id = job.id;
    sh.jobs.list.push(job);
    sh.jobs.list.sort_by_key(|j| j.id == id);
    Ok(0)
}

fn wait(sh: &mut Shell, args: &[String]) -> Ran {
    if args.is_empty() {
        let jobs: Vec<_> = std::mem::take(&mut sh.jobs.list);
        for mut job in jobs {
            if job.stopped {
                sh.jobs.list.push(job);
                continue;
            }
            job.wait(false);
        }
        return Ok(0);
    }
    let mut status = 0;
    for spec in args {
        let found = sh.jobs.find(spec).and_then(|id| sh.jobs.take(id));
        status = match found {
            Some(mut job) => match job.wait(false) {
                crate::jobs::Outcome::Finished { status, .. } => status,
                crate::jobs::Outcome::Stopped(_) => 128 + signal::SIGTSTP,
            },
            None => match spec.parse::<i32>() {
                Ok(pid) => match process::wait(pid, process::Wait::BLOCK) {
                    Ok(Some((_, s))) => s.code(),
                    _ => 127,
                },
                Err(_) => 127,
            },
        };
    }
    Ok(status)
}

fn kill(sh: &mut Shell, args: &[String]) -> Ran {
    let mut number = signal::SIGTERM;
    let mut targets = args;
    match args.first().map(String::as_str) {
        Some("-l") => {
            let text = match args.get(1).and_then(|s| s.parse::<i32>().ok()) {
                Some(status) => format!("{}\n", signal::name(status & 0x7f).unwrap_or("?")),
                None => {
                    let names: Vec<&str> = (1..signal::COUNT).filter_map(signal::name).collect();
                    format!("{}\n", names.join(" "))
                }
            };
            sh.say(1, &text);
            return Ok(0);
        }
        Some("-s") => {
            let Some(n) = args.get(1).and_then(|s| signal::number(s)) else {
                return Ok(usage(sh, "kill [-s signal | -signal] pid | %job ..."));
            };
            number = n;
            targets = &args[2..];
        }
        Some(flag) if flag.starts_with('-') && flag.len() > 1 => {
            let Some(n) = signal::number(&flag[1..]) else {
                sh.error(&format!("kill: {flag}: bad signal"));
                return Ok(1);
            };
            number = n;
            targets = &args[1..];
        }
        _ => {}
    }
    if targets.is_empty() {
        return Ok(usage(sh, "kill [-s signal | -signal] pid | %job ..."));
    }
    let mut status = 0;
    for target in targets {
        let sent = match target.starts_with('%') {
            true => match sh
                .jobs
                .find(target)
                .and_then(|id| sh.jobs.list.iter().find(|j| j.id == id))
            {
                Some(job) => match job.group {
                    Some(group) => process::signal_group(group, number),
                    None => Err(hxposix::ESRCH),
                },
                None => Err(hxposix::ESRCH),
            },
            false => match target.parse() {
                Ok(pid) => process::signal(pid, number),
                Err(_) => Err(hxposix::EINVAL),
            },
        };
        if let Err(e) = sent {
            sh.error(&format!("kill: {target}: {e}"));
            status = 1;
        }
    }
    Ok(status)
}

fn clock_text(ticks: u64, per_second: u64) -> String {
    let per_second = per_second.max(1);
    let minutes = ticks / (per_second * 60);
    let micros = (ticks % (per_second * 60)) * 1_000_000 / per_second;
    format!("{minutes}m{}.{:06}s", micros / 1_000_000, micros % 1_000_000)
}

fn times(sh: &mut Shell, args: &[String]) -> Ran {
    if !args.is_empty() {
        return Ok(usage(sh, "times"));
    }
    let t = hxposix::resource::times();
    let clock = |ticks| clock_text(ticks, t.ticks_per_second);
    sh.say(
        1,
        &format!(
            "{} {}\n{} {}\n",
            clock(t.user),
            clock(t.system),
            clock(t.children_user),
            clock(t.children_system)
        ),
    );
    Ok(0)
}

fn limit_text(value: u64, unit: u64) -> String {
    match value {
        hxposix::resource::UNLIMITED => "unlimited".to_string(),
        v => (v / unit).to_string(),
    }
}

fn ulimit(sh: &mut Shell, args: &[String]) -> Ran {
    let (mut hard, mut soft, mut all) = (false, false, false);
    let mut chosen: Option<&LimitKind> = None;
    let mut value: Option<&String> = None;
    for arg in args {
        match arg.strip_prefix('-') {
            Some(letters) if !letters.is_empty() && value.is_none() => {
                for letter in letters.chars() {
                    match letter {
                        'H' => hard = true,
                        'S' => soft = true,
                        'a' => all = true,
                        l => match LIMITS.iter().find(|k| k.letter == l) {
                            Some(k) => chosen = Some(k),
                            None => return Ok(usage(sh, "ulimit [-HS] [-a | -cdfnstv] [limit]")),
                        },
                    }
                }
            }
            _ if value.is_none() => value = Some(arg),
            _ => return Ok(usage(sh, "ulimit [-HS] [-a | -cdfnstv] [limit]")),
        }
    }
    let read_hard = hard && !soft;
    let shown = |limit: hxposix::resource::Limit| match read_hard {
        true => limit.maximum,
        false => limit.current,
    };
    if all {
        for kind in &LIMITS {
            let text = hxposix::resource::limit(kind.resource)
                .map(|l| limit_text(shown(l), kind.unit))
                .unwrap_or_else(|_| "?".to_string());
            sh.say(1, &format!("{:<28}(-{}) {}\n", kind.title, kind.letter, text));
        }
        return Ok(0);
    }
    let kind = chosen.unwrap_or(&LIMITS[2]);
    let Ok(old) = hxposix::resource::limit(kind.resource) else {
        sh.error("ulimit: cannot read the limit");
        return Ok(1);
    };
    let Some(text) = value else {
        sh.say(1, &format!("{}\n", limit_text(shown(old), kind.unit)));
        return Ok(0);
    };
    let wanted = match text.as_str() {
        "unlimited" => hxposix::resource::UNLIMITED,
        number => match number.parse::<u64>().ok().and_then(|n| n.checked_mul(kind.unit)) {
            Some(v) => v,
            None => {
                sh.error(&format!("ulimit: {number}: bad limit"));
                return Ok(1);
            }
        },
    };
    let both = !hard && !soft;
    let new = hxposix::resource::Limit {
        current: if soft || both { wanted } else { old.current },
        maximum: if hard || both { wanted } else { old.maximum },
    };
    match hxposix::resource::set_limit(kind.resource, new) {
        Ok(()) => Ok(0),
        Err(e) => {
            sh.error(&format!("ulimit: {e}"));
            Ok(1)
        }
    }
}

fn umask(sh: &mut Shell, args: &[String]) -> Ran {
    let symbolic = args.first().is_some_and(|a| a == "-S");
    let args = if symbolic { &args[1..] } else { args };
    let current = u32::from(fd::umask());
    let Some(spec) = args.first() else {
        let text = match symbolic {
            true => hxposix::mode::symbolic(!current & 0o777),
            false => format!("{current:04o}"),
        };
        sh.say(1, &format!("{text}\n"));
        return Ok(0);
    };
    let mask = match spec.bytes().all(|b| b.is_ascii_digit()) {
        true => u32::from_str_radix(spec, 8).ok(),
        false => hxposix::mode::apply(spec, !current & 0o777, true, 0)
            .ok()
            .map(|allowed| !allowed & 0o777),
    };
    match mask.and_then(|m| u16::try_from(m & 0o777).ok()) {
        Some(mask) => {
            fd::set_umask(mask);
            Ok(0)
        }
        None => {
            sh.error(&format!("umask: {spec}: bad mask"));
            Ok(1)
        }
    }
}

fn local(sh: &mut Shell, args: &[String]) -> Ran {
    if sh.locals.is_empty() {
        sh.error("local: not in a function");
        return Ok(1);
    }
    for arg in args {
        let (name, value) = match arg.split_once('=') {
            Some((k, v)) => (k.to_string(), Some(v.to_string())),
            None => (arg.clone(), None),
        };
        if !is_name(&name) {
            sh.error(&format!("local: {name}: bad variable name"));
            return Ok(1);
        }
        let old = sh.vars.get(&name).cloned();
        if let Some(frame) = sh.locals.last_mut()
            && !frame.iter().any(|(k, _)| *k == name)
        {
            frame.push((name.clone(), old));
        }
        if let Some(value) = value
            && let Err(message) = sh.set_var(&name, value)
        {
            sh.error(&message);
            return Ok(1);
        }
    }
    Ok(0)
}

fn getopts(sh: &mut Shell, args: &[String]) -> Ran {
    let [spec, name, rest @ ..] = args else {
        return Ok(usage(sh, "getopts optstring name [arg...]"));
    };
    let words: Vec<String> = match rest.is_empty() {
        true => sh.positional.clone(),
        false => rest.to_vec(),
    };
    let index: usize = sh.var("OPTIND").and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
    let offset: usize = sh.var("HX_OPTPOS").and_then(|v| v.parse().ok()).unwrap_or(1);
    let silent = spec.starts_with(':');
    let finish = |sh: &mut Shell, index: usize| {
        let _ = sh.set_var("OPTIND", index.to_string());
        let _ = sh.set_var(name, "?".into());
        let _ = sh.unset_var("HX_OPTPOS");
        Ok(1)
    };
    let Some(word) = words.get(index - 1) else {
        return finish(sh, index);
    };
    if word == "--" {
        return finish(sh, index + 1);
    }
    if !word.starts_with('-') || word.len() < 2 {
        return finish(sh, index);
    }
    let chars: Vec<char> = word.chars().collect();
    let Some(&letter) = chars.get(offset) else {
        return finish(sh, index);
    };
    let (mut next_index, mut next_offset) = match offset + 1 < chars.len() {
        true => (index, offset + 1),
        false => (index + 1, 1),
    };
    let known = spec.find(letter).filter(|_| letter != ':');
    let wants_argument = known.is_some_and(|at| spec[at + letter.len_utf8()..].starts_with(':'));
    let mut result = letter.to_string();
    let _ = sh.unset_var("OPTARG");
    if known.is_none() {
        if silent {
            let _ = sh.set_var("OPTARG", letter.to_string());
        } else {
            sh.error(&format!("illegal option -- {letter}"));
        }
        result = "?".into();
    } else if wants_argument {
        let argument = match offset + 1 < chars.len() {
            true => Some(chars[offset + 1..].iter().collect::<String>()),
            false => words.get(index).cloned().inspect(|_| next_index += 1),
        };
        next_index = if offset + 1 < chars.len() {
            index + 1
        } else {
            next_index
        };
        next_offset = 1;
        match argument {
            Some(a) => {
                let _ = sh.set_var("OPTARG", a);
            }
            None if silent => {
                let _ = sh.set_var("OPTARG", letter.to_string());
                result = ":".into();
            }
            None => {
                sh.error(&format!("option requires an argument -- {letter}"));
                result = "?".into();
            }
        }
    }
    let _ = sh.set_var("OPTIND", next_index.to_string());
    let _ = sh.set_var("HX_OPTPOS", next_offset.to_string());
    let _ = sh.set_var(name, result);
    Ok(0)
}

fn alias(sh: &mut Shell, args: &[String]) -> Ran {
    if args.is_empty() {
        let mut names: Vec<(&String, &String)> = sh.aliases.iter().collect();
        names.sort_unstable();
        let listing: String = names.iter().map(|(k, v)| format!("{k}={}\n", quote(v))).collect();
        sh.say(1, &listing);
        return Ok(0);
    }
    let mut status = 0;
    for arg in args {
        match arg.split_once('=') {
            Some((name, value)) => {
                Arc::make_mut(&mut sh.aliases).insert(name.to_string(), value.to_string());
            }
            None => match sh.aliases.get(arg) {
                Some(value) => sh.say(1, &format!("{arg}={}\n", quote(value))),
                None => {
                    sh.error(&format!("alias: {arg}: not found"));
                    status = 1;
                }
            },
        }
    }
    Ok(status)
}

fn unalias(sh: &mut Shell, args: &[String]) -> Ran {
    match args.first().map(String::as_str) {
        None => return Ok(usage(sh, "unalias -a | name ...")),
        Some("-a") => {
            sh.aliases = Aliases::default();
            return Ok(0);
        }
        Some(_) => {}
    }
    let mut status = 0;
    for name in args {
        if Arc::make_mut(&mut sh.aliases).remove(name).is_none() {
            sh.error(&format!("unalias: {name}: not found"));
            status = 1;
        }
    }
    Ok(status)
}
