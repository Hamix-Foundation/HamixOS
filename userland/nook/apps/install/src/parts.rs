use alloc::format;
use alloc::string::ToString;
use alloc::vec::Vec;

use hxinstall_plan::{Area, Editor, MEBIBYTE, OWN_KINDS, PlanError};
use hxparts::{Kind, Scheme};
use nook_ui::{NodeId, Response, Spec, Ui};

use crate::words;

const WHOLE: u64 = 1000;
const NARROWEST: u64 = 24;
const NO_TABLE: &str =
    "This disk has no partition table. Create one: GPT suits every new computer, MBR suits old ones.";
const PICK: &str = "Pick free space to create a partition in it, or a partition to delete it.";
const EMPTY_SIZE: &str = "Size in MiB";

pub struct PartsPage {
    bar: NodeId,
    list: NodeId,
    hint: NodeId,
    rows: Vec<(NodeId, Area)>,
    picked: Option<Area>,
    creating: NodeId,
    size: NodeId,
    kinds: [NodeId; 3],
    delete: NodeId,
    fill: NodeId,
    gpt: NodeId,
    mbr: NodeId,
    undo: NodeId,
}

impl PartsPage {
    pub fn build(ui: &mut Ui, page: NodeId, editor: &Editor) -> Self {
        let bar = ui.add(page, Spec::new("box").class("disk-bar").row());
        let list = ui.add(page, Spec::new("list").class("parts").scroll().grow(1));
        let hint = ui.add(page, Spec::label("").class("hint").wrap());
        let actions = ui.add(page, Spec::new("box").class("part-actions").row());
        let creating = ui.add(actions, Spec::new("box").class("part-actions").row());
        let size = ui.add(creating, Spec::entry("").placeholder(EMPTY_SIZE).class("part-size"));
        let kinds = OWN_KINDS.map(|kind| ui.add(creating, Spec::button(words::kind(kind, true))));
        let delete = ui.add(actions, Spec::button("Delete").class("danger"));
        ui.add(actions, Spec::new("box").grow(1));
        let whole = ui.add(page, Spec::new("box").class("part-actions").row());
        let fill = ui.add(whole, Spec::button("Use Free Space"));
        ui.add(whole, Spec::new("box").grow(1));
        let gpt = ui.add(whole, Spec::button("New GPT Table"));
        let mbr = ui.add(whole, Spec::button("New MBR Table"));
        let undo = ui.add(whole, Spec::button("Undo"));
        let mut page = Self {
            bar,
            list,
            hint,
            rows: Vec::new(),
            picked: None,
            creating,
            size,
            kinds,
            delete,
            fill,
            gpt,
            mbr,
            undo,
        };
        page.show(ui, editor);
        page
    }

    pub fn spots(&self) -> Vec<(alloc::string::String, NodeId)> {
        let rows = self.rows.iter().map(|(row, area)| {
            let name = match area {
                Area::Free(_) => format!("free {}", area.range().start / MEBIBYTE),
                Area::Part { part, .. } => format!("part {}", part.number),
            };
            (name, *row)
        });
        let [boot, system, swap] = self.kinds;
        let buttons = [
            ("size", self.size),
            ("boot", boot),
            ("system", system),
            ("swap", swap),
            ("delete", self.delete),
            ("fill", self.fill),
            ("gpt", self.gpt),
            ("mbr", self.mbr),
            ("undo", self.undo),
        ];
        rows.chain(buttons.map(|(name, node)| (name.to_string(), node)))
            .collect()
    }

    fn show(&mut self, ui: &mut Ui, editor: &Editor) {
        let areas = editor.areas();
        self.picked = self.picked.filter(|picked| areas.contains(picked));
        self.draw_bar(ui, &areas);
        ui.remove_children(self.list);
        self.rows.clear();
        for area in areas {
            let row = self.add_row(ui, &area);
            self.rows.push((row, area));
        }
        self.show_actions(ui, editor);
    }

    fn draw_bar(&self, ui: &mut Ui, areas: &[Area]) {
        ui.remove_children(self.bar);
        let whole: u64 = areas.iter().map(|area| area.range().sectors).sum::<u64>().max(1);
        let weights: Vec<u64> = areas
            .iter()
            .map(|area| (area.range().sectors * WHOLE / whole).max(NARROWEST))
            .collect();
        let total: u64 = weights.iter().sum::<u64>().max(1);
        for (area, weight) in areas.iter().zip(weights) {
            let class = match area {
                Area::Part { part, is_new } => words::kind_class(part.kind, *is_new),
                Area::Free(_) => "part-free",
            };
            let share = (weight * WHOLE / total) as u32;
            ui.add(self.bar, Spec::new("box").class("part").class(class).fraction(share));
        }
    }

    fn add_row(&self, ui: &mut Ui, area: &Area) -> NodeId {
        let (class, name, note) = match area {
            Area::Part { part, is_new } => (
                words::kind_class(part.kind, *is_new),
                words::kind(part.kind, *is_new),
                if *is_new { "will be created" } else { "stays as it is" },
            ),
            Area::Free(_) => ("part-free", "Free space", ""),
        };
        let row = Spec::item("")
            .class("part-row")
            .row()
            .checked(self.picked == Some(*area));
        let row = ui.add(self.list, row);
        ui.add(row, Spec::new("box").class("part-mark").class(class));
        ui.add(row, Spec::label(name).grow(1));
        ui.add(row, Spec::label(note).class("value"));
        let size = words::size(area.range().sectors);
        ui.add(row, Spec::label(&size).class("part-length"));
        row
    }

    fn show_actions(&self, ui: &mut Ui, editor: &Editor) {
        let is_free = matches!(self.picked, Some(Area::Free(_)));
        let missing: Vec<Kind> = editor.missing().collect();
        ui.set_hidden(self.creating, !is_free);
        for (button, kind) in self.kinds.into_iter().zip(OWN_KINDS) {
            ui.set_disabled(button, !missing.contains(&kind));
        }
        ui.set_hidden(self.delete, !matches!(self.picked, Some(Area::Part { .. })));
        ui.set_disabled(self.fill, !editor.has_table() || missing.is_empty());
        ui.set_disabled(self.undo, !editor.is_changed());
        self.tell(ui, if editor.has_table() { PICK } else { NO_TABLE });
    }

    fn tell(&self, ui: &mut Ui, text: &str) {
        ui.set_text(self.hint, text);
    }

    fn create(&self, ui: &mut Ui, editor: &mut Editor, kind: Kind) -> Result<(), PlanError> {
        let Some(Area::Free(free)) = self.picked else {
            return Ok(());
        };
        let typed = ui.text(self.size).trim().to_string();
        let sectors = match typed.as_str() {
            "" => editor.usual(kind, free),
            text => text
                .parse::<u64>()
                .ok()
                .and_then(|size| size.checked_mul(MEBIBYTE))
                .ok_or(PlanError::TooSmall(kind))?,
        };
        editor.create(kind, free, sectors)?;
        ui.set_text(self.size, "");
        Ok(())
    }

    fn act(&mut self, ui: &mut Ui, editor: &mut Editor, id: NodeId) -> Option<Result<(), PlanError>> {
        if let Some(at) = self.kinds.iter().position(|&button| button == id) {
            return Some(self.create(ui, editor, OWN_KINDS[at]));
        }
        Some(match id {
            id if id == self.delete => match self.picked {
                Some(Area::Part { part, .. }) => editor.delete(part.number).map_err(PlanError::from),
                _ => Ok(()),
            },
            id if id == self.fill => editor.fill(),
            id if id == self.gpt => editor.start_over(Scheme::Guid).map_err(PlanError::from),
            id if id == self.mbr => editor.start_over(Scheme::Classic).map_err(PlanError::from),
            id if id == self.undo => {
                editor.reset();
                Ok(())
            }
            _ => return None,
        })
    }

    fn pick_next_free(&mut self, editor: &Editor) {
        let start = self.picked.map_or(0, |picked| picked.range().start);
        let areas = editor.areas();
        let free = |area: &&Area| matches!(area, Area::Free(_)) && area.range().start >= start;
        self.picked = areas
            .iter()
            .find(free)
            .copied()
            .filter(|_| editor.missing().next().is_some());
    }

    pub fn respond(&mut self, ui: &mut Ui, editor: &mut Editor, response: &Response) -> bool {
        match *response {
            Response::Selected(id) | Response::Activated(id) => {
                let Some((_, area)) = self.rows.iter().find(|(row, _)| *row == id) else {
                    return false;
                };
                self.picked = Some(*area);
                self.show_actions(ui, editor);
                true
            }
            Response::Clicked(id) => match self.act(ui, editor, id) {
                Some(Ok(())) => {
                    self.pick_next_free(editor);
                    self.show(ui, editor);
                    true
                }
                Some(Err(e)) => {
                    self.tell(ui, &words::sentence(&e.to_string()));
                    true
                }
                None => false,
            },
            _ => false,
        }
    }
}
