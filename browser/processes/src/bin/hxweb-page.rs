#![forbid(unsafe_code)]

use std::io::{self, BufReader, Read, Write};
use std::process::{ChildStdin, Command as Program, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use hxlibc_link as _;
use hxposix::confine::pledge;
use hxweb::{STACK_SIZE, Tab};
use hxweb_processes::{read_frame, write_frame};
use hxweb_scene::Typefaces;
use hxweb_wire::{Command, Pointer, Reply, Report};

const FETCHER: &str = "/usr/libexec/hxweb-fetch";
const SANS: &str = "/usr/share/fonts/noto/NotoSans-Regular.ttf";
const BOLD: &str = "/usr/share/fonts/noto/NotoSans-Bold.ttf";
const MONO: &str = "/usr/share/fonts/noto/NotoSansMono-Regular.ttf";
const PROMISES: &str = "stdio";
const LISTENER_STACK: usize = 256 << 10;
const IDLE: Duration = Duration::from_secs(3600);

enum Event {
    Command(Command),
    Reply(Reply),
    Closed,
}

fn font(path: &str) -> io::Result<&'static [u8]> {
    std::fs::read(path).map(|bytes| &*bytes.leak())
}

fn listen(
    source: impl Read + Send + 'static,
    events: Sender<Event>,
    decode: impl Fn(&[u8]) -> Option<Event> + Send + 'static,
    closed: fn(Sender<Event>),
) -> io::Result<()> {
    let listener = move || {
        let mut source = BufReader::new(source);
        while let Some(event) = read_frame(&mut source).ok().and_then(|bytes| decode(&bytes)) {
            if events.send(event).is_err() {
                return;
            }
        }
        closed(events);
    };
    std::thread::Builder::new()
        .stack_size(LISTENER_STACK)
        .spawn(listener)
        .map(drop)
}

fn is_superseded(event: &Event, next: Option<&Event>) -> bool {
    use Command::{Pointer as Point, Resize, Scrolled};
    let is_move = |e: &Event| {
        matches!(
            e,
            Event::Command(Point {
                action: Pointer::Move,
                ..
            })
        )
    };
    match (event, next) {
        (Event::Command(Resize { .. }), Some(Event::Command(Resize { .. }))) => true,
        (Event::Command(Scrolled { .. }), Some(Event::Command(Scrolled { .. }))) => true,
        (event, Some(next)) => is_move(event) && is_move(next),
        _ => false,
    }
}

fn flush(tab: &mut Tab, fetcher: &mut ChildStdin) -> io::Result<()> {
    for request in tab.take_requests() {
        write_frame(fetcher, &request.encode())?;
    }
    let mut output = io::stdout().lock();
    for report in tab.take_reports() {
        write_frame(&mut output, &report.encode())?;
    }
    Ok(())
}

fn serve(
    events: &Receiver<Event>,
    fetcher: &mut ChildStdin,
    fonts: &'static Typefaces<'static>,
    urgent: Arc<AtomicBool>,
) -> io::Result<()> {
    let mut tab = Tab::new(fonts, Instant::now());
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
            if is_superseded(&event, pending.peek()) {
                continue;
            }
            match event {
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

fn run() -> io::Result<()> {
    tell_of_panics();
    let broken = || io::Error::from(io::ErrorKind::InvalidData);
    let (sans, bold, mono) = (font(SANS)?, font(BOLD)?, font(MONO)?);
    let mut child = Program::new(FETCHER)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut requests = child.stdin.take().ok_or_else(broken)?;
    let replies = child.stdout.take().ok_or_else(broken)?;
    pledge(PROMISES).map_err(|e| io::Error::from_raw_os_error(e.0))?;
    let (sender, events) = mpsc::channel();
    let urgent = Arc::new(AtomicBool::new(false));
    let pressed = urgent.clone();
    let command = move |bytes: &[u8]| {
        let command = Command::decode(bytes)?;
        pressed.fetch_or(command.is_input(), Ordering::Relaxed);
        Some(Event::Command(command))
    };
    let reply = |bytes: &[u8]| Reply::decode(bytes).map(Event::Reply);
    listen(io::stdin(), sender.clone(), command, |_| std::process::exit(0))?;
    listen(replies, sender, reply, |events| {
        let _ = events.send(Event::Closed);
    })?;
    let work = move || {
        let fonts = Typefaces::parse(sans, bold, mono).ok_or_else(broken)?;
        serve(&events, &mut requests, Box::leak(Box::new(fonts)), urgent)
    };
    let engine = std::thread::Builder::new().stack_size(STACK_SIZE).spawn(work)?;
    engine.join().map_err(|_| broken())?
}

fn main() -> ExitCode {
    let outcome = run();
    let _ = io::stdout().flush();
    match outcome {
        Ok(()) => std::process::exit(0),
        Err(e) => {
            eprintln!("hxweb-page: {e}");
            std::process::exit(1)
        }
    }
}
