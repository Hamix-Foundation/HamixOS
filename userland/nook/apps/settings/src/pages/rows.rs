use nook_ui::{NodeId, Spec, Ui};

pub fn section(ui: &mut Ui, page: NodeId, title: &str) -> NodeId {
    ui.add(page, Spec::label(title).class("section-title"));
    ui.add(page, Spec::new("box").class("rows"))
}

pub fn value(ui: &mut Ui, rows: NodeId, name: &str) -> NodeId {
    let row = ui.add(rows, Spec::new("box").class("list-row").row());
    ui.add(row, Spec::label(name).grow(1));
    ui.add(row, Spec::label("").class("value"))
}

pub fn switch(ui: &mut Ui, rows: NodeId, text: &str, hint: &str, on: bool) -> NodeId {
    let row = ui.add(rows, Spec::new("box").class("list-row").row());
    let words = ui.add(row, Spec::new("box").grow(1));
    ui.add(words, Spec::label(text));
    ui.add(words, Spec::label(hint).class("hint"));
    ui.add_switch(row, "", on)
}
