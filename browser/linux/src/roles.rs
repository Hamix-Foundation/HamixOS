use std::fs::File;
use std::io;
use std::process::{ChildStdin, Command as Program, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use hxweb::{STACK_SIZE, Tab};
use hxweb_net::Fetcher;
use hxweb_sandbox::{Calls, Files};
use hxweb_scene::Typefaces;
use hxweb_tls::TrustStore;
use hxweb_wire::{Command, Pointer, Reply, Report};

use crate::pipes::{read_all, read_frame, widen, write_frame};
use crate::training;

pub const OWN_PROGRAM: &str = "/proc/self/exe";
pub const PAGE: &str = "--page";
const FETCH: &str = "--fetch";
const TRAIN: &str = "--train";
const COMPILER: &str = "--compiler";
const IDLE: Duration = Duration::from_secs(3600);
const PAGE_MEMORY: u64 = 2 << 30;
const FETCH_MEMORY: u64 = 1 << 30;
const COMPILER_MEMORY: u64 = 256 << 20;
const ROOTS: &str = include_str!("../../roots/cert.pem");
const SANS: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSans-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSans-Bold.ttf");
const MONO: &[u8] = include_bytes!("../../../userland/font/fonts/noto/NotoSansMono-Regular.ttf");

enum Event {
    Command(Command),
    Reply(Reply),
    Closed,
}

pub fn faces() -> Option<&'static Typefaces<'static>> {
    Some(Box::leak(Box::new(Typefaces::parse(SANS, BOLD, MONO)?)))
}

fn is_superseded(event: &Event, next: Option<&Event>) -> bool {
    use Command::{Pointer as Point, Resize, Scrolled};
    const MOVE: Pointer = Pointer::Move;
    match (event, next) {
        (Event::Command(first), Some(Event::Command(second))) => matches!(
            (first, second),
            (Resize { .. }, Resize { .. })
                | (Scrolled { .. }, Scrolled { .. })
                | (Point { action: MOVE, .. }, Point { action: MOVE, .. })
        ),
        _ => false,
    }
}

fn flush(tab: &mut Tab, fetcher: &mut ChildStdin) -> io::Result<()> {
    for request in tab.take_requests() {
        write_frame(fetcher, &request.encode())?;
    }
    let mut output = io::stdout().lock();
    tab.take_reports()
        .iter()
        .try_for_each(|report| write_frame(&mut output, &report.encode()))
}

fn serve(events: &Receiver<Event>, fetcher: &mut ChildStdin, urgent: Arc<AtomicBool>) -> io::Result<()> {
    let faces = faces().ok_or(io::ErrorKind::InvalidData)?;
    let mut tab = Tab::new(faces, Instant::now());
    tab.heed(urgent.clone());
    loop {
        let wait = tab
            .deadline()
            .map_or(IDLE, |d| d.saturating_duration_since(Instant::now()));
        let first = match events.recv_timeout(wait) {
            Ok(event) => Some(event),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        urgent.store(false, Ordering::Relaxed);
        let mut pending = first.into_iter().chain(events.try_iter()).peekable();
        while let Some(event) = pending.next() {
            match event {
                event if is_superseded(&event, pending.peek()) => {}
                Event::Command(command) => tab.command(command),
                Event::Reply(reply) => tab.reply(reply),
                Event::Closed => return Ok(()),
            }
        }
        tab.advance(Instant::now());
        flush(&mut tab, fetcher)?;
    }
}

fn tell_of_panics() {
    std::panic::set_hook(Box::new(|panic| {
        let report = Report::Log(format!("the page engine failed: {panic}"));
        let _ = write_frame(&mut io::stdout().lock(), &report.encode());
    }));
}

fn page() -> io::Result<()> {
    let broken = || io::Error::from(io::ErrorKind::BrokenPipe);
    hxweb_sandbox::yield_memory_first();
    start_compiler();
    let mut child = Program::new(OWN_PROGRAM)
        .arg(FETCH)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut requests = child.stdin.take().ok_or_else(broken)?;
    let replies = child.stdout.take().ok_or_else(broken)?;
    widen(&replies);
    tell_of_panics();
    hxweb_sandbox::limit_memory(PAGE_MEMORY)?;
    hxweb_sandbox::hide_files(Files::Nothing)?;
    hxweb_sandbox::confine(Calls::Page)?;
    let (commands, events) = mpsc::channel();
    let answers = commands.clone();
    let urgent = Arc::new(AtomicBool::new(false));
    let pressed = urgent.clone();
    std::thread::Builder::new().spawn(move || {
        let command = |bytes: &[u8]| Command::decode(bytes);
        read_all(io::stdin(), command, |c| {
            let is_input = c.is_input();
            let is_sent = commands.send(Event::Command(c)).is_ok();
            pressed.fetch_or(is_input, Ordering::Relaxed);
            is_sent
        });
        std::process::exit(0);
    })?;
    std::thread::Builder::new().spawn(move || {
        let reply = |bytes: &[u8]| Reply::decode(bytes);
        read_all(replies, reply, |r| answers.send(Event::Reply(r)).is_ok());
        let _ = answers.send(Event::Closed);
    })?;
    let engine = std::thread::Builder::new().stack_size(STACK_SIZE);
    let engine = engine.spawn(move || serve(&events, &mut requests, urgent))?;
    engine.join().map_err(|_| broken())?
}

fn compiler() -> io::Result<()> {
    let file = std::env::args().nth(2).ok_or(io::ErrorKind::InvalidInput)?;
    hxweb_sandbox::limit_memory(COMPILER_MEMORY)?;
    hxweb_jit::serve(&file, || {
        hxweb_sandbox::hide_files(Files::Nothing)?;
        hxweb_sandbox::confine(Calls::Page)
    })
}

fn start_compiler() {
    let mut command = Program::new(OWN_PROGRAM);
    command.arg(COMPILER).env_clear();
    if let Err(error) = hxweb_jit::start(command)
        && error.kind() != io::ErrorKind::Unsupported
    {
        eprintln!("nook-browser-linux: no compiler for scripts: {error}");
    }
}

fn fetch() -> io::Result<()> {
    let random = File::open("/dev/urandom")?;
    hxweb_sandbox::limit_memory(FETCH_MEMORY)?;
    hxweb_sandbox::hide_files(Files::System)?;
    hxweb_sandbox::confine(Calls::Network)?;
    let fetcher = Fetcher::new(TrustStore::from_pem(ROOTS), Box::new(random));
    hxweb_net::serve(fetcher, io::stdin().lock(), io::stdout(), read_frame, write_frame)
}

pub fn run() -> Option<ExitCode> {
    let role = std::env::args().nth(1)?;
    let outcome = match role.as_str() {
        PAGE => page(),
        FETCH => fetch(),
        TRAIN => training::run(),
        COMPILER => compiler(),
        _ => return None,
    };
    match outcome {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("nook-browser-linux {role}: {e}");
            std::process::exit(1)
        }
    }
}
