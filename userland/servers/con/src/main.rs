#![no_std]
#![no_main]

extern crate alloc;

mod journal;
mod keymap;
mod screen;
mod serial;
mod stream;
mod terminal;

use alloc::collections::VecDeque;
use alloc::sync::Arc;

use hxproto::console::{Error, READ_BYTES, Server, Service, Size, WRITE_BYTES};
use hxproto::transport::Listener;
use hxproto::vfs::{Error as VfsError, IO_BYTES, READY_READ, READY_WRITE, Termios};
use hxproto::watchers::{Watcher, Watchers};
use hxproto::{Bytes, Caller, Cap, device, gpu, input, proc};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::sync::Mutex;
use hxrt::sys::abi::CPtr;
use hxrt::{println, space, sys, thread};

use hxtty::Discipline;
use keymap::{Keymap, Keys};
use microhx_boot::splash::{self, Mode};
use screen::Screen;
use terminal::Terminal;

hxrt::main!(main);

const DEBUG_CONTROL: &str = "/cap/debug";
const DEVICES: &str = device::CONSOLE;
const GPU: &str = "/svc/gpu";
const INPUT: &str = "/svc/input";
const SERVICE: &str = "/svc/console";
const HEADLESS_COLUMNS: usize = 80;
const HEADLESS_ROWS: usize = 25;
const INPUT_LIMIT: usize = 4096;

pub struct Session {
    cap: CPtr,
    signaler: proc::Client,
    foreground: u64,
}

pub struct Typed {
    bytes: VecDeque<u8>,
    watcher: Option<CPtr>,
    pollers: Watchers,
    tty: Discipline,
    session: Option<Session>,
}

impl Typed {
    pub fn attach(&mut self, cap: CPtr) {
        let session = Session {
            cap,
            signaler: proc::Client::adopt(Endpoint(cap)),
            foreground: 0,
        };
        if let Some(old) = self.session.replace(session) {
            let _ = space::destroy(old.cap);
        }
    }

    pub fn set_foreground(&mut self, group: u64) -> Result<(), VfsError> {
        let session = self.session.as_mut().ok_or(VfsError::NotTerminal)?;
        if group != 0 && session.signaler.signal_group(group, 0).is_err() {
            return Err(VfsError::NoAccess);
        }
        session.foreground = group;
        Ok(())
    }

    pub fn foreground(&self) -> Result<u64, VfsError> {
        self.session.as_ref().map(|s| s.foreground).ok_or(VfsError::NotTerminal)
    }

    fn job_signal(&self, b: u8) -> Option<(u8, u64)> {
        let group = self.session.as_ref().map(|s| s.foreground).filter(|&g| g != 0)?;
        self.tty.signal_for(b).map(|n| (n, group))
    }

    fn interrupt(&mut self, number: u8, group: u64, display: &Mutex<Display>) {
        self.bytes.clear();
        let shown = hxtty::shown_for(number);
        self.tty.flush_input(&mut |echo| display.lock().write(echo), shown);
        if let Some(session) = &self.session {
            let _ = session.signaler.signal_group(group, number);
        }
    }

    fn push(&mut self, bytes: &[u8], display: &Mutex<Display>) {
        for &b in bytes {
            if let Some((number, group)) = self.job_signal(b) {
                self.interrupt(number, group, display);
                continue;
            }
            if self.bytes.len() == INPUT_LIMIT {
                self.bytes.pop_front();
            }
            self.bytes.push_back(b);
        }
        self.pump(display);
        if !self.pollers.is_empty() {
            self.absorb(display);
            if self.tty.readable() {
                self.pollers.wake_all();
            }
        }
        if let Some(w) = self.watcher.filter(|_| !self.bytes.is_empty()) {
            Notification(w).signal();
        }
    }

    fn absorb(&mut self, display: &Mutex<Display>) {
        while let Some(b) = self.bytes.pop_front() {
            self.tty.feed(b, &mut |echo| display.lock().write(echo));
        }
    }

    pub fn pending(&mut self, display: &Mutex<Display>) -> usize {
        self.pump(display);
        self.absorb(display);
        self.tty.pending()
    }

    pub fn poll(&mut self, events: u16, watcher: Option<Watcher>, display: &Mutex<Display>) -> u16 {
        self.pump(display);
        self.absorb(display);
        let readable = if self.tty.readable() { READY_READ } else { 0 };
        let ready = (readable | READY_WRITE) & events;
        match (ready, watcher) {
            (0, Some(w)) => self.pollers.add(w),
            (_, Some(w)) => w.discard(),
            (_, None) => {}
        }
        ready
    }

    pub fn read_now(&mut self, count: usize, display: &Mutex<Display>) -> Result<Bytes<IO_BYTES>, VfsError> {
        self.pump(display);
        self.absorb(display);
        self.tty.take_now(count)
    }

    pub fn pump(&mut self, display: &Mutex<Display>) {
        while self.tty.waiting() {
            if let Some(b) = self.bytes.pop_front() {
                self.tty.feed(b, &mut |echo| display.lock().write(echo));
            } else if !self.tty.deliver() {
                break;
            }
        }
    }

    pub fn configure(&mut self, attributes: Termios, flush: bool) -> Result<(), VfsError> {
        if flush {
            self.bytes.clear();
        }
        self.tty.configure(attributes, flush)
    }
}

pub struct Display {
    terminal: Terminal,
    screen: Option<Screen>,
    frames: Option<Notification>,
    stale: bool,
    finishing: bool,
}

impl Display {
    pub fn size(&self) -> (u16, u16) {
        let fit = |n: usize| u16::try_from(n).unwrap_or(u16::MAX);
        (fit(self.terminal.rows), fit(self.terminal.columns))
    }

    pub fn translate_newlines(&mut self, on: bool) {
        self.terminal.newline_returns = on;
    }

    pub fn write(&mut self, bytes: &[u8]) {
        sys::debug_echo(bytes);
        self.terminal.feed(bytes);
        self.refresh();
    }

    fn show_log(&mut self, bytes: &[u8]) {
        let returns = core::mem::replace(&mut self.terminal.newline_returns, true);
        self.terminal.feed(bytes);
        self.terminal.newline_returns = returns;
        self.refresh();
    }

    fn refresh(&mut self) {
        if !self.stale
            && let Some(frames) = self.frames
        {
            self.stale = true;
            frames.signal();
        }
    }

    fn render(&mut self) -> bool {
        self.stale = false;
        match &mut self.screen {
            Some(screen) => {
                screen.show(&mut self.terminal);
                screen.animating()
            }
            None => false,
        }
    }

    fn boot_progress(&mut self, permille: u16) {
        if let Some(screen) = &mut self.screen {
            screen.progress(permille);
        }
        self.refresh();
    }

    fn bar_full(&self) -> bool {
        self.screen.as_ref().is_none_or(Screen::bar_full)
    }

    fn hide_bar(&mut self) {
        if let Some(screen) = &mut self.screen {
            screen.hide_bar();
        }
        self.refresh();
    }

    fn boot_finished(&mut self) {
        if let Some(screen) = &mut self.screen {
            screen.progress(splash::PERMILLE);
        }
        self.finishing = true;
        self.refresh();
    }
}

const FRAME_NS: u64 = 16_000_000;
const FINISH_PAUSE_NS: u64 = 300_000_000;
const HANDOFF_LIMIT_NS: u64 = 3_000_000_000;
const FULL_BAR_PAUSE_NS: u64 = 250_000_000;
const LOGO_PAUSE_NS: u64 = 350_000_000;

fn render(display: Arc<Mutex<Display>>, frames: Notification) {
    loop {
        frames.wait();
        let _ = hxrt::time::sleep_ns(FRAME_NS);
        let mut shown = display.lock();
        let animating = shown.render();
        if !animating && core::mem::take(&mut shown.finishing) {
            drop(shown);
            let _ = hxrt::time::sleep_ns(FINISH_PAUSE_NS);
            let mut shown = display.lock();
            if let Some(screen) = &mut shown.screen {
                screen.finish_splash();
            }
            shown.render();
        } else if animating {
            frames.signal();
        }
    }
}

struct Console {
    display: Arc<Mutex<Display>>,
    typed: Arc<Mutex<Typed>>,
    stream: CPtr,
}

impl Server for Console {
    fn write(&mut self, _: &Caller, data: Bytes<WRITE_BYTES>) -> Result<(), Error> {
        self.display.lock().write(data.as_slice());
        Ok(())
    }

    fn read(&mut self, _: &Caller) -> Result<Bytes<READ_BYTES>, Error> {
        let mut typed = self.typed.lock();
        typed.tty.reset();
        let n = typed.bytes.len().min(READ_BYTES);
        let mut out = [0u8; READ_BYTES];
        for (dst, b) in out.iter_mut().zip(typed.bytes.drain(..n)) {
            *dst = b;
        }
        Bytes::from_slice(&out[..n]).ok_or(Error::NoMemory)
    }

    fn notify(&mut self, _: &Caller, signal: Cap) -> Result<(), Error> {
        let Cap::Slot(signal) = signal else {
            return Err(Error::BadSignal);
        };
        let mut typed = self.typed.lock();
        if let Some(old) = typed.watcher.replace(signal) {
            let _ = space::destroy(old);
        }
        if !typed.bytes.is_empty() {
            Notification(signal).signal();
        }
        Ok(())
    }

    fn size(&mut self, _: &Caller) -> Result<Size, Error> {
        let display = self.display.lock();
        Ok(Size {
            columns: display.terminal.columns as u16,
            rows: display.terminal.rows as u16,
        })
    }

    fn terminal(&mut self, _: &Caller) -> Result<Cap, Error> {
        Ok(Cap::Slot(self.stream))
    }

    fn boot_progress(&mut self, _: &Caller, permille: u16) -> Result<(), Error> {
        self.display.lock().boot_progress(permille);
        Ok(())
    }

    fn boot_finished(&mut self, _: &Caller) -> Result<(), Error> {
        self.display.lock().boot_finished();
        Ok(())
    }

    fn boot_handoff(&mut self, _: &Caller) -> Result<(), Error> {
        self.display.lock().boot_progress(splash::PERMILLE);
        let deadline = hxrt::time::monotonic_ns().saturating_add(HANDOFF_LIMIT_NS);
        while !self.display.lock().bar_full() && hxrt::time::monotonic_ns() < deadline {
            let _ = hxrt::time::sleep_ns(FRAME_NS);
        }
        let _ = hxrt::time::sleep_ns(FULL_BAR_PAUSE_NS);
        self.display.lock().hide_bar();
        let _ = hxrt::time::sleep_ns(LOGO_PAUSE_NS);
        Ok(())
    }
}

fn open_screen() -> Option<Screen> {
    let mode = hxrt::lookup(DEVICES)
        .and_then(|p| device::Client::connect(Endpoint(p)).ok())
        .and_then(|p| p.splash().ok())
        .map_or(Mode::Console, Mode::from_wire);
    let Some(gpu) = hxrt::lookup(GPU).and_then(|g| gpu::Client::connect(Endpoint(g)).ok()) else {
        println!("hxcon: no {GPU}");
        return None;
    };
    let opened = hxgpu::Canvas::open(gpu)
        .map_err(|e| alloc::format!("{e:?}"))
        .and_then(|canvas| {
            canvas.present().map_err(|e| alloc::format!("{e:?}"))?;
            Screen::new(canvas, mode).map_err(|e| alloc::format!("{e:?}"))
        });
    match opened {
        Ok(screen) => {
            println!("hxcon: {}x{} text", screen.columns(), screen.rows());
            Some(screen)
        }
        Err(e) => {
            println!("hxcon: no screen: {e}");
            None
        }
    }
}

fn keyboard(typed: Arc<Mutex<Typed>>, display: Arc<Mutex<Display>>) {
    let Some(endpoint) = hxrt::lookup(INPUT) else { return };
    let connected = input::Client::connect(Endpoint(endpoint)).ok().and_then(|client| {
        let signal = Notification::new().ok()?;
        let minted = signal.mint(1).ok()?;
        client.notify(Cap::Slot(minted.0)).ok()?;
        Some((client, signal))
    });
    let Some((client, signal)) = connected else {
        println!("hxcon: no keyboard");
        return;
    };
    let mut keymap = Keymap::default();
    loop {
        while let Ok(Some(event)) = client.next() {
            match keymap.translate(event) {
                Keys::One(b) => typed.lock().push(&[b], &display),
                Keys::Sequence(s) => typed.lock().push(s, &display),
                Keys::None => {}
            }
        }
        signal.wait();
    }
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let Some(service) = hxrt::lookup(SERVICE) else {
        println!("hxcon: needs {SERVICE}");
        return 1;
    };
    if let Some(control) = hxrt::lookup(DEBUG_CONTROL) {
        sys::debug::set_control(control);
    }
    let screen = open_screen();
    let (columns, rows) = screen
        .as_ref()
        .map_or((HEADLESS_COLUMNS, HEADLESS_ROWS), |s| (s.columns(), s.rows()));
    let Ok(typed) = Mutex::new(Typed {
        bytes: VecDeque::new(),
        watcher: None,
        pollers: Watchers::new(),
        tty: Discipline::new(),
        session: None,
    }) else {
        println!("hxcon: cannot create a mutex");
        return 1;
    };
    let typed = Arc::new(typed);
    let frames = screen.as_ref().and_then(|_| Notification::new().ok());
    let Ok(display) = Mutex::new(Display {
        terminal: Terminal::new(columns, rows),
        screen,
        frames,
        stale: false,
        finishing: false,
    }) else {
        println!("hxcon: cannot create a mutex");
        return 1;
    };
    let display = Arc::new(display);
    let replayed = journal::catch_up(&display);
    if let Some(frames) = frames {
        let painted = display.clone();
        if let Err(e) = thread::spawn(move || render(painted, frames)) {
            println!("hxcon: cannot start the render thread: {e:?}");
        }
        let logged = display.clone();
        if let Err(e) = thread::spawn(move || journal::follow(logged, replayed)) {
            println!("hxcon: cannot start the log thread: {e:?}");
        }
    }
    let (reader, shown) = (typed.clone(), display.clone());
    if let Err(e) = thread::spawn(move || keyboard(reader, shown)) {
        println!("hxcon: cannot start the keyboard thread: {e:?}");
    }
    let (reader, shown) = (typed.clone(), display.clone());
    if let Err(e) = thread::spawn(move || serial::follow(&reader, &shown)) {
        println!("hxcon: cannot start the serial thread: {e:?}");
    }
    let stream = match stream::start(display.clone(), typed.clone()) {
        Ok(cap) => cap,
        Err(e) => {
            println!("hxcon: cannot start the terminal stream: {e:?}");
            return 1;
        }
    };
    let mut console = Service(Console { display, typed, stream });
    match Listener::new(Endpoint(service)) {
        Ok(mut listener) => {
            listener.serve(&mut console, |_| false);
            0
        }
        Err(e) => {
            println!("hxcon: listener: {e:?}");
            1
        }
    }
}
