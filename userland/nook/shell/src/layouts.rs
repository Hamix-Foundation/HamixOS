use alloc::vec::Vec;

use hxdisplay::Connection;
use hxrt::println;
use nook_ui::app::{chosen_layouts, chosen_shortcut};
use nook_ui::{LayoutNumber, NodeId, Shortcut, Spec, Ui, icons};

use crate::context::{Command, Entry};

pub struct LayoutButton {
    pub node: NodeId,
    layouts: Vec<LayoutNumber>,
    shortcut: Option<Shortcut>,
    current: Option<LayoutNumber>,
}

impl LayoutButton {
    pub const fn new() -> Self {
        Self {
            node: NodeId::NONE,
            layouts: Vec::new(),
            shortcut: None,
            current: None,
        }
    }

    pub fn place(&mut self, ui: &mut Ui, parent: NodeId) -> NodeId {
        self.node = ui.add(parent, Spec::button("").class("tray").class("layout"));
        self.name(ui);
        self.node
    }

    fn name(&self, ui: &mut Ui) {
        let layout = self.current.unwrap_or_default().layout();
        ui.set_text(self.node, layout.short);
        ui.set_tooltip(self.node, Some(layout.name));
    }

    pub fn configure(&mut self, connection: &Connection) {
        let (layouts, shortcut) = (chosen_layouts(), Some(chosen_shortcut()));
        if layouts == self.layouts && shortcut == self.shortcut {
            return;
        }
        let numbers: Vec<u8> = layouts.iter().map(|l| l.number()).collect();
        let wire = shortcut.unwrap_or_default().number();
        if let Err(e) = connection.set_keyboard(&numbers, wire) {
            println!("nook: cannot set the layouts: {e:?}");
        }
        println!("nook: {} layouts to switch between", layouts.len());
        self.layouts = layouts;
        self.shortcut = shortcut;
    }

    pub fn show(&mut self, connection: &Connection, ui: &mut Ui) {
        let keyboard = connection.keyboard().ok();
        let current = keyboard.and_then(|k| LayoutNumber::new(k.current));
        if current == self.current {
            return;
        }
        self.current = current;
        self.name(ui);
        println!("nook: layout {}", current.unwrap_or_default().layout().id);
    }

    pub fn entries(&self) -> Vec<Entry> {
        let choices = self.layouts.iter().map(|&number| Entry::Choice {
            label: number.layout().name,
            command: Command::Layout(number),
            is_chosen: self.current == Some(number),
        });
        let settings = Entry::action("Keyboard Settings…", &icons::KEYBOARD, Command::KeyboardSettings);
        choices.chain([Entry::Separator, settings]).collect()
    }
}
