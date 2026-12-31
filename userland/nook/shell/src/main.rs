#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;

use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxproto::input::{BRIGHTNESS_DOWN, BRIGHTNESS_UP, LOGO, MUTE, POWER, VOLUME_DOWN, VOLUME_UP};
use hxproto::time;
use hxproto::window::{BUTTONS, DESKTOP, Event, FOCUS_OUT, KEY, LAYER_PANEL, LAYOUT, SPECIAL_KEY, SWITCH, WINDOWS};
use hxrt::println;
use nook_ui::app::{AppWindow, config_value, read_bytes, read_config};
use nook_ui::system::{self, POWER_BUTTON_KEY, PowerButton, REST_KEY, Sound};
use nook_ui::zones::{DEFAULT_ZONE, ZONE_KEY, Zone};
use nook_ui::{NodeId, ROOT, Response, Spec, icons};

use crate::context::{Command, ContextMenu};
use crate::desktop::{Desktop, Outcome, Request};
use crate::desktops::DesktopSwitch;
use crate::gauge::Gauge;
use crate::launch::Launcher;
use crate::layouts::LayoutButton;
use crate::menu::{Choice, Menu};
use crate::switcher::Switcher;
use crate::taskbar::Taskbar;
use crate::tray::{Indicator, Outcome as TrayOutcome, Popover, Tray, Volume};

mod context;
mod desktop;
mod desktops;
mod gauge;
mod launch;
mod layouts;
mod menu;
mod switcher;
mod taskbar;
mod tray;

hxrt::main!(main);

const LEFT_CTRL: u16 = 29;
const RIGHT_CTRL: u16 = 97;
const LEFT_ALT: u16 = 56;
const RIGHT_ALT: u16 = 100;
const BACKSPACE: u16 = 14;
const RELEASED: u32 = 0;
const LEFT_BUTTON: u32 = 1;
const PANEL_HEIGHT: u32 = 36;
const MENU_GAP: i32 = 8;
const TRAY_GAP: i32 = 4;
const SHADOW_MARGIN: u32 = 16;
const TICK_NS: u64 = 1_000_000_000;
const NS_PER_SECOND: i64 = 1_000_000_000;
const MINUTES_PER_DAY: i64 = 1_440;
const NS_PER_MINUTE: i64 = 60 * NS_PER_SECOND;
const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const UNSET_CLOCK: i64 = 0;
const BRIGHTNESS_STEP: u8 = 10;
const POWER_OFF_CODE: i32 = 70;
const RESTART_CODE: i32 = 71;
const SECONDS_PER_MINUTE: u32 = 60;
const STARTUP_SOUND: &str = "/usr/share/nook/sounds/startup.wav";

#[derive(Default)]
struct Modifiers {
    ctrl: bool,
    alt: bool,
}

impl Modifiers {
    fn leave_requested(&mut self, code: u16, pressed: bool) -> bool {
        match code {
            LEFT_CTRL | RIGHT_CTRL => self.ctrl = pressed,
            LEFT_ALT | RIGHT_ALT => self.alt = pressed,
            BACKSPACE => return pressed && self.ctrl && self.alt,
            _ => {}
        }
        false
    }
}

fn date_text(days: i64) -> String {
    const DAYS_PER_ERA: i64 = 146_097;
    const DAYS_FROM_MARCH_0000: i64 = 719_468;
    let of_era = (days + DAYS_FROM_MARCH_0000).rem_euclid(DAYS_PER_ERA);
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / (DAYS_PER_ERA - 1)) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let from_march = (5 * of_year + 2) / 153;
    let day = of_year - (153 * from_march + 2) / 5 + 1;
    let month = (from_march + 2) % 12;
    let weekday = days.rem_euclid(WEEKDAYS.len() as i64);
    alloc::format!("{} {day} {}", WEEKDAYS[weekday as usize], MONTHS[month as usize])
}

#[derive(Default)]
struct Clock {
    shown: Option<i64>,
}

impl Clock {
    fn minute() -> Option<i64> {
        let realtime_at_zero = time::realtime_at_zero().filter(|&zero| zero != UNSET_CLOCK)?;
        let now = realtime_at_zero.saturating_add(hxrt::time::monotonic_ns() as i64);
        let zone = config_value(ZONE_KEY).as_deref().and_then(Zone::named);
        let ahead = zone.unwrap_or(DEFAULT_ZONE).offset(now.div_euclid(NS_PER_SECOND));
        Some((now + ahead * NS_PER_SECOND).div_euclid(NS_PER_MINUTE))
    }

    fn changed(&mut self) -> Option<(String, String)> {
        let minute = Self::minute()?;
        if self.shown == Some(minute) {
            return None;
        }
        self.shown = Some(minute);
        let days = minute.div_euclid(MINUTES_PER_DAY);
        let minute = minute.rem_euclid(MINUTES_PER_DAY);
        let (hour, minute) = (minute / 60, minute % 60);
        let time = match config_value("clock").as_deref() {
            Some("12h") => {
                let suffix = if hour < 12 { "AM" } else { "PM" };
                alloc::format!("{}:{minute:02} {suffix}", (hour + 11) % 12 + 1)
            }
            _ => alloc::format!("{hour:02}:{minute:02}"),
        };
        Some((time, date_text(days)))
    }
}

struct Panel<'c> {
    window: AppWindow<'c>,
    start: NodeId,
    clock: NodeId,
    tasks: Taskbar,
    desktops: DesktopSwitch<'c>,
    layouts: LayoutButton,
    tray: Tray,
    top: i32,
}

fn panel(connection: &Connection, width: u32, height: u32) -> Result<Panel<'_>, WindowError> {
    let area = Rect::new(0, (height - PANEL_HEIGHT) as i32, width, PANEL_HEIGHT);
    let mut window = AppWindow::fixed(connection, Spec::new("panel").row(), area, 0)?;
    let ui = window.ui();
    let start = ui.add(
        ROOT,
        Spec::button("Applications").class("start").icon(&icons::APPLICATIONS),
    );
    let mut tasks = Taskbar::new(ui, ROOT);
    ui.add(ROOT, Spec::new("box").grow(1));
    let mut layouts = LayoutButton::new(ui, ROOT);
    let mut desktops = DesktopSwitch::new(connection, ui, ROOT)?;
    let tray = Tray::new(ui, ROOT);
    let clock = ui.add(ROOT, Spec::label("").class("clock"));
    window.set_layer(LAYER_PANEL)?;
    window.window().reserve(0, PANEL_HEIGHT)?;
    window.window().manage()?;
    desktops.configure(connection);
    desktops.show(connection, window.ui())?;
    layouts.configure(connection);
    layouts.show(connection, window.ui());
    window.show()?;
    tasks.refresh(connection, window.ui(), desktops.current())?;
    Ok(Panel {
        window,
        start,
        clock,
        tasks,
        desktops,
        layouts,
        tray,
        top: area.y,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Stay,
    Leave,
    PowerOff,
    Restart,
}

struct Shell<'c> {
    connection: &'c Connection,
    desktop: Desktop<'c>,
    context: ContextMenu<'c>,
    config: String,
    ticked: Option<u64>,
    panel: Panel<'c>,
    menu: Menu<'c>,
    popover: Popover<'c>,
    switcher: Switcher<'c>,
    gauge: Gauge<'c>,
    launcher: Launcher,
    clock: Clock,
    modifiers: Modifiers,
    start_reopens: bool,
}

impl Shell<'_> {
    fn set_menu(&mut self, open: bool) -> Result<(), WindowError> {
        if self.menu.open == open {
            return Ok(());
        }
        if open {
            self.context.hide()?;
            self.popover.hide()?;
        }
        self.panel.window.ui().set_checked(self.panel.start, open);
        match open {
            true => self.menu.show(),
            false => self.menu.hide(),
        }
    }

    fn request(&mut self, request: Request) {
        let started = match request {
            Request::Launch(entry) => self.launcher.start(&entry),
            Request::Run(command, directory) => self.launcher.run(&command, directory.as_deref()),
        };
        if let Err(e) = started {
            println!("nook: cannot start: {e}");
        }
    }

    fn on_desktop(&mut self, event: Event) -> Result<(), WindowError> {
        match self.desktop.handle(event) {
            Some(Outcome::Request(request)) => self.request(request),
            Some(Outcome::Menu(entries, x, y)) => {
                self.set_menu(false)?;
                self.context.show(x, y, &entries)?;
                println!("nook: context menu at {x},{y}");
            }
            Some(Outcome::Command(command)) => {
                if let Some(request) = self.desktop.perform(command) {
                    self.request(request);
                }
            }
            None => {}
        }
        Ok(())
    }

    fn on_context(&mut self, event: Event) -> Result<(), WindowError> {
        let command = self.context.handle(event)?;
        if let Some(Command::Layout(layout)) = command
            && let Err(e) = self.connection.choose_layout(layout.number())
        {
            println!("nook: cannot choose the layout: {e:?}");
        }
        if let Some(command) = command
            && let Some(request) = self.desktop.perform(command)
        {
            self.request(request);
        }
        Ok(())
    }

    fn reconfigure(&mut self) {
        let config = read_config();
        if config == self.config {
            return;
        }
        self.config = config;
        self.desktop.reconfigure();
        self.panel.layouts.configure(self.connection);
        self.panel.tray.configure(self.panel.window.ui());
        self.apply_rest();
        self.panel.desktops.configure(self.connection);
        self.clock.shown = None;
        for window in [
            &mut self.panel.window,
            &mut self.panel.desktops.caption,
            &mut self.panel.desktops.tag,
            &mut self.panel.desktops.cross,
            &mut self.menu.window,
            &mut self.desktop.window,
            &mut self.popover.window,
            &mut self.switcher.window,
            &mut self.gauge.window,
            self.context.window(),
        ] {
            window.refresh_theme();
        }
    }

    fn apply_rest(&self) {
        let minutes = config_value(REST_KEY).and_then(|minutes| minutes.parse::<u32>().ok());
        let seconds = minutes.unwrap_or(0).saturating_mul(SECONDS_PER_MINUTE);
        if let Err(e) = self.connection.set_rest(seconds) {
            println!("nook: cannot set when the screen turns off: {e:?}");
        }
    }

    fn on_special_key(&mut self, code: u16) -> Result<Action, WindowError> {
        let volume = match code {
            MUTE => Volume::Mute,
            VOLUME_DOWN => Volume::Down,
            VOLUME_UP => Volume::Up,
            BRIGHTNESS_DOWN | BRIGHTNESS_UP => return self.step_brightness(code == BRIGHTNESS_UP),
            POWER => return Ok(self.on_power_button()),
            LOGO => {
                let open = !self.menu.open;
                self.set_menu(open)?;
                return Ok(Action::Stay);
            }
            _ => return Ok(Action::Stay),
        };
        let Some(output) = self.panel.tray.change_volume(volume) else {
            return Ok(Action::Stay);
        };
        if self.panel.tray.refresh(self.panel.window.ui()) {
            self.popover.sync(&self.panel.tray);
        }
        let percent = if output.muted { 0 } else { u32::from(output.volume) };
        self.gauge.show(system::volume_icon(Some(&output)), percent)?;
        Ok(Action::Stay)
    }

    fn step_brightness(&mut self, is_up: bool) -> Result<Action, WindowError> {
        let Some(now) = self.connection.brightness() else {
            return Ok(Action::Stay);
        };
        let wanted = match is_up {
            true => now.saturating_add(BRIGHTNESS_STEP).min(100),
            false => now.saturating_sub(BRIGHTNESS_STEP),
        };
        self.connection.set_brightness(wanted)?;
        let shown = self.connection.brightness().unwrap_or(wanted);
        self.gauge.show(&icons::BRIGHTNESS, shown.into())?;
        Ok(Action::Stay)
    }

    fn on_power_button(&self) -> Action {
        let action = PowerButton::named(config_value(POWER_BUTTON_KEY).as_deref().unwrap_or_default());
        println!("nook: power button: {}", action.name());
        match action {
            PowerButton::PowerOff => Action::PowerOff,
            PowerButton::Leave => Action::Leave,
            PowerButton::Nothing => Action::Stay,
        }
    }

    fn toggle_popover(&mut self, id: NodeId) -> Result<(), WindowError> {
        let Some(indicator) = self.panel.tray.indicator(id) else {
            return Ok(());
        };
        self.set_menu(false)?;
        if self.popover.open == Some(indicator) || self.popover.just_dismissed(indicator) {
            return self.popover.hide();
        }
        let window = &self.panel.window;
        let anchor = window.on_screen(window.frame_of(self.panel.tray.button(indicator)));
        self.popover
            .show(indicator, anchor, &self.panel.tray, self.panel.top - TRAY_GAP)
    }

    fn on_popover(&mut self, event: Event) -> Result<(), WindowError> {
        match self.popover.handle(event, &mut self.panel.tray)? {
            Some(TrayOutcome::OpenSettings(command)) => self.request(Request::Run(command, None)),
            Some(TrayOutcome::Changed) if self.panel.tray.refresh(self.panel.window.ui()) => {
                self.popover.sync(&self.panel.tray);
            }
            _ => {}
        }
        Ok(())
    }

    fn open_layouts(&mut self) -> Result<(), WindowError> {
        self.set_menu(false)?;
        self.popover.hide()?;
        let window = &self.panel.window;
        let anchor = window.on_screen(window.frame_of(self.panel.layouts.node));
        let entries = self.panel.layouts.entries();
        self.context.show(anchor.x, self.panel.top - TRAY_GAP, &entries)?;
        println!("nook: layout menu open");
        Ok(())
    }

    fn on_menu(&mut self, response: Response) -> Result<Action, WindowError> {
        match self.menu.respond(response) {
            Some(Choice::Leave) => return Ok(Action::Leave),
            Some(Choice::Restart) => return Ok(Action::Restart),
            Some(Choice::PowerOff) => return Ok(Action::PowerOff),
            Some(Choice::Launch(entry)) => {
                self.set_menu(false)?;
                if let Err(e) = self.launcher.start(&entry) {
                    println!("nook: cannot start {}: {e}", entry.name);
                }
            }
            Some(Choice::Dismiss) => self.set_menu(false)?,
            None => {}
        }
        Ok(Action::Stay)
    }

    fn dispatch(&mut self, event: Event, was_open: bool) -> Result<Action, WindowError> {
        if event.kind == KEY && self.modifiers.leave_requested(event.code, event.value != RELEASED) {
            return Ok(Action::Leave);
        }
        if event.surface == self.panel.window.window().id() {
            if matches!(event.kind, WINDOWS | DESKTOP) {
                let (panel, connection) = (&mut self.panel, self.connection);
                panel.desktops.show(connection, panel.window.ui())?;
                let desktop = panel.desktops.current();
                panel.tasks.refresh(connection, panel.window.ui(), desktop)?;
                return Ok(Action::Stay);
            }
            if event.kind == SWITCH {
                self.switcher.mark(self.connection, event.value)?;
                return Ok(Action::Stay);
            }
            if event.kind == SPECIAL_KEY {
                return self.on_special_key(event.code);
            }
            if event.kind == LAYOUT {
                self.panel.layouts.show(self.connection, self.panel.window.ui());
                return Ok(Action::Stay);
            }
            if event.kind == BUTTONS && event.value & LEFT_BUTTON != 0 {
                self.start_reopens = !was_open;
            }
            match self.panel.window.handle(event) {
                Some(Response::Clicked(id)) if id == self.panel.start => {
                    let open = self.start_reopens && !self.menu.open;
                    self.set_menu(open)?;
                }
                Some(Response::Clicked(id)) if self.panel.tasks.clicked(self.connection, id) => {
                    self.set_menu(false)?;
                }
                Some(Response::Clicked(id)) if self.panel.desktops.clicked(self.connection, id) => {
                    self.set_menu(false)?;
                }
                Some(Response::Clicked(id)) if id == self.panel.layouts.node => self.open_layouts()?,
                Some(Response::Clicked(id)) if self.panel.tray.indicator(id).is_some() => {
                    self.toggle_popover(id)?;
                }
                _ => {}
            }
        } else if event.surface == self.desktop.window.window().id() {
            self.on_desktop(event)?;
        } else if self.context.owns(&event) {
            self.on_context(event)?;
        } else if self.popover.window.owns(&event) {
            self.on_popover(event)?;
        } else if event.surface == self.menu.window.window().id() {
            if event.kind == FOCUS_OUT {
                self.set_menu(false)?;
            }
            if let Some(response) = self.menu.window.handle(event) {
                return self.on_menu(response);
            }
        }
        Ok(Action::Stay)
    }

    fn tick(&mut self) -> Action {
        self.launcher.reap();
        self.launcher.watch_wayland();
        let now = hxrt::time::monotonic_ns();
        if self.ticked.is_some_and(|at| now.saturating_sub(at) < TICK_NS) {
            return Action::Stay;
        }
        self.ticked = Some(now);
        self.reconfigure();
        self.desktop.refresh(false);
        if self.panel.tray.refresh(self.panel.window.ui()) {
            self.popover.sync(&self.panel.tray);
        }
        if let Some((time, date)) = self.clock.changed() {
            let ui = self.panel.window.ui();
            ui.set_text(self.panel.clock, &time);
            ui.set_tooltip(self.panel.clock, Some(&date));
        }
        match self.panel.tray.power_pressed() {
            true => self.on_power_button(),
            false => Action::Stay,
        }
    }

    fn pump(&mut self) -> Result<Action, WindowError> {
        let connection = self.connection;
        let was_open = self.menu.open;
        let action = self.tick();
        if action != Action::Stay {
            return Ok(action);
        }
        while let Some(event) = connection.event() {
            let action = self.dispatch(event, was_open)?;
            if action != Action::Stay {
                return Ok(action);
            }
        }
        self.gauge.tick()?;
        for window in [
            &mut self.panel.window,
            &mut self.menu.window,
            &mut self.desktop.window,
            &mut self.popover.window,
            &mut self.switcher.window,
            &mut self.gauge.window,
        ] {
            window.tick();
            window.redraw_if_dirty()?;
        }
        self.context.tick();
        if self.panel.tasks.report(&self.panel.window) {
            self.panel.desktops.report(&self.panel.window);
        }
        Ok(Action::Stay)
    }
}

fn play_startup_sound() {
    let Some(sound) = Sound::connect() else {
        println!("nook: no sound service for the startup sound");
        return;
    };
    let Some(bytes) = read_bytes(STARTUP_SOUND) else {
        println!("nook: no startup sound at {STARTUP_SOUND}");
        return;
    };
    match sound.play_wave(bytes) {
        Ok(()) => println!("nook: startup sound playing"),
        Err(e) => println!("nook: cannot play the startup sound: {e:?}"),
    }
}

fn start_ticker(connection: &Connection) {
    let Ok(waker) = connection.waker() else {
        return;
    };
    let ticking = hxrt::thread::spawn(move || {
        loop {
            if hxrt::time::sleep_ns(TICK_NS).is_err() {
                return;
            }
            waker.signal();
        }
    });
    if let Err(e) = ticking {
        println!("nook: clock will not tick: {e:?}");
    }
}

fn run() -> Result<Action, WindowError> {
    let connection = Connection::open()?;
    let screen = connection.screen()?;
    let mut launcher = Launcher::new();
    launcher.listen_for_wayland(connection.waker_for(launch::WAYLAND_WAKER_BIT)?);
    let desktop = Desktop::new(&connection, screen.width, screen.height, PANEL_HEIGHT, launcher.home())?;
    let usable = Rect::new(0, 0, screen.width, screen.height - PANEL_HEIGHT);
    let mut shell = Shell {
        connection: &connection,
        desktop,
        context: ContextMenu::new(&connection, usable)?,
        config: read_config(),
        ticked: None,
        panel: panel(&connection, screen.width, screen.height)?,
        menu: Menu::new(&connection, screen.height, PANEL_HEIGHT, MENU_GAP, SHADOW_MARGIN)?,
        popover: Popover::new(&connection, SHADOW_MARGIN)?,
        switcher: Switcher::new(&connection, SHADOW_MARGIN)?,
        gauge: Gauge::new(&connection, usable, SHADOW_MARGIN)?,
        launcher,
        clock: Clock::default(),
        modifiers: Modifiers::default(),
        start_reopens: true,
    };
    shell.apply_rest();
    let _ = shell.tick();
    shell.panel.window.redraw()?;
    let start_frame = shell.panel.window.ui().frame(shell.panel.start);
    let start = shell.panel.window.on_screen(start_frame);
    let layout = shell.panel.window.frame_of(shell.panel.layouts.node);
    let layout = shell.panel.window.on_screen(layout);
    println!(
        "nook: tray Layout at {},{}",
        layout.x + layout.width as i32 / 2,
        layout.y + layout.height as i32 / 2
    );
    for indicator in [Indicator::Sound, Indicator::Network, Indicator::Battery] {
        let button = shell.panel.tray.button(indicator);
        let frame = shell.panel.window.frame_of(button);
        let at = shell.panel.window.on_screen(frame);
        println!(
            "nook: tray {indicator:?} at {},{}",
            at.x + at.width as i32 / 2,
            at.y + at.height as i32 / 2
        );
    }
    if let Some((x, y)) = shell.desktop.tile_centre("Terminal.desktop") {
        println!("nook: terminal icon at {x},{y}");
    }
    println!("nook: desktop at {}", shell.desktop.directory());
    println!(
        "nook: desktop ready on {}x{}, start at {},{}",
        screen.width,
        screen.height,
        start.x + start.width as i32 / 2,
        start.y + start.height as i32 / 2
    );
    play_startup_sound();
    start_ticker(&connection);
    loop {
        let action = shell.pump()?;
        if action != Action::Stay {
            println!("nook: leaving the session");
            return Ok(action);
        }
        shell.launcher.wayland_fired(connection.wait_for_badges());
    }
}

fn main() -> i32 {
    match run() {
        Ok(Action::PowerOff) => POWER_OFF_CODE,
        Ok(Action::Restart) => RESTART_CODE,
        Ok(_) => 0,
        Err(e) => {
            println!("nook: {e:?}");
            1
        }
    }
}
