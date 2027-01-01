mod arith;
mod builtins;
mod editor;
mod expand;
mod io;
mod jobs;
mod parser;
mod shell;
mod syntax;

use std::sync::Arc;

use hxposix::fd::{self, Fd};
use hxposix::process;
use hxposix::signal::{self, SIGINT, SIGQUIT, SIGTSTP, SIGTTIN, SIGTTOU};
use hxposix::terminal;

use editor::{Candidate, Editor, Read};
use parser::{ParseError, Parser};
use shell::{Control, NAME, Shell, TerminalState};

const PROFILE: &str = "/etc/profile";
const PROMISES: &str = "stdio rpath wpath cpath fattr flock getpw tty proc exec";
const DEFAULT_PATH: &str = "/bin:/usr/bin:/usr/local/bin";

enum Input {
    Editor(Editor),
    Text { lines: Vec<String>, at: usize },
    Stream(Fd),
}

enum Line {
    Text(String),
    Interrupted,
    End,
}

impl Input {
    fn next_line(&mut self, shell: &mut Shell, prompt: &str) -> Line {
        match self {
            Input::Editor(editor) => {
                let prompt = shell.expand_prompt(prompt);
                editor.write_history_to(editor::history_path(shell.var("HISTFILE"), shell.var("HOME")));
                let mut complete = |word: &str, command: bool| completions(shell, word, command);
                match editor.read_line(&prompt, &mut complete) {
                    Read::Line(text) => Line::Text(text),
                    Read::Interrupted => Line::Interrupted,
                    Read::End => Line::End,
                }
            }
            Input::Text { lines, at } => match lines.get(*at) {
                Some(line) => {
                    *at += 1;
                    Line::Text(line.clone())
                }
                None => Line::End,
            },
            Input::Stream(fd) => match fd::read_line(*fd) {
                Ok(Some(bytes)) => Line::Text(String::from_utf8_lossy(&bytes).into_owned()),
                _ => Line::End,
            },
        }
    }
}

fn completions(shell: &mut Shell, word: &str, command: bool) -> Vec<Candidate> {
    if command {
        let mut names: Vec<String> = shell.functions.keys().cloned().collect();
        names.extend(
            [
                "cd", "echo", "exit", "export", "jobs", "fg", "bg", "read", "set", "wait", "help",
            ]
            .iter()
            .map(|s| s.to_string()),
        );
        let path = shell.var("PATH").unwrap_or(DEFAULT_PATH).to_string();
        for dir in path.split(':') {
            if let Ok(entries) = std::fs::read_dir(shell.resolve(dir)) {
                names.extend(entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()));
            }
        }
        return names
            .into_iter()
            .filter(|n| n.starts_with(word))
            .map(|text| Candidate { text, directory: false })
            .collect();
    }
    let (dir, prefix) = match word.rfind('/') {
        Some(at) => (&word[..=at], &word[at + 1..]),
        None => ("", word),
    };
    let listed = match dir {
        "" => shell.pwd.clone(),
        d => shell.resolve(d),
    };
    let Ok(entries) = std::fs::read_dir(listed) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let visible = !name.starts_with('.') || prefix.starts_with('.');
            (visible && name.starts_with(prefix)).then(|| Candidate {
                text: format!("{dir}{name}"),
                directory: e.file_type().is_ok_and(|t| t.is_dir()),
            })
        })
        .collect()
}

fn run_top(shell: &mut Shell, command: &syntax::Command) -> Option<i32> {
    if shell.options.noexec && !shell.options.interactive {
        return None;
    }
    match shell.run(command) {
        Ok(()) | Err(Control::Break(_) | Control::Continue(_) | Control::Return) => None,
        Err(Control::Exit) => Some(shell.status),
        Err(Control::Error) if !shell.options.interactive => Some(shell.status.max(1)),
        Err(Control::Interrupt) if !shell.options.interactive => Some(shell.status),
        Err(Control::Error | Control::Interrupt) => None,
    }
}

fn notify_jobs(shell: &mut Shell) {
    for job in &mut shell.jobs.list {
        job.poll();
    }
    let mut text = String::new();
    for job in shell.jobs.list.iter().filter(|j| j.done()) {
        text.push_str(&format!(
            "[{}]{} Done\t\t{}\n",
            job.id,
            shell.jobs.marker(job.id),
            job.text
        ));
    }
    if !text.is_empty() {
        shell.say(2, &text);
    }
    shell.jobs.list.retain(|j| !j.done());
}

fn char_offset_to_byte(text: &str, chars: usize) -> usize {
    text.char_indices().nth(chars).map_or(text.len(), |(at, _)| at)
}

fn interact(shell: &mut Shell, input: &mut Input) -> i32 {
    let mut buffer = String::new();
    loop {
        if shell.options.interactive && buffer.is_empty() {
            notify_jobs(shell);
        }
        let prompt_var = if buffer.is_empty() { "PS1" } else { "PS2" };
        let prompt = shell.var(prompt_var).unwrap_or("$ ").to_string();
        let line = match input.next_line(shell, &prompt) {
            Line::Text(line) => line,
            Line::Interrupted => {
                buffer.clear();
                shell.status = 130;
                continue;
            }
            Line::End => {
                if !buffer.trim().is_empty() {
                    shell.error("syntax error: unexpected end of file");
                    shell.status = 2;
                }
                return shell.status;
            }
        };
        if shell.options.verbose {
            shell.say(2, &format!("{line}\n"));
        }
        buffer.push_str(&line);
        buffer.push('\n');
        let mut parser = Parser::new(&buffer).with_aliases(&shell.aliases);
        let mut commands = Vec::new();
        let mut failure = None;
        let consumed = loop {
            let start = parser.offset();
            match parser.parse_line() {
                Ok(Some(command)) => commands.push(command),
                Ok(None) => break buffer.chars().count(),
                Err(ParseError::Incomplete) => break start,
                Err(ParseError::Syntax(message)) => {
                    failure = Some(message);
                    break buffer.chars().count();
                }
            }
        };
        buffer = buffer[char_offset_to_byte(&buffer, consumed)..].to_string();
        for command in &commands {
            if let Some(code) = run_top(shell, command) {
                return code;
            }
        }
        if let Some(message) = failure {
            shell.error(&message);
            shell.status = 2;
            if !shell.options.interactive {
                return 2;
            }
        }
    }
}

fn source(shell: &mut Shell, path: &str) {
    if let Ok(text) = std::fs::read_to_string(path) {
        let _ = shell.eval_text(&text);
    }
}

fn set_login_variables(shell: &mut Shell) {
    let Some(user) = hxposix::user::by_uid(hxposix::user::euid()) else {
        return;
    };
    let defaults = [
        ("HOME", user.home),
        ("USER", user.name.clone()),
        ("LOGNAME", user.name),
        ("SHELL", user.shell),
    ];
    for (key, value) in defaults {
        if shell.var(key).is_none() {
            let _ = shell.set_var(key, value);
            shell.export(key);
        }
    }
}

fn take_terminal(shell: &mut Shell) {
    let tty = fd::STDIN;
    if !terminal::is_terminal(tty) {
        return;
    }
    for number in [SIGQUIT, SIGTSTP, SIGTTIN, SIGTTOU] {
        let _ = signal::ignore(number);
    }
    let _ = signal::catch(SIGINT);
    if terminal::set_foreground(tty, process::group()).is_err() {
        let _ = process::new_session();
        let _ = terminal::make_controlling(tty);
    }
    let _ = process::set_group(0, 0);
    let group = process::group();
    if terminal::set_foreground(tty, group).is_err() {
        return;
    }
    let Ok(modes) = terminal::attributes(tty) else {
        return;
    };
    let Ok(fd) = fd::duplicate(tty, 10) else {
        return;
    };
    shell.terminal = Some(Arc::new(TerminalState {
        fd,
        group,
        modes: std::sync::Mutex::new(modes),
    }));
    shell.job_control = true;
    shell.options.monitor = true;
}

struct Arguments {
    login: bool,
    interactive: bool,
    from_stdin: bool,
    command: Option<String>,
    script: Option<String>,
    name: String,
    positional: Vec<String>,
}

fn parse_arguments(shell: &mut Shell, args: Vec<String>) -> Result<Arguments, String> {
    let mut parsed = Arguments {
        login: args.first().is_some_and(|a| a.starts_with('-')),
        interactive: false,
        from_stdin: false,
        command: None,
        script: None,
        name: args.first().cloned().unwrap_or_else(|| NAME.into()),
        positional: Vec::new(),
    };
    let mut wants_command = false;
    let mut i = 1;
    while let Some(arg) = args.get(i) {
        if arg == "--" || arg == "-" {
            i += 1;
            break;
        }
        let on = arg.starts_with('-');
        if !(on || arg.starts_with('+')) || arg.len() < 2 {
            break;
        }
        if &arg[1..] == "o" {
            i += 1;
            let name = args.get(i).ok_or("-o needs an option name")?;
            let letter = shell::OPTION_LETTERS
                .iter()
                .find(|(_, n)| n == name)
                .map(|(l, _)| *l)
                .ok_or(format!("{name}: bad option"))?;
            if let Some(flag) = shell.options.flag(letter) {
                *flag = on;
            }
            i += 1;
            continue;
        }
        for letter in arg[1..].chars() {
            match letter {
                'c' => wants_command = true,
                'i' => parsed.interactive = on,
                's' => parsed.from_stdin = true,
                'l' => parsed.login = true,
                other => match shell.options.flag(other) {
                    Some(flag) => *flag = on,
                    None => return Err(format!("-{other}: bad option")),
                },
            }
        }
        i += 1;
    }
    let mut rest = args.into_iter().skip(i);
    if wants_command {
        parsed.command = Some(rest.next().ok_or("-c needs a command")?);
        if let Some(name) = rest.next() {
            parsed.name = name;
        }
    } else if !parsed.from_stdin
        && let Some(script) = rest.next()
    {
        parsed.name.clone_from(&script);
        parsed.script = Some(script);
    }
    parsed.positional = rest.collect();
    Ok(parsed)
}

fn main() {
    let args: Vec<String> = hxposix::process::arguments();
    let mut shell = Shell::new(args.first().cloned().unwrap_or_else(|| NAME.into()));
    let arguments = match parse_arguments(&mut shell, args) {
        Ok(a) => a,
        Err(message) => {
            shell.error(&message);
            process::exit_now(2);
        }
    };
    if let Err(e) = hxposix::confine::pledge(PROMISES) {
        shell.error(&format!("cannot give up privileges: {}", e.describe()));
        process::exit_now(126);
    }
    shell.name = arguments.name.clone();
    shell.positional = arguments.positional.clone();
    let _ = signal::ignore(signal::SIGPIPE);
    if shell.var("PATH").is_none() {
        let _ = shell.set_var("PATH", DEFAULT_PATH.into());
        shell.export("PATH");
    }
    let ppid = process::parent_id().to_string();
    let _ = shell.set_var("PPID", ppid);
    let interactive = arguments.interactive
        || (arguments.command.is_none()
            && arguments.script.is_none()
            && terminal::is_terminal(fd::STDIN)
            && terminal::is_terminal(fd::STDERR));
    shell.options.interactive = interactive;
    if shell.var("PS1").is_none() {
        let prompt = if hxposix::user::euid() == 0 { "# " } else { "$ " };
        let _ = shell.set_var("PS1", prompt.into());
    }
    if shell.var("PS2").is_none() {
        let _ = shell.set_var("PS2", "> ".into());
    }
    if interactive {
        take_terminal(&mut shell);
    }
    if arguments.login {
        set_login_variables(&mut shell);
        source(&mut shell, PROFILE);
        if let Some(home) = shell.var("HOME").map(str::to_string) {
            source(&mut shell, &shell::join_path(&home, ".profile"));
        }
    }
    if interactive && let Some(env) = shell.var("ENV").map(str::to_string) {
        let expanded = shell.expand_prompt(&env);
        source(&mut shell, &expanded);
    }
    let mut input = if let Some(command) = &arguments.command {
        Input::Text {
            lines: command.lines().map(str::to_string).collect(),
            at: 0,
        }
    } else if let Some(script) = &arguments.script {
        match std::fs::read_to_string(shell.resolve(script)) {
            Ok(text) => Input::Text {
                lines: text.lines().map(str::to_string).collect(),
                at: 0,
            },
            Err(e) => {
                shell.error(&format!("{script}: {}", hxposix::Errno::from(e)));
                process::exit_now(127);
            }
        }
    } else if interactive {
        let mut editor = Editor::new(fd::STDIN, fd::STDERR);
        if let Some(path) = editor::history_path(shell.var("HISTFILE"), shell.var("HOME")) {
            editor.keep_history(path);
        }
        Input::Editor(editor)
    } else {
        Input::Stream(fd::STDIN)
    };
    let mut code = interact(&mut shell, &mut input);
    if interactive {
        shell.say(2, "exit\n");
    }
    shell.status = code;
    shell.run_exit_trap();
    code = shell.status;
    process::exit_now(code);
}
