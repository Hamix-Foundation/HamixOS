use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxproto::window::{TOPLEVEL_FOCUSED, TOPLEVEL_MINIMIZED, Toplevel};
use hxrt::println;
use nook_ui::app::{AppWindow, load_icon};
use nook_ui::{NodeId, Spec, Ui};

#[derive(Clone, PartialEq, Eq)]
struct Task {
    surface: u32,
    title: String,
    state: u8,
}

impl Task {
    fn from_toplevel(t: &Toplevel) -> Self {
        Self {
            surface: t.surface,
            title: String::from_utf8_lossy(t.title.as_slice()).into_owned(),
            state: t.state,
        }
    }
}

pub struct Taskbar {
    strip: NodeId,
    tasks: Vec<Task>,
    buttons: Vec<NodeId>,
    moved: bool,
    have_titles: bool,
}

pub fn icon_name(app: &[u8]) -> Option<&str> {
    core::str::from_utf8(app).ok().filter(|name| !name.contains('/'))
}

impl Taskbar {
    pub const fn new() -> Self {
        Self {
            strip: NodeId::NONE,
            tasks: Vec::new(),
            buttons: Vec::new(),
            moved: false,
            have_titles: true,
        }
    }

    pub fn place(&mut self, ui: &mut Ui, parent: NodeId, have_titles: bool) -> NodeId {
        let strip = ui.add(parent, Spec::new("box").row().class("tasks").shrink());
        ui.set_hidden(strip, true);
        self.have_titles = have_titles;
        self.strip = strip;
        self.tasks.clear();
        self.buttons.clear();
        strip
    }

    pub fn window_of(&self, id: NodeId) -> Option<u32> {
        let index = self.buttons.iter().position(|&button| button == id)?;
        self.tasks.get(index).map(|task| task.surface)
    }

    pub fn refresh(&mut self, connection: &Connection, ui: &mut Ui, desktop: u8) -> Result<(), WindowError> {
        let windows = connection.toplevels()?;
        let here = windows.iter().filter(|window| window.desktop() == desktop);
        let tasks: Vec<Task> = here.map(Task::from_toplevel).collect();
        if tasks == self.tasks {
            return Ok(());
        }
        let same_windows =
            tasks.len() == self.tasks.len() && tasks.iter().zip(&self.tasks).all(|(a, b)| a.surface == b.surface);
        if same_windows {
            for ((new, old), &button) in tasks.iter().zip(&self.tasks).zip(&self.buttons) {
                if new.title != old.title {
                    if self.have_titles {
                        ui.set_text(button, &new.title);
                    }
                    ui.set_tooltip(button, Some(&new.title));
                }
            }
        } else {
            ui.remove_children(self.strip);
            self.buttons = tasks
                .iter()
                .map(|t| {
                    let app = connection.identity(t.surface).unwrap_or_default();
                    let icon = load_icon(icon_name(&app));
                    let button = match self.have_titles {
                        true => Spec::button(&t.title).class("task"),
                        false => Spec::button("").class("task").class("untitled"),
                    };
                    ui.add(self.strip, button.icon(&icon).tooltip(&t.title).shrink())
                })
                .collect();
            ui.set_hidden(self.strip, tasks.is_empty());
            println!("nook: {} windows on the taskbar", tasks.len());
            self.moved = true;
        }
        for (task, &button) in tasks.iter().zip(&self.buttons) {
            let minimized = task.state & TOPLEVEL_MINIMIZED != 0;
            if minimized != ui.has_class(button, "minimized") {
                let change = if minimized { "minimized" } else { "restored" };
                println!("nook: {change} {}", task.title);
            }
            ui.set_checked(button, task.state & TOPLEVEL_FOCUSED != 0);
            ui.set_class(button, "minimized", minimized);
        }
        self.tasks = tasks;
        Ok(())
    }

    pub fn report(&mut self, window: &AppWindow) -> bool {
        if !self.moved {
            return false;
        }
        self.moved = false;
        for (index, &button) in self.buttons.iter().enumerate() {
            let at = window.on_screen(window.frame_of(button));
            let (x, y) = (at.x + at.width as i32 / 2, at.y + at.height as i32 / 2);
            println!("nook: taskbar button {} at {x},{y}", index + 1);
        }
        true
    }

    pub fn clicked(&self, connection: &Connection, id: NodeId) -> bool {
        let Some(index) = self.buttons.iter().position(|&b| b == id) else {
            return false;
        };
        let task = &self.tasks[index];
        match connection.activate(task.surface) {
            Ok(()) => println!("nook: activated {}", task.title),
            Err(e) => println!("nook: cannot activate {}: {e:?}", task.title),
        }
        true
    }
}
