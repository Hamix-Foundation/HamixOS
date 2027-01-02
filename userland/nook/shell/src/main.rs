#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxdraw::Rect;
use hxproto::input::{BRIGHTNESS_DOWN, BRIGHTNESS_UP, LOGO, MUTE, POWER, VOLUME_DOWN, VOLUME_UP};
use hxproto::window::{BUTTONS, DESKTOP, Event, FOCUS_OUT, KEY, LAYOUT, SCREEN, SPECIAL_KEY, SWITCH, Size, WINDOWS};
use hxrt::println;
use nook_ui::app::{
    applications, chosen_panel, chosen_resolution, chosen_strip, config_value, read_bytes, read_config, save_panel,
};
use nook_ui::desktop::Entry as Program;
use nook_ui::panel::{Item, Look, Separator};
use nook_ui::resolution::Resolution;
use nook_ui::strip::Strip;
use nook_ui::system::{self, POWER_BUTTON_KEY, PowerButton, REST_KEY, Sound};
use nook_ui::{NodeId, Response, icons};

use crate::context::{Command, ContextMenu, Entry, PanelCommand};
use crate::desktop::{Desktop, Outcome, Request};
use crate::gauge::Gauge;
use crate::launch::Launcher;
use crate::menu::{Choice, Menu};
use crate::panel::Panel;
use crate::switcher::Switcher;
use crate::tray::{Outcome as TrayOutcome, Popover, Volume};

mod clock;
mod context;
mod desktop;
mod desktops;
mod gauge;
mod launch;
mod layouts;
mod menu;
mod panel;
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
const MENU_GAP: i32 = 8;
const TRAY_GAP: i32 = 4;
const SHADOW_MARGIN: u32 = 16;
const TICK_NS: u64 = 1_000_000_000;
const BRIGHTNESS_STEP: u8 = 10;
const POWER_OFF_CODE: i32 = 70;
const RESTART_CODE: i32 = 71;
const SECONDS_PER_MINUTE: u32 = 60;
const SETTINGS: &str = "/bin/nook-settings";
const EDIT_PAGE: &str = "panel";
const ADD_PAGE: &str = "panel-items";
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
    is_unsettled: bool,
    panel: Panel<'c>,
    menu: Menu<'c>,
    popover: Popover<'c>,
    switcher: Switcher<'c>,
    gauge: Gauge<'c>,
    launcher: Launcher,
    resolution: Option<Resolution>,
    offered: Option<Program>,
    menu_waits: bool,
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
        match self.desktop.handle(self.connection, event) {
            Some(Outcome::Request(request)) => self.request(request),
            Some(Outcome::Menu(mut entries, program, x, y)) => {
                self.set_menu(false)?;
                if let Some(program) = program.and_then(|program| self.installed(&program)) {
                    let pinning = self.pinning(&program);
                    entries.insert(1, pinning);
                    self.offered = Some(program);
                }
                self.context.show(x, y, &entries)?;
                println!("nook: context menu at {x},{y}");
            }
            Some(Outcome::Command(command)) => {
                for request in self.desktop.perform(command) {
                    self.request(request);
                }
            }
            Some(Outcome::Dropped(program, x, y)) if self.panel.strip.area().contains(x, y) => {
                if let Some(program) = self.installed(&program) {
                    let place = self.panel.place_at(x, y);
                    self.pin(&program, place)?;
                }
            }
            Some(Outcome::Dropped(..)) | None => {}
        }
        Ok(())
    }

    fn installed(&self, program: &Program) -> Option<Program> {
        applications().into_iter().find(|known| known.exec == program.exec)
    }

    fn pinning(&self, program: &Program) -> Entry {
        let pinned = self
            .panel
            .items
            .items()
            .iter()
            .position(|item| item.is_program(&program.id));
        match pinned {
            Some(index) => Entry::action(
                "Remove from Taskbar",
                &icons::PIN,
                Command::Panel(PanelCommand::Remove(index)),
            ),
            None => Entry::Branch {
                label: "Add to Taskbar".into(),
                entries: self.panel.places(),
            },
        }
    }

    fn pin(&mut self, program: &Program, place: usize) -> Result<(), WindowError> {
        if self.panel.items.insert(place, Item::program(&program.id)) {
            println!("nook: pinned {} at {place}", program.id);
            return self.keep_panel();
        }
        Ok(())
    }

    fn keep_panel(&mut self) -> Result<(), WindowError> {
        if let Err(e) = save_panel(&self.panel.items) {
            println!("nook: cannot save the taskbar: {e:?}");
        }
        self.popover.hide()?;
        self.panel.assemble(self.connection)
    }

    fn show_by_panel(&mut self, anchor: Rect, entries: &[Entry]) -> Result<(), WindowError> {
        let (x, y) = self.panel.strip.menu_point((anchor.x, anchor.y), TRAY_GAP);
        self.context.show(x, y, entries)
    }

    fn open_panel_menu(&mut self, x: i32, y: i32) -> Result<(), WindowError> {
        self.set_menu(false)?;
        self.popover.hide()?;
        let at = self.panel.window.on_screen(Rect::new(x, y, 0, 0));
        let mut entries = self.panel.menu_at(x, y);
        let program = self.panel.program_of_window(self.connection, x, y);
        if let Some(program) = program.filter(|own| !self.panel.items.holds(&Item::program(&own.id))) {
            entries.insert(0, self.pinning(&program));
            entries.insert(1, Entry::Separator);
            self.offered = Some(program);
        }
        self.show_by_panel(at, &entries)?;
        println!("nook: taskbar menu open");
        Ok(())
    }

    fn on_panel_command(&mut self, command: PanelCommand) -> Result<Action, WindowError> {
        let has_changed = match command {
            PanelCommand::Launch => {
                if let Some(program) = self.offered.take() {
                    self.request(Request::Launch(program));
                }
                false
            }
            PanelCommand::Start(item) => {
                if let Some(program) = self.panel.program(item).cloned() {
                    self.request(Request::Launch(program));
                }
                false
            }
            PanelCommand::Pin(place) => {
                if let Some(program) = self.offered.take() {
                    self.pin(&program, place)?;
                }
                false
            }
            PanelCommand::PutOnDesktop => {
                if let Some(program) = self.offered.take() {
                    self.desktop.receive(&program);
                }
                false
            }
            PanelCommand::Shift { from, to } => self.panel.items.carry(from, to),
            PanelCommand::Choose { item, choice } => self.panel.items.choose(item, choice),
            PanelCommand::Remove(item) => self.panel.items.remove(item),
            PanelCommand::Separate(place) => {
                let line = Separator {
                    look: Look::Line,
                    stretches: false,
                };
                self.panel.items.insert(place, Item::Separator(line))
            }
            PanelCommand::AddItems | PanelCommand::Edit => {
                let page = match command {
                    PanelCommand::AddItems => ADD_PAGE,
                    _ => EDIT_PAGE,
                };
                let command = alloc::vec![String::from(SETTINGS), String::from(page)];
                self.request(Request::Run(command, None));
                false
            }
            PanelCommand::Leave => return Ok(Action::Leave),
            PanelCommand::Restart => return Ok(Action::Restart),
            PanelCommand::PowerOff => return Ok(Action::PowerOff),
        };
        if has_changed {
            self.keep_panel()?;
        }
        Ok(Action::Stay)
    }

    fn on_context(&mut self, event: Event) -> Result<Action, WindowError> {
        let command = self.context.handle(event)?;
        if !self.context.is_open() && core::mem::take(&mut self.menu_waits) {
            self.set_menu(false)?;
        }
        if let Some(Command::Panel(command)) = command {
            return self.on_panel_command(command);
        }
        if let Some(Command::Layout(layout)) = command
            && let Err(e) = self.connection.choose_layout(layout.number())
        {
            println!("nook: cannot choose the layout: {e:?}");
        }
        for request in command
            .into_iter()
            .flat_map(|command| self.desktop.perform(command))
            .collect::<Vec<_>>()
        {
            self.request(request);
        }
        Ok(Action::Stay)
    }

    fn settle(&mut self, strip: Strip) -> Result<(), WindowError> {
        self.popover.hide()?;
        self.panel.settle(self.connection, strip)?;
        self.menu.settle(strip)?;
        self.context.set_bounds(strip.clear());
        self.gauge.settle(strip.clear(), SHADOW_MARGIN)?;
        self.desktop.settle(strip.screen(), strip.usable())?;
        println!("nook: taskbar moved");
        Ok(())
    }

    fn follow_screen(&mut self) -> Result<(), WindowError> {
        let screen = self.connection.screen()?;
        let strip = chosen_strip((screen.width, screen.height));
        if strip == self.panel.strip && !self.is_unsettled {
            return Ok(());
        }
        self.set_menu(false)?;
        self.context.hide()?;
        let settled = self.panel.desktops.settle(screen).and_then(|()| self.settle(strip));
        self.is_unsettled = settled.is_err();
        match settled {
            Ok(()) => println!("nook: desktop is {}x{}", screen.width, screen.height),
            Err(e) => println!("nook: cannot fit {}x{} yet: {e:?}", screen.width, screen.height),
        }
        Ok(())
    }

    fn apply_resolution(&mut self) {
        let chosen = chosen_resolution();
        if chosen == self.resolution {
            return;
        }
        self.resolution = chosen;
        let offered = self.connection.resolutions().unwrap_or_default();
        let wanted = chosen.map_or_else(
            || offered.first().copied(),
            |size| {
                let size = Size {
                    width: size.width,
                    height: size.height,
                };
                offered.contains(&size).then_some(size)
            },
        );
        let Some(size) = wanted else {
            println!("nook: the screen does not offer the chosen resolution");
            return;
        };
        if let Err(e) = self.connection.set_resolution(size) {
            println!("nook: cannot set the resolution: {e:?}");
        }
    }

    fn reconfigure(&mut self) -> Result<(), WindowError> {
        let config = read_config();
        if config == self.config {
            return Ok(());
        }
        self.config = config;
        self.desktop.reconfigure();
        self.panel.layouts.configure(self.connection);
        self.panel.tray.configure(self.panel.window.ui());
        self.apply_rest();
        self.apply_resolution();
        self.panel.desktops.configure(self.connection);
        self.panel.clock.forget();
        self.follow_screen()?;
        let items = chosen_panel();
        if items != self.panel.items {
            self.panel.items = items;
            self.popover.hide()?;
            self.panel.assemble(self.connection)?;
        }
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
        self.desktop.ghost().refresh_theme();
        Ok(())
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
        self.popover.show(indicator, anchor, &self.panel.tray, self.panel.strip)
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
        self.show_by_panel(anchor, &entries)?;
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
            Some(Choice::Offer(program, x, y)) => self.offer(program, x, y)?,
            Some(Choice::Dismiss) => self.set_menu(false)?,
            None => {}
        }
        Ok(Action::Stay)
    }

    fn offer(&mut self, program: Program, x: i32, y: i32) -> Result<(), WindowError> {
        let entries = [
            Entry::action("Open", &icons::OPEN, Command::Panel(PanelCommand::Launch)),
            Entry::Separator,
            self.pinning(&program),
            Entry::action(
                "Add to Desktop",
                &icons::DESKTOP,
                Command::Panel(PanelCommand::PutOnDesktop),
            ),
        ];
        let name = program.name.clone();
        self.offered = Some(program);
        self.menu_waits = true;
        self.context.show(x, y, &entries)?;
        println!("nook: program menu of {name} at {x},{y}");
        Ok(())
    }

    fn on_panel_click(&mut self, id: NodeId) -> Result<(), WindowError> {
        if id == self.panel.start {
            let open = self.start_reopens && !self.menu.open;
            return self.set_menu(open);
        }
        if id == self.panel.layouts.node {
            return self.open_layouts();
        }
        if self.panel.tray.indicator(id).is_some() {
            return self.toggle_popover(id);
        }
        self.set_menu(false)?;
        if id == self.panel.session {
            let anchor = self.panel.window.on_screen(self.panel.window.frame_of(id));
            let entries = Panel::session_entries();
            return self.show_by_panel(anchor, &entries);
        }
        if id == self.panel.show_desktop {
            return self.panel.toggle_desktop(self.connection);
        }
        if let Some(program) = self.panel.program_at(id).cloned() {
            self.request(Request::Launch(program));
            return Ok(());
        }
        let _ = self.panel.tasks.clicked(self.connection, id) || self.panel.desktops.clicked(self.connection, id);
        Ok(())
    }

    fn dispatch(&mut self, event: Event, was_open: bool) -> Result<Action, WindowError> {
        if event.kind == KEY && self.modifiers.leave_requested(event.code, event.value != RELEASED) {
            return Ok(Action::Leave);
        }
        if event.surface == self.panel.window.window().id() {
            self.panel.notice(&event);
            if matches!(event.kind, WINDOWS | DESKTOP) {
                let (panel, connection) = (&mut self.panel, self.connection);
                panel.desktops.show(connection, panel.window.ui())?;
                let desktop = panel.desktops.current();
                panel.tasks.refresh(connection, panel.window.ui(), desktop)?;
                return Ok(Action::Stay);
            }
            if event.kind == SCREEN {
                self.follow_screen()?;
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
                Some(Response::Clicked(id)) => self.on_panel_click(id)?,
                Some(Response::Secondary(_, x, y)) => self.open_panel_menu(x, y)?,
                Some(Response::Dropped(source, target)) if self.panel.carry(source, target) => self.keep_panel()?,
                _ => {}
            }
        } else if event.surface == self.desktop.window.window().id() {
            self.on_desktop(event)?;
        } else if self.context.owns(&event) {
            return self.on_context(event);
        } else if self.popover.window.owns(&event) {
            self.on_popover(event)?;
        } else if event.surface == self.menu.window.window().id() {
            if event.kind == FOCUS_OUT && !self.menu_waits {
                self.set_menu(false)?;
            }
            if let Some(response) = self.menu.window.handle(event) {
                return self.on_menu(response);
            }
        }
        Ok(Action::Stay)
    }

    fn tick(&mut self) -> Result<Action, WindowError> {
        self.launcher.reap();
        self.launcher.watch_wayland();
        let now = hxrt::time::monotonic_ns();
        if self.ticked.is_some_and(|at| now.saturating_sub(at) < TICK_NS) {
            return Ok(Action::Stay);
        }
        self.ticked = Some(now);
        self.reconfigure()?;
        if self.is_unsettled {
            self.follow_screen()?;
        }
        self.desktop.refresh(false);
        if self.panel.tray.refresh(self.panel.window.ui()) {
            self.popover.sync(&self.panel.tray);
        }
        self.panel.show_time();
        Ok(match self.panel.tray.power_pressed() {
            true => self.on_power_button(),
            false => Action::Stay,
        })
    }

    fn pump(&mut self) -> Result<Action, WindowError> {
        let connection = self.connection;
        let was_open = self.menu.open;
        let action = self.tick()?;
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
        let is_needed = self.menu.open || self.popover.open.is_some() || self.context.is_open();
        self.panel.hide_or_show(is_needed)?;
        self.panel.report();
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
    let size = (screen.width, screen.height);
    let strip = chosen_strip(size);
    let clear = strip.clear();
    let desktop = Desktop::new(&connection, size, strip.usable(), launcher.home())?;
    let mut shell = Shell {
        connection: &connection,
        desktop,
        context: ContextMenu::new(&connection, clear)?,
        config: read_config(),
        ticked: None,
        is_unsettled: false,
        panel: Panel::new(&connection, strip)?,
        menu: Menu::new(&connection, strip, MENU_GAP, SHADOW_MARGIN)?,
        popover: Popover::new(&connection, SHADOW_MARGIN)?,
        switcher: Switcher::new(&connection, SHADOW_MARGIN)?,
        gauge: Gauge::new(&connection, clear, SHADOW_MARGIN)?,
        launcher,
        resolution: None,
        offered: None,
        menu_waits: false,
        modifiers: Modifiers::default(),
        start_reopens: true,
    };
    shell.apply_rest();
    shell.apply_resolution();
    shell.follow_screen()?;
    let _ = shell.tick()?;
    shell.panel.window.redraw()?;
    let start_frame = shell.panel.window.ui().frame(shell.panel.start);
    let start = shell.panel.window.on_screen(start_frame);
    shell.panel.report();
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
