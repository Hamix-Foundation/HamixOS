use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxproto::window::{DRAG_LEAVE, DRAG_OVER, ENTER, Event, LAYER_PANEL, LEAVE, MOTION, TOPLEVEL_MINIMIZED};
use hxrt::println;
use nook_ui::app::{AppWindow, applications, chosen_panel, is_lively, load_icon};
use nook_ui::desktop::Entry as Program;
use nook_ui::panel::{Item, Look, Panel as Items, Separator, Size};
use nook_ui::strip::{Strip, Tuck};
use nook_ui::{NodeId, ROOT, Spec, Ui, icons};

use crate::clock::Clock;
use crate::context::{Command, Entry, PanelCommand};
use crate::desktops::DesktopSwitch;
use crate::layouts::LayoutButton;
use crate::taskbar::{Taskbar, icon_name};
use crate::tray::{Indicator, Tray};

const DOTS: usize = 3;
const WHOLE: u32 = 1000;

pub struct Panel<'c> {
    pub window: AppWindow<'c>,
    pub items: Items,
    pub strip: Strip,
    pub start: NodeId,
    pub show_desktop: NodeId,
    pub session: NodeId,
    pub clock: Clock,
    pub tasks: Taskbar,
    pub desktops: DesktopSwitch<'c>,
    pub layouts: LayoutButton,
    pub tray: Tray,
    time: NodeId,
    nodes: Vec<NodeId>,
    programs: Vec<(usize, Program)>,
    hidden: Vec<u32>,
    is_fresh: bool,
    is_visited: bool,
    tuck: Tuck,
    wakes_at: u64,
}

fn line_of(is_side: bool) -> Spec {
    let line = Spec::new("box");
    if is_side { line } else { line.row() }
}

fn add_separator(ui: &mut Ui, separator: Separator, is_side: bool) -> NodeId {
    let grow = u32::from(separator.stretches);
    let narrow = line_of(is_side).class("divider");
    let whole = ui.add(
        ROOT,
        match (separator.look, separator.stretches) {
            (Look::Space, true) => return ui.add(ROOT, Spec::new("box").grow(grow)),
            (_, true) => line_of(is_side).grow(grow),
            (Look::Space, false) => narrow.class("space"),
            _ => narrow,
        },
    );
    ui.add(whole, Spec::new("box").grow(1));
    match separator.look {
        Look::Space => {}
        Look::Line => {
            ui.add(whole, Spec::new("box").class("line"));
        }
        Look::Dots => {
            let dots = ui.add(whole, line_of(!is_side).class("dots"));
            ui.add(dots, Spec::new("box").grow(1));
            for _ in 0..DOTS {
                ui.add(dots, Spec::new("box").class("dot"));
            }
            ui.add(dots, Spec::new("box").grow(1));
        }
    }
    ui.add(whole, Spec::new("box").grow(1));
    whole
}

fn keep_room(window: &AppWindow, strip: Strip) -> Result<(), WindowError> {
    let kept = strip.reserved();
    window.window().reserve(kept.top, kept.bottom)?;
    window.window().reserve_sides(kept.left, kept.right)
}

impl<'c> Panel<'c> {
    pub fn new(connection: &'c Connection, strip: Strip) -> Result<Self, WindowError> {
        let mut window = AppWindow::fixed(connection, Spec::new("panel").row(), strip.area(), 0)?;
        window.set_layer(LAYER_PANEL)?;
        keep_room(&window, strip)?;
        window.window().manage()?;
        let mut panel = Self {
            window,
            items: chosen_panel(),
            strip,
            start: NodeId::NONE,
            show_desktop: NodeId::NONE,
            session: NodeId::NONE,
            clock: Clock::default(),
            tasks: Taskbar::new(),
            desktops: DesktopSwitch::new(connection)?,
            layouts: LayoutButton::new(),
            tray: Tray::new(),
            time: NodeId::NONE,
            nodes: Vec::new(),
            programs: Vec::new(),
            hidden: Vec::new(),
            is_fresh: false,
            is_visited: false,
            tuck: Tuck::default(),
            wakes_at: 0,
        };
        panel.desktops.configure(connection);
        panel.layouts.configure(connection);
        panel.assemble(connection)?;
        panel.window.show()?;
        Ok(panel)
    }

    pub fn settle(&mut self, connection: &'c Connection, strip: Strip) -> Result<(), WindowError> {
        let has_turned = strip.is_side() != self.strip.is_side();
        self.strip = strip;
        self.tuck = Tuck::default();
        self.window.reshape(strip.area())?;
        keep_room(&self.window, strip)?;
        match has_turned {
            true => self.assemble(connection)?,
            false => self.show_size(),
        }
        self.is_fresh = true;
        Ok(())
    }

    fn show_size(&mut self) {
        let strip = self.strip;
        let ui = self.window.ui();
        ui.set_class(ROOT, "large", strip.thickness() == Size::Large.thickness());
        ui.set_class(ROOT, "side", strip.is_side());
        ui.set_row(ROOT, !strip.is_side());
    }

    pub fn notice(&mut self, event: &Event) {
        match event.kind {
            ENTER | MOTION | DRAG_OVER => self.is_visited = true,
            LEAVE | DRAG_LEAVE => self.is_visited = false,
            _ => {}
        }
    }

    pub fn hide_or_show(&mut self, is_needed: bool) -> Result<(), WindowError> {
        let is_wanted = is_needed || self.is_visited || !self.strip.hides() || self.window.ui().is_carrying();
        let before = self.tuck.shown();
        let now = hxrt::time::monotonic_ns();
        if let Some(wait) = self.tuck.step(now, is_wanted, is_lively()) {
            let at = now + wait;
            if !(now..=at).contains(&self.wakes_at) {
                self.window.wake_after(wait);
                self.wakes_at = at;
            }
        }
        let after = self.tuck.shown();
        if after != before {
            let at = self.strip.shown(after);
            self.window.move_to(at.x, at.y)?;
            match after {
                0 => println!("nook: taskbar hidden"),
                WHOLE => println!("nook: taskbar shown"),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn assemble(&mut self, connection: &'c Connection) -> Result<(), WindowError> {
        let is_side = self.strip.is_side();
        let ui = self.window.ui();
        ui.remove_children(ROOT);
        self.desktops.forget();
        self.nodes.clear();
        self.programs.clear();
        let has_programs = self.items.items().iter().any(|item| matches!(item, Item::Program(_)));
        let installed = if has_programs { applications() } else { Vec::new() };
        for (index, item) in self.items.items().iter().enumerate() {
            let node = match item {
                Item::Applications { has_name } => {
                    let has_name = *has_name && !is_side;
                    let name = if has_name { "Applications" } else { "" };
                    let spec = Spec::button(name).class("start").icon(&icons::APPLICATIONS);
                    self.start = ui.add(ROOT, spec);
                    if !has_name {
                        ui.set_tooltip(self.start, Some("Applications"));
                    }
                    self.start
                }
                Item::Program(id) => match installed.iter().find(|known| item.is_program(&known.id)) {
                    Some(program) => {
                        self.programs.push((index, program.clone()));
                        let spec = Spec::button("").class("program").tooltip(&program.name).draggable();
                        ui.add(ROOT, spec.icon(&load_icon(program.icon.as_deref())))
                    }
                    None => {
                        println!("nook: {id} on the taskbar is not installed");
                        NodeId::NONE
                    }
                },
                Item::Windows { have_titles } => self.tasks.place(ui, line_of(is_side), *have_titles && !is_side),
                Item::Separator(separator) => add_separator(ui, *separator, is_side),
                Item::Overview => self.desktops.place_overview(ui, ROOT),
                Item::Pager => self.desktops.place_pager(ui, line_of(is_side)),
                Item::ShowDesktop => {
                    let spec = Spec::button("").class("tray").icon(&icons::DESKTOP);
                    self.show_desktop = ui.add(ROOT, spec.tooltip("Show the desktop"));
                    self.show_desktop
                }
                Item::Layout => self.layouts.place(ui, ROOT),
                Item::Network => self.tray.place(ui, ROOT, Indicator::Network),
                Item::Sound => self.tray.place(ui, ROOT, Indicator::Sound),
                Item::Battery => self.tray.place(ui, ROOT, Indicator::Battery),
                Item::Clock { .. } => {
                    let time = Spec::label("").class("clock");
                    self.time = ui.add(ROOT, if is_side { time.wrap() } else { time });
                    self.time
                }
                Item::Session => {
                    let spec = Spec::button("").class("tray").icon(&icons::SHUT_DOWN);
                    self.session = ui.add(ROOT, spec.tooltip("Log out, restart or shut down"));
                    self.session
                }
            };
            ui.accept_drops(node);
            self.nodes.push(node);
        }
        self.show_size();
        self.tray.show_state(self.window.ui());
        self.layouts.show(connection, self.window.ui());
        self.desktops.show(connection, self.window.ui())?;
        self.tasks
            .refresh(connection, self.window.ui(), self.desktops.current())?;
        self.clock.forget();
        self.show_time();
        self.is_fresh = true;
        println!("nook: taskbar has {} items", self.nodes.len());
        Ok(())
    }

    pub fn show_time(&mut self) {
        let Some((time, date)) = self.clock.changed() else {
            return;
        };
        let is_dated = Item::Clock { has_date: true };
        let text = match self.items.items().contains(&is_dated) {
            _ if self.strip.is_side() => time.replace([':', ' '], "\n"),
            true => alloc::format!("{date}  {time}"),
            false => time,
        };
        let ui = self.window.ui();
        ui.set_text(self.time, &text);
        ui.set_tooltip(self.time, Some(&date));
    }

    fn item_at(&mut self, x: i32, y: i32) -> Option<usize> {
        let ui = self.window.ui();
        let hit = ui.node_at(x, y)?;
        let nodes = self.nodes.iter();
        nodes
            .enumerate()
            .find(|&(_, &node)| ui.contains(node, hit))
            .map(|(i, _)| i)
    }

    pub fn place_at(&self, x: i32, y: i32) -> usize {
        let is_side = self.strip.is_side();
        let is_before = |&&node: &&NodeId| {
            let frame = self.window.frame_of(node);
            match is_side {
                true => frame.y + frame.height as i32 / 2 < y,
                false => frame.x + frame.width as i32 / 2 < x,
            }
        };
        let last = self.nodes.iter().rposition(|node| is_before(&node));
        last.map_or(0, |index| index + 1)
    }

    pub fn program(&self, item: usize) -> Option<&Program> {
        self.programs
            .iter()
            .find(|(own, _)| *own == item)
            .map(|(_, program)| program)
    }

    pub fn program_at(&self, id: NodeId) -> Option<&Program> {
        self.program(self.nodes.iter().position(|&node| node == id)?)
    }

    pub fn program_of_window(&mut self, connection: &Connection, x: i32, y: i32) -> Option<Program> {
        let ui = self.window.ui();
        let button = ui.node_at(x, y).and_then(|hit| ui.interactive(hit))?;
        let identity = connection.identity(self.tasks.window_of(button)?).ok()?;
        let wanted = Item::program(icon_name(&identity).filter(|name| !name.is_empty())?);
        let is_wanted = |known: &Program| {
            wanted.is_program(&known.id) || known.icon.as_deref().is_some_and(|icon| wanted.is_program(icon))
        };
        applications().into_iter().find(is_wanted)
    }

    pub fn carry(&mut self, source: NodeId, target: NodeId) -> bool {
        let index = |id: NodeId| self.nodes.iter().position(|&node| node == id);
        match (index(source), index(target)) {
            (Some(from), Some(to)) => self.items.carry(from, to),
            _ => false,
        }
    }

    fn name_of(&self, index: usize) -> Cow<'static, str> {
        match (self.program(index), self.items.items().get(index)) {
            (Some(program), _) => Cow::Owned(program.name.clone()),
            (None, item) => item.map_or(Cow::Borrowed(""), Item::name),
        }
    }

    pub fn places(&self) -> Vec<Entry> {
        let place = |label: String, index: usize| Entry::Place {
            label,
            command: Command::Panel(PanelCommand::Pin(index)),
        };
        let after = (0..self.nodes.len()).map(|index| {
            let name = self.name_of(index);
            place(alloc::format!("After {name}"), index + 1)
        });
        [place(String::from("At the Beginning"), 0)]
            .into_iter()
            .chain(after)
            .collect()
    }

    pub fn menu_at(&mut self, x: i32, y: i32) -> Vec<Entry> {
        let found = self.item_at(x, y);
        let mut entries = Vec::new();
        let action = |label, icon, command| Entry::action(label, icon, Command::Panel(command));
        if let Some((index, item)) = found.and_then(|index| Some((index, self.items.items().get(index)?))) {
            if self.program(index).is_some() {
                entries.push(action("Open", &icons::OPEN, PanelCommand::Start(index)));
            }
            let choices = item.choices();
            if !choices.is_empty() {
                let chosen = item.choice();
                let choice = |(choice, label)| Entry::Choice {
                    label,
                    command: Command::Panel(PanelCommand::Choose { item: index, choice }),
                    is_chosen: choice == chosen,
                };
                entries.push(Entry::Branch {
                    label: alloc::format!("{} Style", item.name()).into(),
                    entries: choices.into_iter().enumerate().map(choice).collect(),
                });
            }
            let shift = |to| PanelCommand::Shift { from: index, to };
            let (sooner, later) = match self.strip.is_side() {
                true => (("Move Up", &icons::UP), ("Move Down", &icons::EXPAND)),
                false => (("Move Left", &icons::BACK), ("Move Right", &icons::FORWARD)),
            };
            if index > 0 {
                entries.push(action(sooner.0, sooner.1, shift(index - 1)));
            }
            if index + 1 < self.nodes.len() {
                entries.push(action(later.0, later.1, shift(index + 1)));
            }
            if self.nodes.len() > 1 {
                entries.push(action(
                    "Remove from Taskbar",
                    &icons::DELETE,
                    PanelCommand::Remove(index),
                ));
            }
            entries.push(Entry::Separator);
            entries.push(action(
                "Add Separator After",
                &icons::SEPARATOR,
                PanelCommand::Separate(index + 1),
            ));
        }
        entries.push(action("Add Items…", &icons::NEW, PanelCommand::AddItems));
        entries.push(action("Edit Taskbar…", &icons::PREFERENCES, PanelCommand::Edit));
        entries
    }

    pub fn session_entries() -> [Entry; 3] {
        let action = |label, icon, command| Entry::action(label, icon, Command::Panel(command));
        [
            action("Log Out", &icons::LEAVE, PanelCommand::Leave),
            action("Restart", &icons::REFRESH, PanelCommand::Restart),
            action("Shut Down", &icons::SHUT_DOWN, PanelCommand::PowerOff),
        ]
    }

    pub fn toggle_desktop(&mut self, connection: &Connection) -> Result<(), WindowError> {
        let here = self.desktops.current();
        let windows = connection.toplevels()?;
        let on_desktop = windows.iter().filter(|window| window.desktop() == here);
        let (away, mut shown): (Vec<u32>, Vec<u32>) = (
            on_desktop
                .clone()
                .filter(|window| window.state & TOPLEVEL_MINIMIZED != 0)
                .map(|window| window.surface)
                .collect(),
            on_desktop
                .filter(|window| window.state & TOPLEVEL_MINIMIZED == 0)
                .map(|window| window.surface)
                .collect(),
        );
        if shown.is_empty() {
            for surface in core::mem::take(&mut self.hidden) {
                if away.contains(&surface) {
                    connection.activate(surface)?;
                }
            }
            println!("nook: windows are back");
            return Ok(());
        }
        let recent = connection.candidates()?;
        shown.sort_by_key(|surface| core::cmp::Reverse(recent.iter().position(|own| own == surface)));
        for &surface in &shown {
            connection.minimize(surface)?;
        }
        self.hidden = shown;
        println!("nook: the desktop is shown");
        Ok(())
    }

    fn report_spot(&self, name: &str, node: NodeId) {
        let at = self.window.on_screen(self.window.frame_of(node));
        if !at.is_empty() {
            let (x, y) = (at.x + at.width as i32 / 2, at.y + at.height as i32 / 2);
            println!("nook: {name} at {x},{y}");
        }
    }

    pub fn report(&mut self) {
        if core::mem::take(&mut self.is_fresh) {
            self.report_spot("tray Layout", self.layouts.node);
            for indicator in [Indicator::Sound, Indicator::Network, Indicator::Battery] {
                self.report_spot(&alloc::format!("tray {indicator:?}"), self.tray.button(indicator));
            }
            for (index, &node) in self.nodes.iter().enumerate() {
                self.report_spot(&alloc::format!("taskbar item {}", self.name_of(index)), node);
            }
        }
        if self.tasks.report(&self.window) {
            self.desktops.report(&self.window);
        }
    }
}
