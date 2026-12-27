use std::fs::File;
use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use hxfetch::Fetcher;
use hxtls::TrustStore;
use hxweb::{STACK_SIZE, Tab};
use hxweb_wire::{Command, Notice, Order, Pointer, Reply, Report, Request};
use nook_browser_core::Link;
use nook_scene::Typefaces;

use crate::Event;
use crate::player::{self, Helper, Player};

const WORKERS: usize = 8;
const IDLE: Duration = Duration::from_secs(3600);
const ROOTS: &str = include_str!("../../../userland/web/roots/cert.pem");

enum Input {
    Command(Command),
    Reply(Reply),
    Close,
}

pub struct Engine {
    input: Sender<Input>,
    reports: Arc<Mutex<Vec<Report>>>,
    thread: std::thread::JoinHandle<()>,
    player: Mutex<Option<Player>>,
    painter: Mutex<Option<Player>>,
    events: Sender<Event>,
}

fn is_superseded(input: &Input, next: Option<&Input>) -> bool {
    use Command::{Pointer as Point, Resize, Scrolled};
    const MOVE: Pointer = Pointer::Move;
    match (input, next) {
        (Input::Command(first), Some(Input::Command(second))) => matches!(
            (first, second),
            (Resize { .. }, Resize { .. })
                | (Scrolled { .. }, Scrolled { .. })
                | (Point { action: MOVE, .. }, Point { action: MOVE, .. })
        ),
        _ => false,
    }
}

fn serve(
    faces: &'static Typefaces<'static>,
    inputs: &Receiver<Input>,
    jobs: &Sender<Request>,
    shown: &impl Fn(Vec<Report>) -> bool,
) {
    let mut tab = Tab::new(faces, Instant::now());
    if let Some(hard) = player::hardware() {
        tab.command(Command::Film(Notice::Able { hard }));
    }
    loop {
        let wait = tab
            .deadline()
            .map_or(IDLE, |d| d.saturating_duration_since(Instant::now()));
        let first = match inputs.recv_timeout(wait) {
            Ok(input) => Some(input),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let mut pending = first.into_iter().chain(inputs.try_iter()).peekable();
        while let Some(input) = pending.next() {
            match input {
                input if is_superseded(&input, pending.peek()) => {}
                Input::Command(command) => tab.command(command),
                Input::Reply(reply) => tab.reply(reply),
                Input::Close => return,
            }
        }
        tab.advance(Instant::now());
        if tab.take_requests().into_iter().any(|r| jobs.send(r).is_err()) || !shown(tab.take_reports()) {
            return;
        }
    }
}

impl Engine {
    pub fn start(faces: fn() -> Option<&'static Typefaces<'static>>, events: Sender<Event>) -> io::Result<Self> {
        let fetcher = Fetcher::new(TrustStore::from_pem(ROOTS), Box::new(File::open("/dev/urandom")?));
        let fetcher = Arc::new(fetcher);
        let (input, inputs) = mpsc::channel();
        let (jobs, queue) = mpsc::channel::<Request>();
        let queue = Arc::new(Mutex::new(queue));
        for _ in 0..WORKERS {
            let (fetcher, queue, replies) = (fetcher.clone(), queue.clone(), input.clone());
            std::thread::spawn(move || {
                loop {
                    let next = queue.lock().unwrap_or_else(PoisonError::into_inner).recv();
                    let Ok(request) = next else {
                        return;
                    };
                    if replies.send(Input::Reply(fetcher.fetch(&request))).is_err() {
                        return;
                    }
                }
            });
        }
        let reports = Arc::new(Mutex::new(Vec::new()));
        let own_events = events.clone();
        let filled = reports.clone();
        let work = move || {
            let shown = |new: Vec<Report>| {
                if new.is_empty() {
                    return true;
                }
                filled.lock().unwrap_or_else(PoisonError::into_inner).extend(new);
                events.send(Event::Page).is_ok()
            };
            if let Some(faces) = faces() {
                serve(faces, &inputs, &jobs, &shown);
            }
            let _ = events.send(Event::Page);
        };
        let thread = std::thread::Builder::new().stack_size(STACK_SIZE).spawn(work)?;
        Ok(Self {
            input,
            reports,
            thread,
            player: Mutex::default(),
            painter: Mutex::default(),
            events: own_events,
        })
    }
}

impl Link for Engine {
    fn send(&self, command: Command) {
        let _ = self.input.send(Input::Command(command));
    }

    fn take_reports(&self) -> (Vec<Report>, bool) {
        let mut reports = self.reports.lock().unwrap_or_else(PoisonError::into_inner);
        (std::mem::take(&mut reports), self.thread.is_finished())
    }

    fn play(&self, order: Order) {
        if let Order::Render { .. } | Order::Close { .. } = order {
            let mut painter = self.painter.lock().unwrap_or_else(PoisonError::into_inner);
            let is_render = matches!(order, Order::Render { .. });
            if painter.is_none() && is_render {
                *painter = Player::start(Helper::Gpu, self.events.clone());
            }
            if painter.as_ref().is_none_or(|p| p.play(&order).is_err()) {
                *painter = None;
            }
            if is_render {
                if painter.is_none() {
                    self.send(Command::Film(Notice::Painter { works: false }));
                }
                return;
            }
        }
        let mut player = self.player.lock().unwrap_or_else(PoisonError::into_inner);
        if player.is_none() && matches!(order, Order::Open { .. }) {
            *player = Player::start(Helper::Media, self.events.clone());
        }
        let is_lost = player.as_ref().is_none_or(|p| p.play(&order).is_err());
        if is_lost {
            *player = None;
            if let Order::Open { film, .. } | Order::Play { film } | Order::Feed { film, .. } = order {
                self.send(Command::Film(Notice::Failed { film }));
            }
        }
    }

    fn take_notices(&self) -> Vec<Notice> {
        let of = |helper: &Mutex<Option<Player>>| {
            let helper = helper.lock().unwrap_or_else(PoisonError::into_inner);
            helper.as_ref().map(Player::take_notices).unwrap_or_default()
        };
        let mut notices = of(&self.player);
        notices.extend(of(&self.painter));
        notices
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.input.send(Input::Close);
    }
}
