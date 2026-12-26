#![no_std]
#![no_main]

extern crate alloc;

mod control;
mod machine;
mod sources;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxinit_services::config::{Config, Idle};
use hxinit_services::supervisor::{Action, State, Supervisor, Unit};
use hxproto::init::{DONE, UNSUPPORTED};
use hxproto::proc::signal::{SIGCONT, SIGKILL, SIGTERM};
use hxproto::proc::{ANY_CHILD, ARGS_BYTES, EXITED, Exit, FAULTED, HOST_NAME_BYTES, PATH_BYTES};
use hxproto::{Bytes, Cap, console, proc, vfs};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::println;
use hxrt::time::{NANOS_PER_SECOND, Timer, monotonic_ns, ns_to_ticks};
use microhx_boot::splash::{INIT_STARTED, PERMILLE};

use control::Control;
use machine::{Goal, Request};

hxrt::main!(main);

const HOST_NAME_FILE: &str = "/etc/hostname";
const CONSOLE: &str = "/svc/console";
const INIT_PID: u64 = 1;
const EVENT: usize = 1;
const TERMINATE_GRACE: u64 = 2 * NANOS_PER_SECOND;
const KILL_GRACE: u64 = NANOS_PER_SECOND;
const SAFE: &[u8] = b"\r\nThe system is halted. It is now safe to turn off the computer.\r\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    StoppingServices(Goal),
    Terminating { goal: Goal, until: u64 },
    Killing { goal: Goal, until: u64 },
    Halted,
}

struct Init {
    proc: proc::Client,
    root: Option<vfs::Client>,
    events: Notification,
    timer: Timer,
    control: Option<Control>,
    supervisor: Supervisor,
    phase: Phase,
    terminal: Option<Cap>,
    console: Option<console::Client>,
    launched: usize,
    handed_off: bool,
    splash_held: bool,
}

fn outcome(exit: &Exit) -> String {
    match exit.how {
        EXITED => format!("exited with {}", exit.code),
        FAULTED => format!("faulted with signal {}", exit.code),
        _ => String::from("killed"),
    }
}

fn describe(unit: &Unit, now: u64) -> String {
    let name = &unit.service.name;
    let state = match unit.state {
        State::Stopped => String::from("stopped"),
        State::Waiting => String::from("waiting"),
        State::Delayed { .. } => String::from("restarting"),
        State::Running { pid, since } => {
            let seconds = now.saturating_sub(since) / NANOS_PER_SECOND;
            format!("running pid {pid} for {seconds}s")
        }
        State::Stopping { pid, .. } => format!("stopping pid {pid}"),
        State::Finished => String::from("finished"),
        State::Failed => String::from("failed"),
    };
    format!("{name} {state}, {} restarts\n", unit.restarts)
}

impl Init {
    fn spawn(&mut self, index: usize) -> Option<u64> {
        let service = &self.supervisor.units[index].service;
        let launch = service.launch();
        let (path, args) = launch.split_first()?;
        let joined = args.join("\0");
        let spawned = Bytes::<PATH_BYTES>::from_slice(path.as_bytes())
            .zip(Bytes::<ARGS_BYTES>::from_slice(joined.as_bytes()))
            .map(|(path, args)| match (service.terminal, self.terminal) {
                (true, Some(t)) => self.proc.spawn_io(path, args, [Some(t), Some(t), Some(t)]),
                _ => self.proc.spawn(path, args),
            });
        match spawned {
            Some(Ok(pid)) => Some(pid),
            failed => {
                println!("hxinit: cannot start {}: {failed:?}", service.name);
                None
            }
        }
    }

    fn start(&mut self, index: usize) {
        if self.supervisor.units[index].service.graphical && !self.handed_off {
            self.handed_off = true;
            self.report(PERMILLE);
            if let Some(console) = &self.console {
                let _ = console.boot_handoff();
            }
        }
        let pid = self.spawn(index);
        self.supervisor.started(index, pid, monotonic_ns());
        if !self.handed_off {
            self.launched += 1;
            let span = usize::from(PERMILLE - INIT_STARTED);
            let total = self.supervisor.units.len().max(self.launched);
            self.report(INIT_STARTED + (span * self.launched / total) as u16);
        }
    }

    fn report(&self, permille: u16) {
        if let Some(console) = &self.console {
            let _ = console.boot_progress(permille);
        }
    }

    fn advance(&mut self) {
        while let Some(action) = self.supervisor.next(monotonic_ns()) {
            match action {
                Action::Start(index) => self.start(index),
                Action::Terminate(pid) => {
                    let _ = self.proc.signal(pid, SIGTERM);
                    let _ = self.proc.signal(pid, SIGCONT);
                }
                Action::Kill(pid) => {
                    let _ = self.proc.signal(pid, SIGKILL);
                }
            }
        }
        if self.splash_held && !self.graphical_expected() {
            self.splash_held = false;
            println!("hxinit: no graphical session, showing the console");
            if let Some(console) = &self.console {
                let _ = console.boot_finished();
            }
        }
    }

    fn graphical_expected(&self) -> bool {
        self.supervisor.units.iter().any(|u| {
            let coming = matches!(u.state, State::Running { .. } | State::Delayed { .. });
            u.service.graphical && coming
        })
    }

    fn reap(&mut self) -> bool {
        loop {
            match self.proc.wait(ANY_CHILD) {
                Ok(Some(exit)) => self.ended(&exit),
                Ok(None) => return true,
                Err(_) => return false,
            }
        }
    }

    fn ended(&mut self, exit: &Exit) {
        let success = exit.how == EXITED && exit.code == 0;
        let Some(ended) = self.supervisor.exited(exit.pid, success, monotonic_ns()) else {
            println!("hxinit: orphan {}", outcome(exit));
            return;
        };
        let name = &self.supervisor.units[ended.service].service.name;
        println!("hxinit: {name} {}", outcome(exit));
        if ended.gave_up {
            println!("hxinit: {name} restarts too fast, giving up");
        }
    }

    fn signal_everyone(&self, number: u8) -> usize {
        let pids: Vec<u64> = (0..)
            .map_while(|index| self.proc.process(index).ok().flatten())
            .filter(|p| p.pid != INIT_PID && p.state != proc::STATE_ZOMBIE)
            .map(|p| p.pid)
            .collect();
        for &pid in &pids {
            let _ = self.proc.signal(pid, number);
        }
        pids.len()
    }

    fn shut_down(&mut self, has_children: bool) {
        let now = monotonic_ns();
        match self.phase {
            Phase::StoppingServices(goal) if !self.supervisor.any_alive() => {
                self.signal_everyone(SIGTERM);
                self.signal_everyone(SIGCONT);
                let until = now + TERMINATE_GRACE;
                self.phase = Phase::Terminating { goal, until };
                println!("hxinit: services stopped, ending the other processes");
                self.shut_down(has_children);
            }
            Phase::Terminating { goal, .. } if !has_children => self.finish(goal),
            Phase::Terminating { goal, until } if until <= now => {
                self.signal_everyone(SIGKILL);
                let until = now + KILL_GRACE;
                self.phase = Phase::Killing { goal, until };
            }
            Phase::Killing { goal, until } if !has_children || until <= now => self.finish(goal),
            _ => {}
        }
    }

    fn finish(&mut self, goal: Goal) {
        machine::sync(self.root.as_ref());
        self.phase = Phase::Halted;
        if let Some(e) = machine::finish(goal) {
            println!("hxinit: {goal:?} failed: {e:?}");
        }
        println!("hxinit: halted");
        if let Some(Cap::Slot(terminal)) = self.terminal {
            let _ = vfs::Client::adopt(Endpoint(terminal)).write_all(SAFE);
        }
    }

    fn answer(&mut self, line: &str) -> String {
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        if let Some(request) = Request::parse(&words) {
            return self.power(request);
        }
        let now = monotonic_ns();
        let known = |name: &str| {
            self.supervisor
                .find(name)
                .ok_or_else(|| format!("error no service {name}\n"))
        };
        let change = match words.as_slice() {
            ["status"] => return self.supervisor.units.iter().map(|u| describe(u, now)).collect(),
            ["status", name] => {
                return known(name).map_or_else(|e| e, |i| describe(&self.supervisor.units[i], now));
            }
            _ if self.phase != Phase::Running => return String::from("error shutting down\n"),
            ["start", name] => known(name).map(|i| self.supervisor.start(i)),
            ["stop", name] => known(name).map(|i| self.supervisor.stop(i)),
            ["restart", name] => known(name).map(|i| self.supervisor.restart(i)),
            _ => return String::from("error bad request\n"),
        };
        change.map_or_else(|e| e, |()| format!("{DONE}\n"))
    }

    fn power(&mut self, request: Request) -> String {
        if request.at_once {
            machine::sync(self.root.as_ref());
            return match machine::finish(request.goal) {
                Some(_) => format!("{UNSUPPORTED}\n"),
                None => format!("{DONE}\n"),
            };
        }
        if self.phase == Phase::Running {
            println!("hxinit: shutting down: {:?}", request.goal);
            self.supervisor.stop_all();
            self.phase = Phase::StoppingServices(request.goal);
        }
        format!("{DONE}\n")
    }

    fn serve(&mut self) {
        if let Some(mut control) = self.control.take() {
            control.serve(monotonic_ns(), |line| self.answer(line));
            self.control = Some(control);
        }
    }

    fn sleep(&self) {
        let phase = match self.phase {
            Phase::Terminating { until, .. } | Phase::Killing { until, .. } => Some(until),
            _ => None,
        };
        let connection = self.control.as_ref().and_then(Control::deadline);
        let deadline = [self.supervisor.deadline(), connection, phase]
            .into_iter()
            .flatten()
            .min();
        if let Some(at) = deadline {
            self.timer.at(ns_to_ticks(at));
        }
        self.events.wait();
    }

    fn run(&mut self, idle: Idle) {
        self.report(INIT_STARTED);
        self.advance();
        loop {
            self.serve();
            let has_children = self.reap();
            self.advance();
            self.shut_down(has_children);
            let settled = self.supervisor.is_settled();
            if idle == Idle::Exit && self.phase == Phase::Running && settled && !self.reap() {
                return;
            }
            self.sleep();
        }
    }
}

fn console_client() -> Option<console::Client> {
    let service = hxrt::lookup(CONSOLE)?;
    console::Client::connect(Endpoint(service)).ok()
}

fn watch_events(proc: &proc::Client) -> Option<(Notification, Notification, Timer)> {
    let events = Notification::new().ok()?;
    let signal = events.mint(EVENT).ok()?;
    proc.notify(Cap::Slot(signal.0)).ok()?;
    let timer = Timer::new(signal).ok()?;
    Some((events, signal, timer))
}

fn name_host(root: &vfs::Client, proc: &proc::Client) {
    let Ok(file) = root.open_path(HOST_NAME_FILE, vfs::READ, 0) else {
        return;
    };
    let text = file.read(HOST_NAME_BYTES as u32);
    let _ = file.release();
    let line = text.ok().and_then(|text| {
        let line = text.as_slice().split(|&b| b == b'\n').next()?;
        Bytes::from_slice(line.trim_ascii())
    });
    let named = line.filter(|name| !name.as_slice().is_empty());
    if let Some(Err(e)) = named.map(|name| proc.set_host_name(name)) {
        println!("hxinit: the host name in {HOST_NAME_FILE} is refused: {e:?}");
    }
}

fn main() -> i32 {
    let Some(si) = hxrt::start_info() else {
        println!("hxinit: must be started by hxproc");
        return 1;
    };
    let Ok(proc) = proc::Client::connect(Endpoint(si.parent)) else {
        println!("hxinit: cannot reach hxproc");
        return 1;
    };
    if proc.getpid() != Ok(INIT_PID) {
        println!("hxinit: cannot run as pid {:?}", proc.getpid());
        return 1;
    }
    let root = vfs::stream(vfs::ROOT_HANDLE);
    let Some(Config { services, idle }) = sources::load(root.as_ref()) else {
        return 1;
    };
    let Some((events, signal, timer)) = watch_events(&proc) else {
        println!("hxinit: cannot watch children");
        return 1;
    };
    let control = root.as_ref().and_then(|root| {
        Control::open(root, signal)
            .inspect_err(|e| println!("hxinit: cannot open the control socket: {e:?}"))
            .ok()
    });
    if let Some(root) = root.as_ref() {
        name_host(root, &proc);
    }
    println!("hxinit: {} services, reaching the console", services.len());
    let console = console_client();
    let mut init = Init {
        proc,
        root,
        events,
        timer,
        control,
        supervisor: Supervisor::new(services),
        phase: Phase::Running,
        launched: 0,
        terminal: console.as_ref().and_then(|c| c.terminal().ok()),
        console,
        handed_off: false,
        splash_held: true,
    };
    init.run(idle);
    println!("hxinit: no processes left");
    0
}
