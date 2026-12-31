use alloc::vec::Vec;

use crate::icons::{self, Icon};
use crate::ui::{NodeId, Part, Response, Role, Spec, Ui};

impl Ui {
    pub fn add_checkbox(&mut self, parent: NodeId, text: &str, checked: bool) -> NodeId {
        let checkbox = self.add(parent, Spec::new("checkbox").row().role(Role::Toggle).checked(checked));
        self.add(checkbox, Spec::new("indicator").icon(&icons::CHECK));
        self.add(checkbox, Spec::label(text));
        checkbox
    }

    pub fn add_switch(&mut self, parent: NodeId, text: &str, on: bool) -> NodeId {
        let switch = self.add(parent, Spec::new("switch").row().role(Role::Toggle));
        if !text.is_empty() {
            self.add(switch, Spec::label(text).grow(1));
        }
        let track = self.add(switch, Spec::new("track").row());
        self.add(track, Spec::new("spacer").grow(1).part(Part::Spacer));
        self.add(track, Spec::new("knob"));
        self.set_checked(switch, on);
        switch
    }

    pub fn add_radio(&mut self, parent: NodeId, text: &str, checked: bool) -> NodeId {
        let radio = self.add(parent, Spec::new("radio").row().role(Role::Radio).checked(checked));
        self.add(radio, Spec::new("indicator"));
        self.add(radio, Spec::label(text));
        radio
    }

    pub fn add_radio_row(&mut self, parent: NodeId, title: &str, hint: &str, checked: bool) -> NodeId {
        let row = Spec::new("radio").class("list-row").row();
        let radio = self.add(parent, row.role(Role::Radio).checked(checked));
        if hint.is_empty() {
            self.add(radio, Spec::label(title).grow(1));
        } else {
            let words = self.add(radio, Spec::new("box").grow(1).shrink());
            self.add(words, Spec::label(title));
            self.add(words, Spec::label(hint).class("hint").wrap());
        }
        let middle = self.add(radio, Spec::new("box"));
        self.add(middle, Spec::new("box").grow(1));
        self.add(middle, Spec::new("indicator"));
        self.add(middle, Spec::new("box").grow(1));
        radio
    }

    pub fn add_slider(&mut self, parent: NodeId, value: u32, max: u32) -> NodeId {
        let slider = self.add(parent, Spec::new("scale").row().role(Role::Slider).level(value, max));
        self.add(slider, Spec::new("fill").part(Part::Fill));
        self.add(slider, Spec::new("thumb").part(Part::Thumb));
        self.add(slider, Spec::new("rest").grow(1));
        self.set_level(slider, value);
        slider
    }

    pub fn add_progress(&mut self, parent: NodeId, value: u32, max: u32) -> NodeId {
        let bar = self.add(parent, Spec::new("progressbar").row().level(value, max));
        self.add(bar, Spec::new("fill").part(Part::Fill));
        self.set_level(bar, value);
        bar
    }

    pub fn add_entry(&mut self, parent: NodeId, text: &str, placeholder: &str) -> NodeId {
        self.add(parent, Spec::entry(text).placeholder(placeholder))
    }

    pub fn add_separator(&mut self, parent: NodeId) -> NodeId {
        self.add(parent, Spec::separator())
    }

    pub fn add_toolbar(&mut self, parent: NodeId) -> NodeId {
        self.add(parent, Spec::new("toolbar").row())
    }

    pub fn add_tool(&mut self, toolbar: NodeId, icon: &Icon, tooltip: &str) -> NodeId {
        self.add(toolbar, Spec::button("").class("tool").icon(icon).tooltip(tooltip))
    }

    pub fn add_statusbar(&mut self, parent: NodeId) -> NodeId {
        self.add(parent, Spec::new("statusbar").row())
    }
}

pub struct Tabs {
    bar: NodeId,
    pages: Vec<(NodeId, NodeId)>,
}

impl Tabs {
    pub fn new(ui: &mut Ui, parent: NodeId) -> Self {
        let notebook = ui.add(parent, Spec::new("notebook").grow(1));
        let bar = ui.add(notebook, Spec::new("tabs").row());
        Self { bar, pages: Vec::new() }
    }

    pub fn add(&mut self, ui: &mut Ui, title: &str) -> NodeId {
        let first = self.pages.is_empty();
        let tab = ui.add(self.bar, Spec::item(title).class("tab").checked(first));
        let notebook = ui.parent(self.bar).unwrap_or(self.bar);
        let page = ui.add(notebook, Spec::new("page").grow(1));
        ui.set_hidden(page, !first);
        self.pages.push((tab, page));
        page
    }

    pub fn select(&self, ui: &mut Ui, index: usize) {
        for (i, &(tab, page)) in self.pages.iter().enumerate() {
            ui.set_checked(tab, i == index);
            ui.set_hidden(page, i != index);
        }
    }

    pub fn selected(&self, ui: &Ui) -> Option<usize> {
        self.pages.iter().position(|&(tab, _)| ui.is_checked(tab))
    }

    pub fn on(&self, ui: &mut Ui, response: Response) -> Option<usize> {
        let Response::Selected(item) = response else {
            return None;
        };
        let index = self.pages.iter().position(|&(tab, _)| tab == item)?;
        self.select(ui, index);
        Some(index)
    }
}
