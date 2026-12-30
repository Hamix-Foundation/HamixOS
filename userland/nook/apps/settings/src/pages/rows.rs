use nook_ui::{NodeId, Role, Spec, Ui, icons};

const PERCENT: u32 = 100;

pub struct Link {
    pub row: NodeId,
    value: NodeId,
}

impl Link {
    pub fn show(&self, ui: &mut Ui, value: &str) {
        ui.set_text(self.value, value);
    }
}

pub struct Level {
    pub slider: NodeId,
    value: NodeId,
    least: u32,
    unit: &'static str,
}

impl Level {
    pub fn show(&self, ui: &mut Ui, amount: u32) {
        ui.set_level(self.slider, amount.saturating_sub(self.least));
        self.label(ui, amount);
    }

    fn label(&self, ui: &mut Ui, amount: u32) {
        ui.set_text(self.value, &alloc::format!("{amount}{}", self.unit));
    }

    pub fn read(&self, ui: &mut Ui, step: u32) -> u32 {
        let amount = (self.least + ui.level(self.slider)).next_multiple_of(step);
        self.label(ui, amount);
        amount
    }
}

pub fn section(ui: &mut Ui, page: NodeId, title: &str) -> NodeId {
    ui.add(page, Spec::label(title).class("section-title"));
    group(ui, page)
}

pub fn group(ui: &mut Ui, page: NodeId) -> NodeId {
    ui.add(page, Spec::new("box").class("rows"))
}

pub fn row(ui: &mut Ui, rows: NodeId, text: &str, hint: &str) -> NodeId {
    let row = ui.add(rows, Spec::new("box").class("list-row").row());
    if hint.is_empty() {
        ui.add(row, Spec::label(text).grow(1));
    } else {
        let words = ui.add(row, Spec::new("box").class("words").grow(1).shrink());
        ui.add(words, Spec::label(text));
        ui.add(words, Spec::label(hint).class("hint"));
    }
    row
}

pub fn value(ui: &mut Ui, rows: NodeId, name: &str) -> NodeId {
    let row = row(ui, rows, name, "");
    ui.add(row, Spec::label("").class("value"))
}

pub fn switch(ui: &mut Ui, rows: NodeId, text: &str, hint: &str, on: bool) -> NodeId {
    let row = row(ui, rows, text, hint);
    let middle = ui.add(row, Spec::new("box"));
    ui.add(middle, Spec::new("box").grow(1));
    let switch = ui.add_switch(middle, "", on);
    ui.add(middle, Spec::new("box").grow(1));
    switch
}

pub fn link(ui: &mut Ui, rows: NodeId, text: &str) -> Link {
    let row = ui.add(rows, Spec::new("button").role(Role::Button).class("list-row").row());
    ui.add(row, Spec::label(text).grow(1));
    let value = ui.add(row, Spec::label("").class("value"));
    ui.add(row, Spec::image(&icons::NEXT_LEVEL).class("chevron"));
    Link { row, value }
}

pub fn level(ui: &mut Ui, rows: NodeId, text: &str, limits: (u32, u32), unit: &'static str) -> Level {
    let row = row(ui, rows, text, "");
    let (least, most) = limits;
    let slider = ui.add_slider(row, 0, most - least);
    ui.set_class(slider, "wide", true);
    let value = ui.add(row, Spec::label("").class("value").class("percent"));
    Level {
        slider,
        value,
        least,
        unit,
    }
}

pub fn percent(ui: &mut Ui, rows: NodeId, text: &str) -> Level {
    level(ui, rows, text, (0, PERCENT), "%")
}

pub fn choice(
    ui: &mut Ui,
    rows: NodeId,
    text: &str,
    options: &[&str],
    chosen: Option<usize>,
) -> alloc::vec::Vec<NodeId> {
    let row = row(ui, rows, text, "");
    let segments = ui.add(row, Spec::new("box").class("segments").row());
    let segment = |(index, name): (usize, &&str)| {
        let spec = Spec::new("segment").role(Role::Radio).text(name);
        ui.add(segments, spec.checked(chosen == Some(index)))
    };
    options.iter().enumerate().map(segment).collect()
}

pub fn grid<T>(
    ui: &mut Ui,
    page: NodeId,
    class: &'static str,
    columns: usize,
    items: impl IntoIterator<Item = T>,
    mut build: impl FnMut(&mut Ui, NodeId, T),
) {
    let grid = ui.add(page, Spec::new("box").class("card-grid").class(class));
    let mut row = grid;
    for (index, item) in items.into_iter().enumerate() {
        if index % columns == 0 {
            row = ui.add(grid, Spec::new("box").class("cards").row());
        }
        build(ui, row, item);
    }
}
