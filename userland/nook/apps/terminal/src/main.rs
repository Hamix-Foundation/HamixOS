#![no_std]
#![no_main]

extern crate alloc;

mod console;
mod error;
mod launch;
mod looks;
mod painter;
mod preferences;
mod pty;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use hxdisplay::Connection;
use hxproto::window::{FOCUS_IN, FOCUS_OUT};
use hxrt::println;
use hxrt::sync::Mutex;
use nook_ui::Response;
use nook_ui::app::resolve_program;
use nook_ui::session::{Child, Launch, Session};
use nook_ui::terminal::Terminal;

use console::{
    ABOUT, CLOSE, COPY, Clicks, Console, Hold, NEW_WINDOW, PASTE, SELECT_ALL, SETTINGS, grid, open_window, wear,
};
use error::TerminalError;
use launch::{base_name, command};
use looks::{FontShelf, Looks};
use painter::Shown;
use preferences::{Preferences, Verdict};
use pty::{Output, open_pty, start_reader};

hxrt::main!(main);

const TERM: &str = "xterm-256color";
const HOME: &str = "HOME=";
const WHEEL_LINES: i32 = 3;
const PROGRAM: &str = "nook-terminal";

fn open_another(session: &Session, environment: &[String]) -> Option<Child> {
    let Some(path) = resolve_program(PROGRAM) else {
        println!("nook-terminal: {PROGRAM} not found");
        return None;
    };
    let argv = alloc::vec![String::from(PROGRAM)];
    let home = environment.iter().find_map(|e| e.strip_prefix(HOME));
    let launch = Launch {
        path: &path,
        argv: &argv,
        environment,
        directory: home,
        stdio: [None, None, None],
    };
    match session.spawn(&launch) {
        Ok(child) => {
            println!("nook-terminal: opened another window as {}", child.pid);
            Some(child)
        }
        Err(e) => {
            println!("nook-terminal: cannot open another window: {e}");
            None
        }
    }
}

fn run() -> Result<(), TerminalError> {
    let connection = Connection::open()?;
    let session = Session::connect().ok_or(TerminalError::NoService)?;
    let (mut window, view, name) = open_window(&connection)?;
    let looks = Looks::saved();
    let mut shelf = None;
    wear(&mut window, view, &looks, &mut shelf);
    window.redraw()?;
    let (metrics, rows, columns) = grid(&mut window, view, &looks);
    let pty = open_pty()?;
    pty.master.terminal_resize(rows as u16, columns as u16)?;
    let environment = session.environment(&[("TERM", TERM)]);
    let argv = command(&environment);
    let program = argv.first().cloned().unwrap_or_default();
    let path = resolve_program(&program).ok_or_else(|| TerminalError::NoShell(program.clone()))?;
    let mut shown_argv = argv.clone();
    if let Some(first) = shown_argv.first_mut() {
        *first = String::from(base_name(&path));
    }
    let home = environment.iter().find_map(|e| e.strip_prefix(HOME));
    let stdio = Some(pty.slave.endpoint().0);
    let launch = Launch {
        path: &path,
        argv: &shown_argv,
        environment: &environment,
        directory: home,
        stdio: [stdio, stdio, stdio],
    };
    let child = session.spawn(&launch).map_err(TerminalError::Spawn)?;
    let pid = child.pid;
    let mut children: Vec<Child> = alloc::vec![child];
    let waker = connection.waker()?;
    let output = Arc::new(Mutex::new(Output::default()).map_err(|_| TerminalError::NoService)?);
    if !start_reader(pty.master.endpoint(), output.clone(), waker) {
        return Err(TerminalError::NoService);
    }
    if let Ok(child_waker) = connection.waker() {
        session.watch(child_waker);
    }
    let text = window.on_screen(window.frame_of(view));
    println!("nook-terminal: text at {},{}", text.x, text.y);
    println!("nook-terminal: running {path} on {} ({columns}x{rows})", pty.name);
    let mut state = Console {
        window,
        view,
        name,
        term: Terminal::new(rows, columns),
        metrics,
        master: pty.master,
        focused: true,
        answered: false,
        title: None,
        shown: Shown::default(),
        buttons: 0,
        roller: None,
        stretch: 0,
        rest: 0,
        looks,
        shelf,
        hold: Hold::default(),
        bar_shown: (false, 0, 0),
        clicks: Clicks::default(),
    };
    let mut preferences: Option<Preferences> = None;
    state.redraw()?;
    state.window.show()?;
    state.redraw()?;
    loop {
        let mut dirty = false;
        while let Some(event) = connection.event() {
            if let Some(open) = preferences.as_mut().filter(|open| open.owns(&event)) {
                match open.handle(event) {
                    Some(Verdict::Changed(looks)) => {
                        state.change_looks(looks)?;
                        if let Some(shelf) = &state.shelf {
                            open.refresh(shelf);
                        }
                    }
                    Some(Verdict::Closed) => preferences = None,
                    None => {}
                }
                dirty = true;
                continue;
            }
            match event.kind {
                FOCUS_IN => state.focused = true,
                FOCUS_OUT => state.focused = false,
                _ => {}
            }
            if state.mouse(&event) {
                dirty = true;
                continue;
            }
            match state.window.handle(event) {
                Some(Response::Close | Response::Menu(CLOSE)) => {
                    println!("nook-terminal: closed");
                    return Ok(());
                }
                Some(Response::Key(key)) => state.key(key),
                Some(Response::Wheel(wheel)) => {
                    state.term.scroll_view(-wheel.pixels(WHEEL_LINES));
                }
                Some(Response::Scroll(step)) => state.feel(step),
                Some(Response::Resized(..)) => state.resize()?,
                Some(Response::Menu(PASTE)) => state.paste(),
                Some(Response::Menu(COPY)) => state.copy(),
                Some(Response::Menu(SELECT_ALL)) => state.term.select_all(),
                Some(Response::Menu(SETTINGS)) => match &preferences {
                    Some(open) => open.raise(),
                    None => {
                        let shelf = state.shelf.get_or_insert_with(FontShelf::fill);
                        preferences = Some(Preferences::open(&connection, &state.looks, shelf)?);
                    }
                },
                Some(Response::Secondary(_, x, y)) => state.offer(x, y),
                Some(Response::Menu(ABOUT)) => state.about(),
                Some(Response::Menu(NEW_WINDOW)) => children.extend(open_another(&session, &environment)),
                _ => {}
            }
            dirty = true;
        }
        let (bytes, closed) = {
            let mut out = output.lock();
            (core::mem::take(&mut out.bytes), out.closed)
        };
        if !bytes.is_empty() {
            state.feed(&bytes);
            dirty = true;
        }
        for exit in session.reap(&mut children) {
            if exit.pid == pid {
                println!("nook-terminal: {program} exited with {}", exit.code);
                return Ok(());
            }
        }
        if closed {
            println!("nook-terminal: {} hung up", pty.name);
            return Ok(());
        }
        state.window.tick();
        if let Some(open) = &mut preferences {
            open.tick()?;
        }
        dirty |= state.roll();
        if dirty || state.window.ui().is_dirty() {
            state.redraw()?;
        }
        connection.wait();
    }
}

fn main() -> i32 {
    match run() {
        Ok(()) => 0,
        Err(e) => {
            println!("nook-terminal: {e}");
            1
        }
    }
}
