mod draw;
mod input;
mod screen;
mod stats;
mod theme;
mod view;

use std::time::Duration;

use hxposix::fd::{self, STDIN, STDOUT};
use hxposix::{process, signal, system, terminal};

use input::Input;
use screen::Screen;
use stats::{Sample, Stats};
use view::{Action, View};

const DEFAULT_DELAY_MS: u64 = 1000;
const FIRST_SAMPLE_MS: u64 = 500;
const BATCH_SIZE: (usize, usize) = (100, 32);
const READ_CHUNK: usize = 256;
const ENTER: &str = "\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h\x1b[2J";
const LEAVE: &str = "\x1b[?1006l\x1b[?1000l\x1b[0m\x1b[2J\x1b[?25h\x1b[?1049l";
const STOP_SIGNALS: [i32; 3] = [signal::SIGTERM, signal::SIGHUP, signal::SIGINT];
const USAGE: &str = "usage: hxtop [-b] [-d seconds]";

struct Options {
    batch: bool,
    delay_ms: u64,
}

fn parse(args: &[String]) -> Option<Options> {
    let mut options = Options {
        batch: false,
        delay_ms: DEFAULT_DELAY_MS,
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-b" => options.batch = true,
            "-d" => {
                let seconds: f64 = args.next()?.parse().ok()?;
                options.delay_ms = (seconds * 1000.0).clamp(250.0, 10_000.0) as u64;
            }
            _ => return None,
        }
    }
    Some(options)
}

fn write_out(text: &str) {
    let _ = fd::write_all(STDOUT, text.as_bytes());
}

fn terminal_size() -> (usize, usize) {
    terminal::size(STDOUT)
        .map(|(rows, columns)| (usize::from(columns), usize::from(rows)))
        .unwrap_or(BATCH_SIZE)
}

fn batch(window_ms: u64) -> i32 {
    let before = Sample::take();
    std::thread::sleep(Duration::from_millis(window_ms));
    let now = Sample::take();
    let mut stats = Stats::new();
    stats.update(&before, &now);
    let (width, height) = match terminal::is_terminal(STDOUT) {
        true => terminal_size(),
        false => BATCH_SIZE,
    };
    let mut screen = Screen::new(width, height);
    let mut view = View::new(DEFAULT_DELAY_MS);
    view.selecting = false;
    view.draw(&mut screen, &stats);
    let mut text = screen.lines().join("\n");
    text.push('\n');
    write_out(&text);
    0
}

struct Session {
    stats: Stats,
    view: View,
    screen: Screen,
    sample: Sample,
    next_sample_ms: u64,
    dirty: bool,
}

fn now_ms() -> u64 {
    system::uptime_ms().unwrap_or(0)
}

impl Session {
    fn refresh(&mut self) {
        let sample = Sample::take();
        self.stats.update(&self.sample, &sample);
        self.sample = sample;
        self.next_sample_ms = now_ms() + self.view.delay_ms;
        self.dirty = true;
    }

    fn paint(&mut self) {
        self.dirty = false;
        let (width, height) = terminal_size();
        if (width, height) != (self.screen.width, self.screen.height) {
            self.screen = Screen::new(width, height);
            write_out("\x1b[0m\x1b[2J");
        }
        self.view.draw(&mut self.screen, &self.stats);
        if let Some(text) = &self.view.notice {
            view::notice(&mut self.screen, text);
        }
        let mut out = String::new();
        self.screen.render(&mut out);
        write_out(&out);
    }

    fn act(&mut self, action: Action) -> bool {
        match action {
            Action::Quit => return false,
            Action::Faster => self.view.faster(),
            Action::Slower => self.view.slower(),
            Action::NextSort => self.view.next_sort(),
            Action::Reverse => self.view.reverse = !self.view.reverse,
            Action::Filter => self.view.filtering = true,
            Action::Terminate => self.view.ask_terminate(),
            Action::Kill => self.view.ask_kill(),
            Action::ToggleSystem => self.view.show_system = !self.view.show_system,
            Action::SortBy(sort) => self.view.sort_by(sort),
            Action::Cancel => self.view.confirm = None,
            Action::Confirm => {
                if let Some(confirm) = self.view.confirm.take() {
                    self.view.notice = process::signal(confirm.pid, confirm.signal)
                        .err()
                        .map(|e| format!("cannot signal {}: {}", confirm.pid, e.describe()));
                    self.refresh();
                }
            }
        }
        true
    }

    fn filter_key(&mut self, input: Input) {
        match input {
            Input::Char(c) if !c.is_control() => self.view.filter.push(c),
            Input::Backspace => {
                self.view.filter.pop();
            }
            Input::Escape => {
                self.view.filter.clear();
                self.view.filtering = false;
            }
            Input::Enter => self.view.filtering = false,
            _ => {}
        }
        self.view.select_first();
    }

    fn confirm_key(&mut self, input: Input) -> Option<Action> {
        match input {
            Input::Char('y' | 'Y') | Input::Enter => Some(Action::Confirm),
            Input::Char('n' | 'N' | 'q') | Input::Escape => Some(Action::Cancel),
            Input::Click { x, y } => self.view.click(x, y),
            _ => None,
        }
    }

    fn key(&mut self, input: Input) -> Option<Action> {
        let page = self.view.page();
        match input {
            Input::Char('q') | Input::Interrupt => return Some(Action::Quit),
            Input::Char('+') => return Some(Action::Faster),
            Input::Char('-') => return Some(Action::Slower),
            Input::Char('s') => return Some(Action::NextSort),
            Input::Char('r') => return Some(Action::Reverse),
            Input::Char('f' | '/') => return Some(Action::Filter),
            Input::Char('t') => return Some(Action::Terminate),
            Input::Char('k') => return Some(Action::Kill),
            Input::Char('a') => return Some(Action::ToggleSystem),
            Input::Escape => self.view.filter.clear(),
            Input::Up | Input::Char('K') => self.view.move_selection(-1),
            Input::Down | Input::Char('J') => self.view.move_selection(1),
            Input::PageUp => self.view.move_selection(-page),
            Input::PageDown => self.view.move_selection(page),
            Input::Home => self.view.select_first(),
            Input::End => self.view.select_last(),
            Input::Wheel { up } => self.view.move_selection(if up { -3 } else { 3 }),
            Input::Click { x, y } => return self.view.click(x, y),
            _ => {}
        }
        None
    }

    fn handle(&mut self, input: Input) -> bool {
        self.dirty = true;
        self.view.notice = None;
        if matches!(input, Input::Interrupt) {
            return false;
        }
        let action = match (self.view.confirm.is_some(), self.view.filtering) {
            (true, _) => self.confirm_key(input),
            (false, true) if !matches!(input, Input::Click { .. } | Input::Wheel { .. }) => {
                self.filter_key(input);
                None
            }
            _ => self.key(input),
        };
        action.is_none_or(|a| self.act(a))
    }
}

fn interactive(delay_ms: u64) -> i32 {
    if !terminal::is_terminal(STDIN) || !terminal::is_terminal(STDOUT) {
        eprintln!("hxtop: standard input and output must be a terminal (use -b for a snapshot)");
        return 1;
    }
    let saved = match terminal::attributes(STDIN) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("hxtop: {}", e.describe());
            return 1;
        }
    };
    if let Err(e) = terminal::set_attributes(STDIN, &terminal::character_mode(&saved)) {
        eprintln!("hxtop: {}", e.describe());
        return 1;
    }
    for number in STOP_SIGNALS.into_iter().chain([signal::SIGWINCH]) {
        let _ = signal::catch(number);
    }
    write_out(ENTER);
    let mut session = Session {
        stats: Stats::new(),
        view: View::new(delay_ms),
        screen: Screen::new(0, 0),
        sample: Sample::take(),
        next_sample_ms: now_ms() + FIRST_SAMPLE_MS,
        dirty: true,
    };
    run(&mut session);
    write_out(LEAVE);
    let _ = terminal::set_attributes(STDIN, &saved);
    0
}

enum Pending {
    Stop,
    Resized,
    Nothing,
}

fn pending_signal() -> Pending {
    let pending = signal::take_pending();
    match (
        STOP_SIGNALS.iter().any(|&n| pending & 1 << n != 0),
        pending & 1 << signal::SIGWINCH != 0,
    ) {
        (true, _) => Pending::Stop,
        (false, true) => Pending::Resized,
        (false, false) => Pending::Nothing,
    }
}

fn run(session: &mut Session) {
    let mut buffer = [0u8; READ_CHUNK];
    loop {
        if now_ms() >= session.next_sample_ms {
            session.refresh();
        }
        if session.dirty {
            session.paint();
        }
        let wait = session.next_sample_ms.saturating_sub(now_ms()).max(1) as i32;
        if matches!(fd::readable_within(STDIN, wait), Ok(true)) {
            let count = fd::read(STDIN, &mut buffer).unwrap_or(0);
            if count == 0 {
                return;
            }
            for input in input::decode(&buffer[..count]) {
                if !session.handle(input) {
                    return;
                }
            }
        }
        match pending_signal() {
            Pending::Stop => return,
            Pending::Resized => session.dirty = true,
            Pending::Nothing => {}
        }
    }
}

fn main() {
    let args: Vec<String> = hxposix::process::arguments().into_iter().skip(1).collect();
    let Some(options) = parse(&args) else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let code = match options.batch {
        true => batch(options.delay_ms),
        false => interactive(options.delay_ms),
    };
    std::process::exit(code);
}
