use alloc::string::{String, ToString};
use alloc::vec::Vec;

use hxdisplay::{Connection, WindowError};
use hxinstall_plan::{Editor, Layout, Listing, MEBIBYTE, Needs, Person, Plan, usual_swap};
use hxparts::Kind;
use hxrt::println;
use nook_ui::app::{AppWindow, Frame};
use nook_ui::{NodeId, Response, Spec, icons};

use crate::engine::{self, Ended, Engine, Progress};
use crate::pages::{Answers, Choices, DiskPage, PersonPage, SummaryPage, WorkPage, outcome};
use crate::parts::PartsPage;
use crate::words;

const WIDTH: u32 = 860;
const HEIGHT: u32 = 600;
const SHADOW_MARGIN: u32 = 28;
const LOOK_EVERY: u64 = 250_000_000;
const DEFAULT_HOST: &str = "hamixos";
const STEPS: [&str; 5] = ["Disk", "Partitions", "Account", "Summary", "Installation"];
const TITLES: [&str; 5] = [
    "Where should HamixOS live?",
    "Partitions",
    "About you",
    "Ready to install",
    "Installing HamixOS",
];
const LOOKING: &str = "Looking at the disks";
const NO_ENGINE: &str = "The installer could not be started.";
const CHOOSE_DISK: &str = "Choose a disk.";
const BUSY: &str = "HamixOS is being installed. Wait until it is done.";
const DONE: &str = "HamixOS is installed";
const DONE_TEXT: &str = "Restart the computer and take the medium out. The new system asks for your name and password.";
const FAILED: &str = "HamixOS was not installed";

pub enum Next {
    Continue,
    Quit,
}

enum View {
    Looking,
    Disk(DiskPage),
    Parts(PartsPage),
    Person(PersonPage),
    Summary(SummaryPage),
    Working(WorkPage),
    Done,
    Failed,
}

pub struct Wizard<'c> {
    pub window: AppWindow<'c>,
    steps: [NodeId; 5],
    main: NodeId,
    status: NodeId,
    back: NodeId,
    next: NodeId,
    view: View,
    engine: Engine,
    listing: Listing,
    choices: Choices,
    editor: Option<Editor>,
    answers: Answers,
    are_spots_due: bool,
    told: String,
}

impl<'c> Wizard<'c> {
    pub fn open(connection: &'c Connection) -> Result<Self, WindowError> {
        let frame = Frame {
            class: "install",
            title: Some("Install HamixOS"),
            width: WIDTH,
            height: HEIGHT,
            resizable: false,
            margin: SHADOW_MARGIN,
        };
        let mut window = AppWindow::open(connection, frame)?;
        window.identify("nook-install");
        let root = window.content();
        let ui = window.ui();
        let body = ui.add(root, Spec::new("box").class("body").row().grow(1));
        let sidebar = ui.add(body, Spec::new("box").class("sidebar").class("steps"));
        let steps = core::array::from_fn(|index| {
            let step = ui.add(sidebar, Spec::new("box").class("step").row());
            let number = (index + 1).to_string();
            ui.add(step, Spec::label(&number).class("step-number"));
            ui.add(step, Spec::label(STEPS[index]).grow(1));
            step
        });
        let main = ui.add(body, Spec::new("box").class("main").grow(1).shrink());
        let footer = ui.add(root, Spec::new("box").class("footer").row());
        let status = ui.add(footer, Spec::label("").class("problem").grow(1));
        let back = ui.add(footer, Spec::button("Back"));
        let next = ui.add(footer, Spec::button("Next").class("primary"));
        Ok(Self {
            window,
            steps,
            main,
            status,
            back,
            next,
            view: View::Looking,
            engine: Engine::connect(),
            listing: Listing::default(),
            choices: Choices {
                disk: None,
                is_manual: false,
                with_swap: true,
            },
            editor: None,
            answers: Answers {
                host: DEFAULT_HOST.into(),
                ..Answers::default()
            },
            are_spots_due: false,
            told: String::new(),
        })
    }

    pub fn start(&mut self) -> Result<(), WindowError> {
        self.look();
        self.window.redraw()?;
        self.window.show()
    }

    fn look(&mut self) {
        let main = self.turn(0, "Next", LOOKING);
        self.view = View::Looking;
        let ui = self.window.ui();
        ui.add(main, Spec::image(&icons::SEARCH).class("outcome-picture"));
        ui.set_disabled(self.next, true);
        match self.engine.start("list") {
            true => self.wait(),
            false => self.fail(NO_ENGINE),
        }
    }

    fn wait(&mut self) {
        self.window.wake_after(LOOK_EVERY);
    }

    fn turn(&mut self, step: usize, next: &str, title: &str) -> NodeId {
        let has_back = (1..=3).contains(&step);
        let ui = self.window.ui();
        for (index, &node) in self.steps.iter().enumerate() {
            ui.set_class(node, "current", index == step);
            ui.set_class(node, "passed", index < step);
        }
        ui.remove_children(self.main);
        ui.add(self.main, Spec::label(title).class("title"));
        ui.set_text(self.status, "");
        ui.set_text(self.next, next);
        ui.set_disabled(self.next, false);
        ui.set_hidden(self.next, false);
        ui.set_hidden(self.back, !has_back);
        self.are_spots_due = true;
        self.main
    }

    fn needs(&self) -> Needs {
        Needs {
            boot: self.listing.boot_least,
            system: self.listing.system_least,
        }
    }

    fn show_disks(&mut self) {
        let main = self.turn(0, "Next", TITLES[0]);
        let page = DiskPage::build(self.window.ui(), main, &self.listing, &self.choices);
        self.view = View::Disk(page);
    }

    fn show_parts(&mut self) {
        let main = self.turn(1, "Next", TITLES[1]);
        if let Some(editor) = &self.editor {
            self.view = View::Parts(PartsPage::build(self.window.ui(), main, editor));
        }
    }

    fn show_person(&mut self) {
        let main = self.turn(2, "Next", TITLES[2]);
        self.view = View::Person(PersonPage::build(self.window.ui(), main, &self.answers));
    }

    fn show_summary(&mut self) {
        let main = self.turn(3, "Install", TITLES[3]);
        let Some(disk) = self.choices.disk.and_then(|at| self.listing.disks.get(at)) else {
            return;
        };
        let editor = self.editor.as_ref().filter(|_| self.choices.is_manual);
        let page = SummaryPage::build(self.window.ui(), main, disk, editor, &self.answers);
        self.window.ui().set_disabled(self.next, true);
        self.view = View::Summary(page);
    }

    fn fail(&mut self, reason: &str) {
        println!("nook-install: failed: {reason}");
        let main = self.turn(4, "Start Over", FAILED);
        outcome(self.window.ui(), main, "Something went wrong", reason);
        self.view = View::Failed;
    }

    fn finish(&mut self) {
        println!("nook-install: installed");
        let main = self.turn(4, "Restart", "Done");
        outcome(self.window.ui(), main, DONE, DONE_TEXT);
        self.view = View::Done;
    }

    fn tell(&mut self, text: &str) {
        self.window.ui().set_text(self.status, text);
    }

    fn leave_disks(&mut self) -> Result<(), String> {
        let disk = self.choices.disk.and_then(|at| self.listing.disks.get(at));
        let disk = disk.ok_or(CHOOSE_DISK)?;
        if !self.choices.is_manual {
            let needs = self.needs();
            if disk.sectors < needs.boot + needs.system + 2 * MEBIBYTE {
                return Err("The disk is too small.".into());
            }
            self.show_person();
            return Ok(());
        }
        let is_same = self.editor.as_ref().is_some_and(|editor| editor.is_of(disk));
        if !is_same {
            self.editor = Some(Editor::new(disk, self.needs()));
        }
        self.show_parts();
        Ok(())
    }

    fn leave_parts(&mut self) -> Result<(), String> {
        let missing = self.editor.as_ref().and_then(|editor| {
            let mut missing = editor.missing();
            missing.find(|kind| *kind != Kind::Swap)
        });
        match missing {
            Some(Kind::Boot) => Err("Create a Boot partition too: the computer starts from it.".into()),
            Some(_) => Err("Create a HamixOS partition for the system and your files.".into()),
            None => {
                self.show_person();
                Ok(())
            }
        }
    }

    fn plan(&self) -> Option<Plan> {
        let disk = self.listing.disks.get(self.choices.disk?)?;
        let needs = self.needs();
        let room = disk.sectors.saturating_sub(needs.boot + needs.system);
        let layout = match &self.editor {
            Some(editor) if self.choices.is_manual => editor.layout(),
            _ => Layout::Whole {
                swap: match self.choices.with_swap {
                    true => usual_swap(room) / MEBIBYTE,
                    false => 0,
                },
            },
        };
        let answers = &self.answers;
        Some(Plan {
            disk: disk.number,
            layout,
            host: answers.host.clone(),
            person: Person {
                name: answers.name.clone(),
                password: answers.password.clone(),
            },
            disk_password: answers.is_encrypted.then(|| answers.disk_password.clone()),
        })
    }

    fn begin(&mut self) {
        let is_started = self.plan().is_some_and(|plan| self.engine.carry_out(&plan));
        if !is_started {
            self.fail(NO_ENGINE);
            return;
        }
        println!("nook-install: installing");
        let main = self.turn(4, "Restart", TITLES[4]);
        self.view = View::Working(WorkPage::build(self.window.ui(), main));
        self.window.ui().set_hidden(self.next, true);
        self.wait();
    }

    fn go_on(&mut self) {
        let left = match self.view {
            View::Disk(_) => self.leave_disks(),
            View::Parts(_) => self.leave_parts(),
            View::Person(_) => self.answers.check().map(|()| self.show_summary()),
            View::Summary(_) => {
                self.begin();
                Ok(())
            }
            View::Done => match self.engine.start("restart") {
                true => Ok(()),
                false => Err(NO_ENGINE.into()),
            },
            View::Failed => {
                self.look();
                Ok(())
            }
            View::Looking | View::Working(_) => Ok(()),
        };
        if let Err(problem) = left {
            self.tell(&problem);
        }
    }

    fn go_back(&mut self) {
        match self.view {
            View::Person(_) if self.choices.is_manual => self.show_parts(),
            View::Parts(_) | View::Person(_) => self.show_disks(),
            View::Summary(_) => self.show_person(),
            _ => {}
        }
    }

    pub fn respond(&mut self, response: Response) -> Next {
        match response {
            Response::Close if matches!(self.view, View::Working(_)) => {
                self.tell(BUSY);
                return Next::Continue;
            }
            Response::Close => return Next::Quit,
            Response::Clicked(id) if id == self.next => {
                self.go_on();
                return Next::Continue;
            }
            Response::Clicked(id) if id == self.back => {
                self.go_back();
                return Next::Continue;
            }
            _ => {}
        }
        let ui = self.window.ui();
        let is_taken = match &mut self.view {
            View::Disk(page) => page.respond(ui, &mut self.choices, &response),
            View::Parts(page) => {
                let editor = self.editor.as_mut();
                editor.is_some_and(|editor| page.respond(ui, editor, &response))
            }
            View::Person(page) => page.respond(ui, &mut self.answers, &response),
            View::Summary(page) => match response {
                Response::Toggled(id, is_on) if id == page.agree => {
                    ui.set_disabled(self.next, !is_on);
                    true
                }
                _ => false,
            },
            _ => false,
        };
        if is_taken {
            self.tell("");
            self.are_spots_due = matches!(
                response,
                Response::Clicked(_) | Response::Selected(_) | Response::Toggled(..)
            );
        } else if let (Response::Activated(_), View::Person(_)) = (response, &self.view) {
            self.go_on();
        }
        Next::Continue
    }

    pub fn refresh(&mut self) {
        if !self.engine.is_running() {
            return;
        }
        let ended = self.engine.ended();
        match (&self.view, ended) {
            (View::Looking, Some(Ended::Well)) => match engine::listing() {
                Some(listing) => {
                    self.choices.disk = listing.disks.iter().position(|disk| disk.state.is_usable());
                    self.listing = listing;
                    self.editor = None;
                    self.show_disks();
                }
                None => self.fail("The list of disks is damaged."),
            },
            (View::Working(_), Some(Ended::Well)) => self.finish(),
            (_, Some(Ended::Badly(reason))) => self.fail(&words::sentence(&reason)),
            (_, Some(Ended::Well)) => {}
            (View::Working(page), None) => {
                if let Progress::Running(permille, text) = engine::progress() {
                    page.show(self.window.ui(), permille, &text);
                    if self.told != text {
                        println!("nook-install: {text}");
                        self.told = text;
                    }
                }
                self.wait();
            }
            (_, None) => self.wait(),
        }
    }

    fn spots(&self) -> Vec<(String, NodeId)> {
        let mut spots = match &self.view {
            View::Disk(page) => page.spots(),
            View::Parts(page) => page.spots(),
            View::Person(page) => page.spots(),
            View::Summary(page) => Vec::from([("agree".to_string(), page.agree)]),
            _ => Vec::new(),
        };
        spots.push(("back".to_string(), self.back));
        spots.push(("next".to_string(), self.next));
        spots
    }

    pub fn redraw(&mut self) -> Result<(), WindowError> {
        self.window.redraw()?;
        if !core::mem::take(&mut self.are_spots_due) {
            return Ok(());
        }
        for (name, node) in self.spots() {
            let frame = self.window.frame_of(node);
            if frame.width == 0 || self.window.ui().is_hidden(node) {
                continue;
            }
            let at = self.window.on_screen(frame);
            let (x, y) = (at.x + at.width as i32 / 2, at.y + at.height as i32 / 2);
            println!("nook-install: {name} at {x},{y}");
        }
        println!("nook-install: page is shown");
        Ok(())
    }
}
