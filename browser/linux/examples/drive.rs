#[path = "../src/roles.rs"]
mod roles;
#[path = "../src/training.rs"]
mod training;

use std::fs::File;
use std::io::Write;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use hxdraw::{ImageMut, Rect};
use hxweb_scene::Typefaces;
use hxweb_wire::{Command, Key, Modifiers, Pointer};
use nook_browser_core::{Canvas, Tab, resolve};

use nook_browser_wayland::{Engine, Event, Host};

const FRAME: Duration = Duration::from_millis(16);
const USAGE: &str = "usage: drive <url> <width>x<height> <step>...
steps: wait <ms> | move <x> <y> | watch <ms> | click <x> <y> | scroll <by> | type <text> | key <enter|escape|tab> | shot <file.ppm>";

#[derive(Default)]
struct Tally {
    frames: u32,
    drawing: Duration,
    longest: Duration,
    longest_turn: Duration,
    films: u32,
}

struct Driver {
    tab: Tab<Engine>,
    canvas: Canvas,
    faces: &'static Typefaces<'static>,
    events: Receiver<Event>,
    size: (u32, u32),
    tally: Tally,
    is_stale: bool,
    last: Instant,
}

impl Driver {
    fn turn(&mut self) {
        let started = Instant::now();
        let films = self.tab.show_films();
        if !films.is_empty() {
            self.tally.films += 1;
            let places = self.tab.places_of(&films);
            self.canvas.update_places(&self.tab, self.faces, &places);
        }
        let (reports, is_closed) = self.tab.take_reports();
        let changes = self.tab.apply(reports, self.size.1);
        changes.log.iter().for_each(|line| eprintln!("page: {line}"));
        changes.open.iter().for_each(|url| eprintln!("opens {url}"));
        if is_closed {
            eprintln!("the page engine stopped");
            self.tab.fail();
        }
        self.is_stale |= changes.scene;
        if self.is_stale && self.last.elapsed() >= FRAME {
            (self.last, self.is_stale) = (Instant::now(), false);
            self.canvas.update(&mut self.tab, self.faces, self.size);
            let cost = self.last.elapsed();
            self.tally.frames += 1;
            self.tally.drawing += cost;
            self.tally.longest = self.tally.longest.max(cost);
        }
        self.tally.longest_turn = self.tally.longest_turn.max(started.elapsed());
    }

    fn wait(&mut self, time: Duration) {
        let until = Instant::now() + time;
        self.tally = Tally::default();
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match self.events.recv_timeout(left.min(FRAME)) {
                Ok(_) => self.events.try_iter().for_each(drop),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.turn();
        }
        let Tally {
            frames,
            drawing,
            longest,
            longest_turn,
            films,
        } = &self.tally;
        eprintln!(
            "{time:?}: {frames} frames, {films} films, drawing {drawing:?} at most {longest:?}, turn at most {longest_turn:?}, {} items, title {}",
            self.tab.scene.items.len(),
            self.tab.title
        );
    }

    fn point(&self, action: Pointer, (x, y): (i32, i32)) {
        self.tab.send(Command::Pointer {
            action,
            x,
            y,
            modifiers: Modifiers::default(),
        });
    }

    fn press(&self, key: Key) {
        let modifiers = Modifiers::default();
        self.tab.send(Command::Key { key, modifiers });
    }

    fn scroll(&mut self, by: i32) {
        let limit = self.tab.limit(self.size.1).max(0);
        self.tab.top = (self.tab.top + by).clamp(0, limit);
        self.tab.goal = self.tab.top;
        self.is_stale = true;
        self.tab.tell_scroll();
    }

    fn shoot(&mut self, path: &str) -> std::io::Result<()> {
        let (width, height) = self.size;
        let mut pixels = vec![0xffff_ffffu32; width as usize * height as usize];
        self.canvas.update(&mut self.tab, self.faces, self.size);
        if let Ok(mut target) = ImageMut::new(&mut pixels, width, height, width as usize) {
            self.canvas.show(&mut target, Rect::sized(width, height));
        }
        let mut file = File::create(path)?;
        write!(file, "P6\n{width} {height}\n255\n")?;
        let rgb: Vec<u8> = pixels
            .iter()
            .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
            .collect();
        file.write_all(&rgb)
    }

    fn step(&mut self, step: &str) -> Option<()> {
        let (name, rest) = step.split_once(' ').unwrap_or((step, ""));
        let pair = || {
            let (x, y) = rest.split_once(' ')?;
            Some((x.parse::<i32>().ok()?, y.parse::<i32>().ok()?))
        };
        match name {
            "wait" => self.wait(Duration::from_millis(rest.parse().ok()?)),
            "watch" => {
                let started = Instant::now();
                let mut seen = Vec::new();
                while started.elapsed() < Duration::from_millis(rest.parse().ok()?) {
                    let before = self.tally.frames;
                    let _ = self.events.recv_timeout(Duration::from_millis(4));
                    self.turn();
                    if self.tally.frames != before {
                        seen.push(started.elapsed().as_millis());
                    }
                }
                eprintln!("frames at {seen:?} ms");
            }
            "move" => self.point(Pointer::Move, pair()?),
            "click" => {
                let place = pair()?;
                [Pointer::Move, Pointer::Press, Pointer::Release]
                    .into_iter()
                    .for_each(|action| self.point(action, place));
            }
            "scroll" => self.scroll(rest.parse().ok()?),
            "wheel" => {
                let (place, by) = rest.rsplit_once(' ')?;
                let (x, y) = place.split_once(' ')?;
                let at = (x.parse().ok()?, y.parse().ok()?);
                self.tab.wheel(at, by.parse().ok()?, self.size.1);
                self.is_stale = true;
            }
            "type" => rest.chars().for_each(|c| self.press(Key::Char(c))),
            "key" => self.press(match rest {
                "enter" => Key::Enter,
                "escape" => Key::Escape,
                "tab" => Key::Tab,
                _ => return None,
            }),
            "shot" => self.shoot(rest).ok()?,
            _ => return None,
        }
        Some(())
    }
}

fn page() -> std::process::Command {
    let mut program = std::process::Command::new(roles::OWN_PROGRAM);
    program.arg(roles::PAGE).env_clear();
    program
}

fn run(url: &str, size: (u32, u32), steps: &[String]) -> Option<()> {
    let (sender, events) = mpsc::channel();
    let host = Host {
        faces: roles::faces()?,
        connections: "",
        page,
        helper: |_| None,
        opener: "",
        look: None,
    };
    let mut driver = Driver {
        tab: Tab::new(Engine::start(host, sender).ok()?),
        canvas: Canvas::default(),
        faces: host.faces,
        events,
        size,
        tally: Tally::default(),
        is_stale: false,
        last: Instant::now(),
    };
    driver.tab.send(Command::Resize {
        width: size.0,
        height: size.1,
        dark: false,
    });
    driver.tab.open(&resolve(url));
    steps.iter().try_for_each(|step| driver.step(step))
}

fn main() -> ExitCode {
    if let Some(code) = roles::run() {
        return code;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome = args.split_first_chunk::<2>().and_then(|([url, size], steps)| {
        let (width, height) = size.split_once('x')?;
        run(url, (width.parse().ok()?, height.parse().ok()?), steps)
    });
    match outcome {
        Some(()) => ExitCode::SUCCESS,
        None => {
            eprintln!("{USAGE}");
            ExitCode::FAILURE
        }
    }
}
