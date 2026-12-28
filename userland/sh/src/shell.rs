use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::thread;

use hxposix::fd::{self, Fd};
use hxposix::process::{self, Pid, Spawn};
use hxposix::signal::{self, SIGCONT, SIGINT, SIGPIPE, SIGQUIT, SIGTSTP, SIGTTIN, SIGTTOU};
use hxposix::terminal::{self, Termios};
use hxposix::{EACCES, ENOENT, ENOEXEC, Errno};

use crate::builtins;
use crate::io::{FdTable, Handle};
use crate::jobs::{Job, JobContext, Jobs, Member, Outcome};
use crate::parser::{Aliases, ParseError, Parser};
use crate::syntax::{Command, Item, Redir, RedirOp, Simple, literal_text};

pub const NAME: &str = "sh";
const SCRIPT_SHELL: &str = "/bin/sh";
const DEFAULT_SIGNALS: [i32; 6] = [SIGINT, SIGQUIT, SIGTSTP, SIGTTIN, SIGTTOU, SIGPIPE];
const EARLY_STOPS: usize = 4;
const NOT_FOUND: i32 = 127;
const NOT_EXECUTABLE: i32 = 126;
const STOPPED_STATUS: i32 = 128 + SIGTSTP;
const INTERRUPTED_STATUS: i32 = 128 + SIGINT;

static PROCESS_DIRECTORY: Mutex<String> = Mutex::new(String::new());

#[derive(Clone, Debug)]
pub struct Var {
    pub value: String,
    pub exported: bool,
    pub readonly: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Options {
    pub errexit: bool,
    pub nounset: bool,
    pub xtrace: bool,
    pub noglob: bool,
    pub noclobber: bool,
    pub allexport: bool,
    pub monitor: bool,
    pub noexec: bool,
    pub verbose: bool,
    pub interactive: bool,
}

pub const OPTION_LETTERS: [(char, &str); 9] = [
    ('a', "allexport"),
    ('C', "noclobber"),
    ('e', "errexit"),
    ('f', "noglob"),
    ('m', "monitor"),
    ('n', "noexec"),
    ('u', "nounset"),
    ('v', "verbose"),
    ('x', "xtrace"),
];

impl Options {
    pub fn flag(&mut self, letter: char) -> Option<&mut bool> {
        Some(match letter {
            'a' => &mut self.allexport,
            'C' => &mut self.noclobber,
            'e' => &mut self.errexit,
            'f' => &mut self.noglob,
            'm' => &mut self.monitor,
            'n' => &mut self.noexec,
            'u' => &mut self.nounset,
            'v' => &mut self.verbose,
            'x' => &mut self.xtrace,
            'i' => &mut self.interactive,
            _ => return None,
        })
    }

    pub fn letters(&self) -> String {
        let mut copy = *self;
        let mut out: String = OPTION_LETTERS
            .iter()
            .filter(|(l, _)| copy.flag(*l).is_some_and(|f| *f))
            .map(|(l, _)| *l)
            .collect();
        if self.interactive {
            out.push('i');
        }
        out
    }
}

#[derive(Debug)]
pub enum Control {
    Break(u32),
    Continue(u32),
    Return,
    Exit,
    Error,
    Interrupt,
}

pub type Flow = Result<(), Control>;

pub struct TerminalState {
    pub fd: Fd,
    pub group: Pid,
    pub modes: Mutex<Termios>,
}

pub enum Launch {
    Done,
    Process(Pid),
}

pub struct Shell {
    pub vars: HashMap<String, Var>,
    pub functions: HashMap<String, Arc<Command>>,
    pub positional: Vec<String>,
    pub name: String,
    pub status: i32,
    pub last_background: Option<Pid>,
    pub pid: Pid,
    pub options: Options,
    pub pwd: String,
    pub fds: FdTable,
    pub jobs: Jobs,
    pub traps: BTreeMap<i32, String>,
    pub main: bool,
    pub job_control: bool,
    pub terminal: Option<Arc<TerminalState>>,
    pub job: Option<JobContext>,
    pub functions_depth: usize,
    pub loops: u32,
    pub tested: usize,
    pub exempt: bool,
    pub locals: Vec<Vec<(String, Option<Var>)>>,
    pub hashed: HashMap<String, String>,
    pub substitution_status: Option<i32>,
    pub text: String,
    pub aliases: Aliases,
}

pub fn report(fds: &FdTable, text: &str) {
    fds.say(2, &format!("{NAME}: {text}\n"));
}

pub fn join_path(base: &str, path: &str) -> String {
    match path.starts_with('/') {
        true => path.to_string(),
        false if base.ends_with('/') => format!("{base}{path}"),
        false => format!("{base}/{path}"),
    }
}

fn is_executable_file(path: &str) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file()) && fd::access(path, fd::X_OK).is_ok()
}

impl hxposix::test::Surroundings for Shell {
    fn locate(&self, path: &str) -> String {
        match path {
            "" => String::new(),
            path => self.resolve(path),
        }
    }

    fn is_terminal(&self, fd: fd::Fd) -> bool {
        self.fds.get(fd).is_some_and(hxposix::terminal::is_terminal)
    }
}

impl Shell {
    pub fn new(name: String) -> Self {
        let pwd = std::env::current_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "/".into());
        if let Ok(mut dir) = PROCESS_DIRECTORY.lock() {
            dir.clone_from(&pwd);
        }
        let mut shell = Self {
            vars: HashMap::new(),
            functions: HashMap::new(),
            positional: Vec::new(),
            name,
            status: 0,
            last_background: None,
            pid: process::id(),
            options: Options::default(),
            pwd,
            fds: FdTable::inherited(),
            jobs: Jobs::default(),
            traps: BTreeMap::new(),
            main: true,
            job_control: false,
            terminal: None,
            job: None,
            functions_depth: 0,
            loops: 0,
            tested: 0,
            exempt: false,
            locals: Vec::new(),
            hashed: HashMap::new(),
            substitution_status: None,
            text: String::new(),
            aliases: Aliases::default(),
        };
        for (key, value) in std::env::vars_os() {
            let (Some(key), Some(value)) = (key.to_str(), value.to_str()) else {
                continue;
            };
            if crate::syntax::is_name(key) {
                shell.vars.insert(
                    key.to_string(),
                    Var {
                        value: value.to_string(),
                        exported: true,
                        readonly: false,
                    },
                );
            }
        }
        let pwd = shell.pwd.clone();
        let _ = shell.set_var("PWD", pwd);
        shell.export("PWD");
        shell
    }

    pub fn subshell(&self) -> Self {
        Self {
            vars: self.vars.clone(),
            functions: self.functions.clone(),
            positional: self.positional.clone(),
            name: self.name.clone(),
            status: self.status,
            last_background: self.last_background,
            pid: self.pid,
            options: Options {
                interactive: false,
                ..self.options
            },
            pwd: self.pwd.clone(),
            fds: self.fds.clone(),
            jobs: Jobs::default(),
            traps: BTreeMap::new(),
            main: false,
            job_control: self.job_control,
            terminal: self.terminal.clone(),
            job: self.job.clone(),
            functions_depth: self.functions_depth,
            loops: 0,
            tested: 0,
            exempt: false,
            locals: Vec::new(),
            hashed: self.hashed.clone(),
            substitution_status: None,
            text: self.text.clone(),
            aliases: Arc::clone(&self.aliases),
        }
    }

    pub fn say(&self, fd: Fd, text: &str) {
        self.fds.say(fd, text);
    }

    pub fn error(&self, text: &str) {
        report(&self.fds, text);
    }

    pub fn var(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(|v| v.value.as_str())
    }

    pub fn set_var(&mut self, name: &str, value: String) -> Result<(), String> {
        let export = self.options.allexport;
        match self.vars.get_mut(name) {
            Some(v) if v.readonly => return Err(format!("{name}: is read only")),
            Some(v) => {
                v.value = value;
                v.exported |= export;
            }
            None => {
                self.vars.insert(
                    name.to_string(),
                    Var {
                        value,
                        exported: export,
                        readonly: false,
                    },
                );
            }
        }
        if name == "PATH" {
            self.hashed.clear();
        }
        Ok(())
    }

    pub fn export(&mut self, name: &str) {
        match self.vars.get_mut(name) {
            Some(v) => v.exported = true,
            None => {
                self.vars.insert(
                    name.to_string(),
                    Var {
                        value: String::new(),
                        exported: true,
                        readonly: false,
                    },
                );
                if let Some(v) = self.vars.get_mut(name) {
                    v.value.clear();
                }
            }
        }
    }

    pub fn unset_var(&mut self, name: &str) -> Result<(), String> {
        match self.vars.get(name) {
            Some(v) if v.readonly => Err(format!("{name}: is read only")),
            _ => {
                self.vars.remove(name);
                if name == "PATH" {
                    self.hashed.clear();
                }
                Ok(())
            }
        }
    }

    pub fn environment(&self, extra: &[(String, String)]) -> Vec<String> {
        let mut env: BTreeMap<&str, &str> = self
            .vars
            .iter()
            .filter(|(_, v)| v.exported)
            .map(|(k, v)| (k.as_str(), v.value.as_str()))
            .collect();
        for (k, v) in extra {
            env.insert(k, v);
        }
        env.into_iter().map(|(k, v)| format!("{k}={v}")).collect()
    }

    pub fn resolve(&self, path: &str) -> String {
        join_path(&self.pwd, path)
    }

    pub fn change_process_directory(&self) {
        if !self.main {
            return;
        }
        if fd::change_dir(&self.pwd).is_ok()
            && let Ok(mut dir) = PROCESS_DIRECTORY.lock()
        {
            dir.clone_from(&self.pwd);
        }
    }

    pub fn find_command(&mut self, name: &str) -> Option<String> {
        if name.contains('/') {
            return Some(self.resolve(name));
        }
        if let Some(path) = self.hashed.get(name) {
            return Some(path.clone());
        }
        let path = self.var("PATH").unwrap_or("/bin:/usr/bin").to_string();
        let found = path
            .split(':')
            .map(|dir| match dir {
                "" => self.resolve(name),
                dir => self.resolve(&join_path(dir, name)),
            })
            .find(|candidate| is_executable_file(candidate))?;
        self.hashed.insert(name.to_string(), found.clone());
        Some(found)
    }

    fn spawn_once(&self, path: &str, argv: &[String], env: &[String], group: Option<Pid>) -> hxposix::Result<Pid> {
        let mut spawn = Spawn::new()?;
        self.fds.prepare(&mut spawn)?;
        let same = PROCESS_DIRECTORY.lock().is_ok_and(|d| *d == self.pwd);
        if !same {
            spawn.change_dir(&self.pwd)?;
        }
        spawn.default_signals(&DEFAULT_SIGNALS)?;
        if let Some(group) = group {
            spawn.group(group)?;
        }
        spawn.run(path, argv, env)
    }

    pub fn spawn(&self, path: &str, argv: &[String], env: &[String]) -> hxposix::Result<Pid> {
        if !self.job_control {
            return self.spawn_once(path, argv, env, None);
        }
        let context = self.job.clone().unwrap_or_else(|| JobContext::new(false));
        let joined = context.group();
        let pid = match joined.map(|g| self.spawn_once(path, argv, env, Some(g))) {
            Some(Ok(pid)) => return Ok(pid),
            _ => self.spawn_once(path, argv, env, Some(0))?,
        };
        if context.claim(pid)
            && context.foreground
            && let Some(t) = &self.terminal
        {
            let _ = terminal::set_foreground(t.fd, pid);
        }
        Ok(pid)
    }

    fn reclaim_terminal(&self) {
        if !self.main || !self.job_control {
            return;
        }
        if let Some(t) = &self.terminal {
            let _ = terminal::set_foreground(t.fd, t.group);
            if let Ok(modes) = t.modes.lock() {
                let _ = terminal::set_attributes(t.fd, &modes);
            }
        }
    }

    fn resume_early_reader(&self, job: &Job) -> bool {
        let (Some(group), Some(t)) = (job.group, &self.terminal) else {
            return false;
        };
        terminal::set_foreground(t.fd, group).is_ok() && process::signal_group(group, SIGCONT).is_ok()
    }

    pub fn wait_foreground(&mut self, mut job: Job) -> Flow {
        let mut early_stops = EARLY_STOPS;
        let outcome = loop {
            let outcome = job.wait(self.main && self.job_control);
            let early = matches!(outcome, Outcome::Stopped(SIGTTIN | SIGTTOU));
            if !early || early_stops == 0 || !self.resume_early_reader(&job) {
                break outcome;
            }
            early_stops -= 1;
        };
        self.reclaim_terminal();
        match outcome {
            Outcome::Stopped(_) => {
                let text = job.text.clone();
                let id = self.jobs.add(job);
                self.say(2, &format!("\n[{id}]{} Stopped\t\t{text}\n", self.jobs.marker(id)));
                self.status = STOPPED_STATUS;
                Ok(())
            }
            Outcome::Finished { status, interrupted } => {
                self.status = status;
                match interrupted && self.options.interactive {
                    true => {
                        self.say(2, "\n");
                        Err(Control::Interrupt)
                    }
                    false => Ok(()),
                }
            }
        }
    }

    pub fn check_signals(&mut self) -> Flow {
        if !self.main {
            return Ok(());
        }
        let pending = signal::take_pending();
        if pending == 0 {
            return Ok(());
        }
        for number in 1..signal::COUNT {
            if pending & (1 << number) == 0 {
                continue;
            }
            match self.traps.get(&number).cloned() {
                Some(action) => {
                    let saved = self.status;
                    self.eval_text(&action)?;
                    self.status = saved;
                }
                None if number == SIGINT && self.options.interactive => {
                    self.status = INTERRUPTED_STATUS;
                    return Err(Control::Interrupt);
                }
                None => {}
            }
        }
        Ok(())
    }

    pub fn eval_text(&mut self, text: &str) -> Flow {
        let mut parser = Parser::new(text).with_aliases(&self.aliases);
        match parser.parse_program() {
            Ok(program) => self.run(&program),
            Err(ParseError::Incomplete) => {
                self.error("syntax error: unexpected end of file");
                self.status = 2;
                Err(Control::Error)
            }
            Err(ParseError::Syntax(message)) => {
                self.error(&message);
                self.status = 2;
                Err(Control::Error)
            }
        }
    }

    pub fn run_subshell(&mut self, command: &Command) -> i32 {
        let result = self.run(command);
        if let Err(Control::Interrupt) = result {
            self.status = INTERRUPTED_STATUS;
        }
        self.run_exit_trap();
        self.status
    }

    pub fn run_exit_trap(&mut self) {
        if let Some(action) = self.traps.remove(&0) {
            let saved = self.status;
            let _ = self.eval_text(&action);
            self.status = saved;
        }
    }

    fn tested(&mut self, command: &Command) -> Flow {
        self.tested += 1;
        let result = self.run(command);
        self.tested -= 1;
        result
    }

    pub fn run(&mut self, command: &Command) -> Flow {
        match command {
            Command::Simple(simple) => self.simple(simple, true).map(drop),
            Command::Pipeline { negate, stages } => {
                self.pipeline(stages)?;
                if *negate {
                    self.status = i32::from(self.status == 0);
                    self.exempt = true;
                }
                Ok(())
            }
            Command::And(left, right) => {
                self.tested(left)?;
                match self.status {
                    0 => self.run(right),
                    _ => {
                        self.exempt = true;
                        Ok(())
                    }
                }
            }
            Command::Or(left, right) => {
                self.tested(left)?;
                match self.status {
                    0 => Ok(()),
                    _ => self.run(right),
                }
            }
            Command::List(items) => self.list(items),
            Command::Group(body) => self.run(body),
            Command::Subshell(body) => {
                let mut sub = self.subshell();
                self.status = sub.run_subshell(body);
                Ok(())
            }
            Command::If { branches, otherwise } => {
                for (condition, body) in branches {
                    self.tested(condition)?;
                    if self.status == 0 {
                        return self.run(body);
                    }
                }
                match otherwise {
                    Some(body) => self.run(body),
                    None => {
                        self.status = 0;
                        Ok(())
                    }
                }
            }
            Command::Loop { until, condition, body } => self.repeat(*until, condition, body),
            Command::For { name, items, body } => self.for_each(name, items.as_deref(), body),
            Command::Case { subject, arms } => {
                let subject = self.expand_single(subject)?;
                for arm in arms {
                    for pattern in &arm.patterns {
                        let pattern = self.expand_pattern(pattern)?;
                        if hxposix::pattern::matches(&pattern, &subject) {
                            self.status = 0;
                            return match &arm.body {
                                Some(body) => self.run(body),
                                None => Ok(()),
                            };
                        }
                    }
                }
                self.status = 0;
                Ok(())
            }
            Command::Function { name, body } => {
                self.functions.insert(name.clone(), body.clone());
                self.status = 0;
                Ok(())
            }
            Command::Redirected(inner, redirs) => {
                let saved = self.fds.clone();
                let result = match self.redirect(redirs) {
                    Ok(()) => self.run(inner),
                    Err(Control::Error) => {
                        self.status = 1;
                        Ok(())
                    }
                    Err(other) => Err(other),
                };
                self.fds = saved;
                result
            }
        }
    }

    fn loop_control(&mut self, result: Flow) -> Result<bool, Control> {
        match result {
            Ok(()) => Ok(true),
            Err(Control::Break(n)) if n > 1 => Err(Control::Break(n - 1)),
            Err(Control::Break(_)) => Ok(false),
            Err(Control::Continue(n)) if n > 1 => Err(Control::Continue(n - 1)),
            Err(Control::Continue(_)) => Ok(true),
            Err(other) => Err(other),
        }
    }

    fn repeat(&mut self, until: bool, condition: &Command, body: &Command) -> Flow {
        self.loops += 1;
        let mut last = 0;
        let result = loop {
            let checked = self.tested(condition);
            match self.loop_control(checked) {
                Ok(true) => {}
                Ok(false) => break Ok(()),
                Err(e) => break Err(e),
            }
            if (self.status == 0) == until {
                break Ok(());
            }
            let ran = self.run(body);
            last = self.status;
            match self.loop_control(ran) {
                Ok(true) => {}
                Ok(false) => break Ok(()),
                Err(e) => break Err(e),
            }
        };
        self.loops -= 1;
        self.status = last;
        result
    }

    fn for_each(&mut self, name: &str, items: Option<&[crate::syntax::Word]>, body: &Command) -> Flow {
        let values = match items {
            Some(words) => self.expand_fields(words)?,
            None => self.positional.clone(),
        };
        self.loops += 1;
        self.status = 0;
        let mut result = Ok(());
        for value in values {
            if let Err(message) = self.set_var(name, value) {
                self.error(&message);
                self.status = 1;
                result = Err(Control::Error);
                break;
            }
            let ran = self.run(body);
            match self.loop_control(ran) {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        self.loops -= 1;
        result
    }

    pub fn list(&mut self, items: &[Item]) -> Flow {
        for item in items {
            self.check_signals()?;
            self.exempt = false;
            if self.main && self.functions_depth == 0 {
                self.text.clone_from(&item.text);
            }
            match item.background {
                true => self.background(item)?,
                false => self.run(&item.command)?,
            }
            if self.options.errexit && self.status != 0 && self.tested == 0 && !self.exempt {
                return Err(Control::Exit);
            }
        }
        Ok(())
    }

    pub fn is_external(&self, simple: &Simple) -> bool {
        simple
            .words
            .first()
            .and_then(literal_text)
            .is_some_and(|name| !builtins::is_builtin(name) && !self.functions.contains_key(name))
    }

    fn background(&mut self, item: &Item) -> Flow {
        let context = JobContext::new(false);
        let mut sub = self.subshell();
        sub.job = Some(context.clone());
        if !self.job_control
            && let Ok(null) = fd::open("/dev/null", fd::O_RDONLY, 0)
        {
            sub.fds.set(0, Handle::owned(null));
        }
        let member = match &item.command {
            Command::Simple(simple) if self.is_external(simple) => match sub.simple(simple, false) {
                Ok(Launch::Process(pid)) => {
                    self.last_background = Some(pid);
                    Member::process(pid)
                }
                Ok(Launch::Done) | Err(_) => Member::finished(sub.status),
            },
            command => {
                let command = command.clone();
                Member::thread(thread::spawn(move || sub.run_subshell(&command)))
            }
        };
        let job = Job::new(context.group(), vec![member], &item.text);
        let pid = job.pids().first().copied();
        let id = self.jobs.add(job);
        if self.options.interactive {
            match pid {
                Some(pid) => self.say(2, &format!("[{id}] {pid}\n")),
                None => self.say(2, &format!("[{id}]\n")),
            }
        }
        self.status = 0;
        Ok(())
    }

    fn pipeline(&mut self, stages: &[Command]) -> Flow {
        let context = match &self.job {
            Some(context) => context.clone(),
            None => JobContext::new(true),
        };
        let count = stages.len();
        let mut pipes = Vec::new();
        for _ in 1..count {
            match fd::pipe() {
                Ok((r, w)) => pipes.push((Handle::owned(r), Handle::owned(w))),
                Err(e) => {
                    self.error(&format!("pipe: {e}"));
                    self.status = 1;
                    return Ok(());
                }
            }
        }
        let mut members: Vec<Option<Member>> = (0..count).map(|_| None).collect();
        let mut deferred = Vec::new();
        for (i, stage) in stages.iter().enumerate() {
            let mut sub = self.subshell();
            sub.job = Some(context.clone());
            if i > 0 {
                sub.fds.set(0, pipes[i - 1].0.clone());
            }
            if i + 1 < count {
                sub.fds.set(1, pipes[i].1.clone());
            }
            match stage {
                Command::Simple(simple) if self.is_external(simple) => {
                    members[i] = Some(match sub.simple(simple, false) {
                        Ok(Launch::Process(pid)) => Member::process(pid),
                        Ok(Launch::Done) | Err(_) => Member::finished(sub.status),
                    });
                }
                _ => deferred.push((i, sub)),
            }
        }
        for (i, mut sub) in deferred {
            let command = stages[i].clone();
            members[i] = Some(Member::thread(thread::spawn(move || sub.run_subshell(&command))));
        }
        drop(pipes);
        let members = members.into_iter().flatten().collect();
        let job = Job::new(context.group(), members, &self.text);
        self.wait_foreground(job)
    }

    pub fn redirect(&mut self, redirs: &[Redir]) -> Flow {
        for redir in redirs {
            if let Err(message) = self.redirect_one(redir) {
                self.error(&message);
                self.status = 1;
                return Err(Control::Error);
            }
        }
        Ok(())
    }

    fn redirect_one(&mut self, redir: &Redir) -> Result<(), String> {
        let n = redir.target_fd();
        if redir.op == RedirOp::Here {
            let body = match redir.here.as_ref().and_then(|h| h.get()) {
                Some(here) => self
                    .expand_single(&here.body)
                    .map_err(|_| "here-document".to_string())?,
                None => String::new(),
            };
            let (r, w) = fd::pipe().map_err(|e| format!("here-document: {e}"))?;
            let writer = Handle::owned(w);
            thread::spawn(move || {
                let _ = fd::write_all(writer.raw(), body.as_bytes());
            });
            self.fds.set(n, Handle::owned(r));
            return Ok(());
        }
        let target = self
            .expand_single(&redir.target)
            .map_err(|_| "bad redirection".to_string())?;
        match redir.op {
            RedirOp::DupInput | RedirOp::DupOutput => {
                if target == "-" {
                    self.fds.close(n);
                    return Ok(());
                }
                let from: Fd = target.parse().map_err(|_| format!("{target}: bad file descriptor"))?;
                let handle = self.fds.handle(from).ok_or(format!("{from}: bad file descriptor"))?;
                self.fds.set(n, handle);
                Ok(())
            }
            op => {
                let flags = match op {
                    RedirOp::Input => fd::O_RDONLY,
                    RedirOp::ReadWrite => fd::O_RDWR | fd::O_CREAT,
                    RedirOp::Append => fd::O_WRONLY | fd::O_CREAT | fd::O_APPEND,
                    RedirOp::Output if self.options.noclobber => fd::O_WRONLY | fd::O_CREAT | fd::O_EXCL,
                    _ => fd::O_WRONLY | fd::O_CREAT | fd::O_TRUNC,
                };
                let path = self.resolve(&target);
                let opened = fd::open(&path, flags, 0o666).map_err(|e| format!("{target}: {e}"))?;
                self.fds.set(n, Handle::owned(opened));
                Ok(())
            }
        }
    }

    pub fn simple(&mut self, simple: &Simple, wait: bool) -> Result<Launch, Control> {
        self.substitution_status = None;
        let fields = self.expand_fields(&simple.words)?;
        let mut assigns = Vec::new();
        for assign in &simple.assigns {
            let value = self.expand_single(&assign.value)?;
            assigns.push((assign.name.clone(), value));
        }
        if self.options.xtrace {
            let mut line: Vec<String> = assigns.iter().map(|(k, v)| format!("{k}={v}")).collect();
            line.extend(fields.iter().cloned());
            let ps4 = self.var("PS4").unwrap_or("+ ").to_string();
            self.say(2, &format!("{ps4}{}\n", line.join(" ")));
        }
        let Some(name) = fields.first().cloned() else {
            for (k, v) in assigns {
                if let Err(message) = self.set_var(&k, v) {
                    self.error(&message);
                    self.status = 1;
                    return Err(Control::Error);
                }
            }
            let saved = self.fds.clone();
            let redirected = self.redirect(&simple.redirs);
            self.fds = saved;
            redirected?;
            self.status = self.substitution_status.unwrap_or(0);
            return Ok(Launch::Done);
        };
        if builtins::is_special(&name) {
            return self.special_builtin(&name, &fields, assigns, &simple.redirs);
        }
        if let Some(body) = self.functions.get(&name).cloned() {
            return self.call_function(&body, &fields, assigns, &simple.redirs);
        }
        if builtins::is_builtin(&name) {
            let saved_fds = self.fds.clone();
            let saved_vars = self.temporary(&assigns);
            let result = match self.redirect(&simple.redirs) {
                Ok(()) => builtins::run(self, &name, &fields[1..]).map(|status| self.status = status),
                Err(_) => {
                    self.status = 1;
                    Ok(())
                }
            };
            self.restore(saved_vars);
            self.fds = saved_fds;
            return result.map(|()| Launch::Done);
        }
        self.external(&name, &fields, &assigns, &simple.redirs, wait)
    }

    pub fn run_external(&mut self, fields: &[String]) -> Flow {
        match fields.first() {
            Some(name) => self.external(name, fields, &[], &[], true).map(drop),
            None => Ok(()),
        }
    }

    fn temporary(&mut self, assigns: &[(String, String)]) -> Vec<(String, Option<Var>)> {
        let mut saved = Vec::new();
        for (k, v) in assigns {
            saved.push((k.clone(), self.vars.get(k).cloned()));
            let _ = self.set_var(k, v.clone());
            self.export(k);
        }
        saved
    }

    fn restore(&mut self, saved: Vec<(String, Option<Var>)>) {
        for (k, old) in saved.into_iter().rev() {
            match old {
                Some(v) => {
                    self.vars.insert(k, v);
                }
                None => {
                    self.vars.remove(&k);
                }
            }
        }
    }

    fn special_builtin(
        &mut self,
        name: &str,
        fields: &[String],
        assigns: Vec<(String, String)>,
        redirs: &[Redir],
    ) -> Result<Launch, Control> {
        for (k, v) in assigns {
            if let Err(message) = self.set_var(&k, v) {
                self.error(&message);
                self.status = 1;
                return Err(Control::Error);
            }
        }
        let saved = self.fds.clone();
        if let Err(e) = self.redirect(redirs) {
            self.fds = saved;
            return Err(e);
        }
        let keep = name == "exec" && fields.len() == 1;
        let result = builtins::run(self, name, &fields[1..]).map(|status| self.status = status);
        if !keep {
            self.fds = saved;
        }
        result.map(|()| Launch::Done)
    }

    fn call_function(
        &mut self,
        body: &Arc<Command>,
        fields: &[String],
        assigns: Vec<(String, String)>,
        redirs: &[Redir],
    ) -> Result<Launch, Control> {
        let saved_fds = self.fds.clone();
        if let Err(Control::Error) = self.redirect(redirs) {
            self.fds = saved_fds;
            return Ok(Launch::Done);
        }
        let saved_vars = self.temporary(&assigns);
        let positional = std::mem::replace(&mut self.positional, fields[1..].to_vec());
        self.functions_depth += 1;
        self.locals.push(Vec::new());
        let result = self.run(body);
        if let Some(locals) = self.locals.pop() {
            self.restore(locals);
        }
        self.functions_depth -= 1;
        self.positional = positional;
        self.restore(saved_vars);
        self.fds = saved_fds;
        match result {
            Ok(()) | Err(Control::Return) => Ok(Launch::Done),
            Err(other) => Err(other),
        }
    }

    fn external(
        &mut self,
        name: &str,
        fields: &[String],
        assigns: &[(String, String)],
        redirs: &[Redir],
        wait: bool,
    ) -> Result<Launch, Control> {
        let saved = self.fds.clone();
        if self.redirect(redirs).is_err() {
            self.fds = saved;
            return Ok(Launch::Done);
        }
        let own = self.job.is_none();
        if own {
            self.job = Some(JobContext::new(true));
        }
        let launched = self.launch(name, fields, assigns);
        let context = self.job.clone();
        if own {
            self.job = None;
        }
        self.fds = saved;
        match (launched, wait) {
            (Some(pid), false) => Ok(Launch::Process(pid)),
            (Some(pid), true) => {
                let group = context.as_ref().and_then(JobContext::group);
                let text = match self.text.is_empty() {
                    true => fields.join(" "),
                    false => self.text.clone(),
                };
                let job = Job::new(group, vec![Member::process(pid)], &text);
                self.wait_foreground(job).map(|()| Launch::Done)
            }
            (None, _) => Ok(Launch::Done),
        }
    }

    fn launch(&mut self, name: &str, fields: &[String], assigns: &[(String, String)]) -> Option<Pid> {
        let Some(path) = self.find_command(name) else {
            self.error(&format!("{name}: not found"));
            self.status = NOT_FOUND;
            return None;
        };
        let env = self.environment(assigns);
        self.spawn_reporting(name, &path, fields, &env)
    }

    fn spawn_reporting(&mut self, name: &str, path: &str, fields: &[String], env: &[String]) -> Option<Pid> {
        let spawned = match self.spawn(path, fields, env) {
            Err(ENOEXEC) => {
                let script: Vec<String> = [SCRIPT_SHELL, path]
                    .into_iter()
                    .map(String::from)
                    .chain(fields.iter().skip(1).cloned())
                    .collect();
                self.spawn(SCRIPT_SHELL, &script, env)
            }
            done => done,
        };
        match spawned {
            Ok(pid) => Some(pid),
            Err(e) => {
                self.hashed.remove(name);
                self.status = match e {
                    ENOENT => NOT_FOUND,
                    _ => NOT_EXECUTABLE,
                };
                let text = match e {
                    EACCES => "permission denied".to_string(),
                    ENOEXEC => "cannot execute".to_string(),
                    Errno(_) => e.describe(),
                };
                self.error(&format!("{name}: {text}"));
                None
            }
        }
    }
}
