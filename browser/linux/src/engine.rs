use std::cell::RefCell;
use std::collections::HashSet;
use std::io;
use std::process::{Child, Command as Program, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use hxweb_wire::{Command, Notice, Order, Report};
use nook_browser_core::Link;

use crate::Event;
use crate::pipes::{read_all, widen, write_all};
use crate::player::{self, Helper, Player};
use crate::roles::{OWN_PROGRAM, PAGE};

const CONSOLE: &str = "NOOK_CONSOLE";

#[derive(Default)]
struct Crew {
    player: Option<Player>,
    painter: Option<Player>,
    films: HashSet<u32>,
}

pub struct Engine {
    child: Child,
    commands: Sender<Command>,
    reports: Arc<Mutex<Vec<Report>>>,
    is_closed: Arc<AtomicBool>,
    crew: RefCell<Crew>,
    events: Sender<Event>,
}

impl Engine {
    pub fn start(events: Sender<Event>) -> io::Result<Self> {
        let broken = || io::Error::from(io::ErrorKind::BrokenPipe);
        let mut child = Program::new(OWN_PROGRAM)
            .arg(PAGE)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().ok_or_else(broken)?;
        let output = child.stdout.take().ok_or_else(broken)?;
        widen(&output);
        let (commands, waiting) = mpsc::channel();
        let reports = Arc::new(Mutex::new(Vec::new()));
        let is_closed = Arc::new(AtomicBool::new(false));
        let (filled, closed, waker) = (reports.clone(), is_closed.clone(), events.clone());
        std::thread::Builder::new().spawn(move || write_all(input, &waiting, Command::encode))?;
        let shows_console = std::env::var_os(CONSOLE).is_some();
        std::thread::Builder::new().spawn(move || {
            read_all(output, Report::decode, |report| {
                if let Report::Log(text) = &report
                    && shows_console
                {
                    eprintln!("page: {text}");
                }
                filled.lock().unwrap_or_else(PoisonError::into_inner).push(report);
                waker.send(Event::Page).is_ok()
            });
            closed.store(true, Ordering::Release);
            let _ = waker.send(Event::Page);
        })?;
        let able = commands.clone();
        std::thread::Builder::new().spawn(move || {
            if let Some(hard) = player::hardware() {
                let _ = able.send(Command::Film(Notice::Able { hard }));
            }
        })?;
        Ok(Self {
            child,
            commands,
            reports,
            is_closed,
            crew: RefCell::default(),
            events,
        })
    }

    fn paint(&self, order: Order) {
        let crew = &mut self.crew.borrow_mut();
        if crew.painter.is_none() {
            crew.painter = Player::start(Helper::Gpu, self.events.clone()).ok();
        }
        match &crew.painter {
            Some(painter) => painter.play(order),
            None => self.send(Command::Film(Notice::Painter { works: false })),
        }
    }
}

impl Link for Engine {
    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    fn take_reports(&self) -> (Vec<Report>, bool) {
        let is_closed = self.is_closed.load(Ordering::Acquire);
        let mut reports = self.reports.lock().unwrap_or_else(PoisonError::into_inner);
        (std::mem::take(&mut reports), is_closed)
    }

    fn play(&self, order: Order) {
        if let Order::Render { .. } = order {
            return self.paint(order);
        }
        let crew = &mut self.crew.borrow_mut();
        match order {
            Order::Open { film, .. } => {
                crew.films.insert(film);
                if crew.player.is_none() {
                    crew.player = Player::start(Helper::Media, self.events.clone()).ok();
                }
            }
            Order::Close { film } if !crew.films.remove(&film) => {
                if let Some(painter) = &crew.painter {
                    painter.play(order);
                }
                return;
            }
            _ => {}
        }
        match (&crew.player, order) {
            (Some(player), order) => player.play(order),
            (None, Order::Open { film, .. }) => self.send(Command::Film(Notice::Failed { film })),
            (None, _) => {}
        }
    }

    fn take_notices(&self) -> Vec<Notice> {
        let crew = &mut self.crew.borrow_mut();
        let mut notices = Vec::new();
        for player in crew.player.iter().chain(&crew.painter) {
            notices.extend(player.take_notices());
        }
        if crew.player.take_if(|p| p.is_lost()).is_some() {
            notices.extend(crew.films.drain().map(|film| Notice::Failed { film }));
        }
        if crew.painter.take_if(|p| p.is_lost()).is_some() {
            notices.push(Notice::Painter { works: false });
        }
        notices
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
