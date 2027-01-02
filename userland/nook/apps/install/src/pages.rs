use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use hxinstall_plan::{
    Editor, FoundDisk, Listing, PlanError, check_disk_password, check_host, check_name, check_password,
};
use nook_ui::{NodeId, Response, Spec, Ui, icons};

use crate::words;

const NO_DISKS: &str = "There is no disk HamixOS could be installed on.";
const DIFFERENT: &str = "The two passwords are different.";

pub struct Choices {
    pub disk: Option<usize>,
    pub is_manual: bool,
    pub with_swap: bool,
}

pub struct DiskPage {
    disks: Vec<(NodeId, usize)>,
    whole: NodeId,
    manual: NodeId,
    swap: NodeId,
}

fn group(ui: &mut Ui, page: NodeId, title: &str) -> NodeId {
    ui.add(page, Spec::label(title).class("section-title"));
    ui.add(page, Spec::new("box").class("rows"))
}

fn switch(ui: &mut Ui, rows: NodeId, title: &str, hint: &str, is_on: bool) -> NodeId {
    let row = ui.add(rows, Spec::new("box").class("list-row").row());
    let texts = ui.add(row, Spec::new("box").class("words").grow(1).shrink());
    ui.add(texts, Spec::label(title));
    ui.add(texts, Spec::label(hint).class("hint"));
    let middle = ui.add(row, Spec::new("box"));
    ui.add(middle, Spec::new("box").grow(1));
    let switch = ui.add_switch(middle, "", is_on);
    ui.add(middle, Spec::new("box").grow(1));
    switch
}

impl DiskPage {
    pub fn build(ui: &mut Ui, page: NodeId, listing: &Listing, choices: &Choices) -> Self {
        let rows = group(ui, page, "Disk");
        let mut disks = Vec::new();
        for (index, disk) in listing.disks.iter().enumerate() {
            let is_chosen = choices.disk == Some(index);
            let (name, state) = (words::disk_name(disk), words::disk_state(disk));
            let row = ui.add_radio_row(rows, &name, &state, is_chosen);
            ui.set_disabled(row, !disk.state.is_usable());
            disks.push((row, index));
        }
        if !listing.disks.iter().any(|disk| disk.state.is_usable()) {
            ui.add(page, Spec::label(NO_DISKS).wrap());
        }
        let rows = group(ui, page, "Partitions");
        let whole = ui.add_radio_row(
            rows,
            "Automatic",
            "Erase the disk and use all of it for HamixOS",
            !choices.is_manual,
        );
        let manual = ui.add_radio_row(
            rows,
            "Manual",
            "Choose the partitions yourself and keep other systems on the disk",
            choices.is_manual,
        );
        let hint = "Helps when memory runs out, always encrypted";
        let swap = switch(ui, rows, "Swap", hint, choices.with_swap);
        ui.set_disabled(swap, choices.is_manual);
        Self {
            disks,
            whole,
            manual,
            swap,
        }
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        let disks = self.disks.iter().map(|&(row, index)| (format!("disk {index}"), row));
        disks
            .chain([
                ("automatic".to_string(), self.whole),
                ("manual".to_string(), self.manual),
                ("swap switch".to_string(), self.swap),
            ])
            .collect()
    }

    pub fn respond(&self, ui: &mut Ui, choices: &mut Choices, response: &Response) -> bool {
        let Response::Toggled(id, is_on) = *response else {
            return false;
        };
        if id == self.swap {
            choices.with_swap = is_on;
        } else if let Some(&(_, index)) = self.disks.iter().find(|(row, _)| *row == id) {
            choices.disk = Some(index);
        } else {
            choices.is_manual = id == self.manual;
        }
        for &(row, index) in &self.disks {
            ui.set_checked(row, choices.disk == Some(index));
        }
        ui.set_checked(self.whole, !choices.is_manual);
        ui.set_checked(self.manual, choices.is_manual);
        ui.set_disabled(self.swap, choices.is_manual);
        true
    }
}

#[derive(Clone, Default)]
pub struct Answers {
    pub host: String,
    pub name: String,
    pub password: String,
    pub repeated: String,
    pub is_encrypted: bool,
    pub disk_password: String,
    pub disk_repeated: String,
}

impl Answers {
    pub fn check(&self) -> Result<(), String> {
        let told = |checked: Result<(), PlanError>| checked.map_err(|e| words::sentence(&e.to_string()));
        let same = |a: &str, b: &str| (a == b).then_some(()).ok_or_else(|| DIFFERENT.to_string());
        told(check_host(&self.host))?;
        told(check_name(&self.name))?;
        told(check_password(&self.password))?;
        same(&self.password, &self.repeated)?;
        if self.is_encrypted {
            told(check_disk_password(&self.disk_password))?;
            same(&self.disk_password, &self.disk_repeated)?;
        }
        Ok(())
    }
}

pub struct PersonPage {
    entries: [NodeId; 6],
    encrypt: NodeId,
    secrets: NodeId,
}

const ENTRY_NAMES: [&str; 6] = ["host", "name", "password", "repeat", "disk password", "disk repeat"];

fn field(ui: &mut Ui, rows: NodeId, title: &str, text: &str, is_secret: bool) -> NodeId {
    let row = ui.add(rows, Spec::new("box").class("list-row").row());
    ui.add(row, Spec::label(title).grow(1));
    let entry = Spec::entry(text).class("field");
    ui.add(row, if is_secret { entry.masked() } else { entry })
}

impl PersonPage {
    pub fn build(ui: &mut Ui, page: NodeId, answers: &Answers) -> Self {
        let rows = group(ui, page, "Computer and account");
        let host = field(ui, rows, "Computer name", &answers.host, false);
        let name = field(ui, rows, "User name", &answers.name, false);
        let password = field(ui, rows, "Password", &answers.password, true);
        let repeated = field(ui, rows, "Password again", &answers.repeated, true);
        let rows = group(ui, page, "Protection");
        let hint = "Its password is asked on every start; without it the files are lost";
        let encrypt = switch(ui, rows, "Encrypt the disk", hint, answers.is_encrypted);
        let secrets = ui.add(rows, Spec::new("box"));
        let disk = field(ui, secrets, "Disk password", &answers.disk_password, true);
        let disk_again = field(ui, secrets, "Disk password again", &answers.disk_repeated, true);
        ui.set_hidden(secrets, !answers.is_encrypted);
        let first = if answers.name.is_empty() { name } else { host };
        ui.focus(first);
        Self {
            entries: [host, name, password, repeated, disk, disk_again],
            encrypt,
            secrets,
        }
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        let entries = ENTRY_NAMES.into_iter().zip(self.entries);
        entries
            .chain([("encrypt", self.encrypt)])
            .map(|(name, node)| (name.to_string(), node))
            .collect()
    }

    pub fn respond(&self, ui: &mut Ui, answers: &mut Answers, response: &Response) -> bool {
        match *response {
            Response::Changed(id) => {
                let Some(at) = self.entries.iter().position(|&entry| entry == id) else {
                    return false;
                };
                let places = [
                    &mut answers.host,
                    &mut answers.name,
                    &mut answers.password,
                    &mut answers.repeated,
                    &mut answers.disk_password,
                    &mut answers.disk_repeated,
                ];
                *places[at] = ui.text(id).to_string();
                true
            }
            Response::Toggled(id, is_on) if id == self.encrypt => {
                answers.is_encrypted = is_on;
                ui.set_hidden(self.secrets, !is_on);
                true
            }
            _ => false,
        }
    }
}

pub struct SummaryPage {
    pub agree: NodeId,
}

fn losses(disk: &FoundDisk, editor: Option<&Editor>) -> (String, String) {
    let name = format!("Disk {}", disk.number + 1);
    match editor {
        None => (
            format!(
                "{name} will be erased, all of its {} are used",
                words::size(disk.sectors)
            ),
            format!("Everything on {name} will be lost"),
        ),
        Some(editor) => match editor.lost() {
            0 => (
                "Only free space is used, the other partitions stay".to_string(),
                format!("Write the new partitions to {name}"),
            ),
            1 => (
                "One partition is deleted, the others stay".to_string(),
                "Everything on the deleted partition will be lost".to_string(),
            ),
            count => (
                format!("{count} partitions are deleted"),
                "Everything on the deleted partitions will be lost".to_string(),
            ),
        },
    }
}

impl SummaryPage {
    pub fn build(ui: &mut Ui, page: NodeId, disk: &FoundDisk, editor: Option<&Editor>, answers: &Answers) -> Self {
        let rows = group(ui, page, "What will be done");
        let (change, warning) = losses(disk, editor);
        let encryption = if answers.is_encrypted {
            "With a disk password"
        } else {
            "None"
        };
        let lines = [
            ("Disk", words::disk_name(disk)),
            ("Partitions", change),
            ("Computer name", answers.host.clone()),
            ("User", format!("{}, an administrator", answers.name)),
            ("Encryption", encryption.to_string()),
        ];
        for (title, text) in lines {
            let row = ui.add(rows, Spec::new("box").class("list-row").row());
            ui.add(row, Spec::label(title).class("summary-title"));
            ui.add(row, Spec::label(&text).class("value").grow(1));
        }
        ui.add(page, Spec::new("box").grow(1));
        let box_ = ui.add(page, Spec::new("box").class("warning"));
        let agree = ui.add_checkbox(box_, &format!("{warning}. I agree."), false);
        Self { agree }
    }
}

pub struct WorkPage {
    bar: NodeId,
    words: NodeId,
}

impl WorkPage {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        let middle = ui.add(page, Spec::new("box").class("outcome").grow(1));
        ui.add(middle, Spec::new("box").grow(1));
        ui.add(middle, Spec::image(&icons::LOGO).class("outcome-picture"));
        let bar = ui.add_progress(middle, 0, 1000);
        let words = ui.add(middle, Spec::label("Starting").class("subtitle"));
        ui.add(
            middle,
            Spec::label("Keep the computer on and leave the medium in.").class("muted"),
        );
        ui.add(middle, Spec::new("box").grow(1));
        Self { bar, words }
    }

    pub fn show(&self, ui: &mut Ui, permille: u32, text: &str) {
        ui.set_level(self.bar, permille);
        ui.set_text(self.words, &format!("{text}, {}%", permille / 10));
    }
}

pub fn outcome(ui: &mut Ui, page: NodeId, title: &str, text: &str) {
    let middle = ui.add(page, Spec::new("box").class("outcome").grow(1));
    ui.add(middle, Spec::new("box").grow(1));
    ui.add(middle, Spec::image(&icons::LOGO).class("outcome-picture"));
    ui.add(middle, Spec::label(title).class("title"));
    ui.add(middle, Spec::label(text).class("muted").wrap());
    ui.add(middle, Spec::new("box").grow(1));
}
