use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxproto::proc::EXITED;
use hxproto::vfs;
use hxrt::println;
use nook_ui::app::{ACCEPTED, AppWindow, Prompt, read_file, vfs_root};
use nook_ui::session::{Child, Launch, Session};
use nook_ui::{NodeId, Response, Spec, Ui};

use super::rows;

const MODE_FILE: &str = "/etc/login-mode";
const CHANGER: &str = "/bin/loginmode";
const NOTE: &str = "Takes effect the next time the system starts. Only an administrator can change it.";
const ASK_PASSWORD: u32 = 1;
const QUESTION: &str = "Type your password to change how you log in.";
const CHECKING: &str = "Checking…";
const SAVED: &str = "Saved. It will be used from the next start.";
const REFUSED: &str = "Not changed: the password is wrong or you are not an administrator.";
const FAILED: &str = "Could not change the login mode.";

struct Mode {
    name: &'static str,
    title: &'static str,
    hint: &'static str,
}

const MODES: [Mode; 3] = [
    Mode {
        name: "graphical",
        title: "Login screen",
        hint: "Choose a user and type the password in a window",
    },
    Mode {
        name: "console",
        title: "Console, then the desktop",
        hint: "Type the name and password in the console, the desktop starts after that",
    },
    Mode {
        name: "text",
        title: "Console only",
        hint: "The desktop does not start",
    },
];

pub struct LoginPage {
    choices: Vec<NodeId>,
    saved: usize,
    chosen: usize,
    status: NodeId,
    session: Option<Session>,
    running: Vec<Child>,
}

fn saved_mode() -> usize {
    let name = read_file(MODE_FILE).unwrap_or_default();
    MODES.iter().position(|mode| mode.name == name.trim()).unwrap_or(0)
}

impl LoginPage {
    pub fn build(ui: &mut Ui, page: NodeId) -> Self {
        ui.add(page, Spec::label(NOTE).class("hint").wrap());
        let list = rows::section(ui, page, "How to log in");
        let saved = saved_mode();
        let choices = MODES
            .iter()
            .enumerate()
            .map(|(index, mode)| ui.add_radio_row(list, mode.title, mode.hint, index == saved))
            .collect();
        let status = ui.add(page, Spec::label("").class("hint").wrap());
        Self {
            choices,
            saved,
            chosen: saved,
            status,
            session: Session::connect(),
            running: Vec::new(),
        }
    }

    pub fn is_waiting(&self) -> bool {
        !self.running.is_empty()
    }

    pub fn spots(&self) -> Vec<(String, NodeId)> {
        let modes = MODES.iter().zip(&self.choices);
        modes
            .map(|(mode, &node)| (format!("login {}", mode.name), node))
            .collect()
    }

    fn choose(&mut self, ui: &mut Ui, index: usize) {
        self.chosen = index;
        for (i, &choice) in self.choices.iter().enumerate() {
            ui.set_checked(choice, i == index);
        }
    }

    pub fn refresh(&mut self, ui: &mut Ui) {
        let Some(session) = self.session.as_ref().filter(|_| !self.running.is_empty()) else {
            return;
        };
        let mut outcome = None;
        for exit in session.reap(&mut self.running) {
            let is_saved = exit.how == EXITED && exit.code == 0;
            let message = match (exit.how == EXITED, exit.code) {
                (true, 0) => SAVED,
                (true, _) => REFUSED,
                _ => FAILED,
            };
            println!("nook-settings: login mode changer ended with {}", exit.code);
            ui.set_text(self.status, message);
            outcome = Some(is_saved);
        }
        match outcome {
            Some(true) => self.saved = self.chosen,
            Some(false) => self.choose(ui, self.saved),
            None => {}
        }
    }

    fn start(&self, password: &str) -> Option<Child> {
        let session = self.session.as_ref()?;
        let (reader, writer) = vfs_root()?.pipe().ok()?;
        let (reader, writer) = (vfs::handle(reader).ok()?, vfs::handle(writer).ok()?);
        let sent = writer.write_all(format!("{password}\n").as_bytes()).is_ok();
        let _ = writer.release();
        let argv = [String::from("loginmode"), String::from(MODES[self.chosen].name)];
        let started = sent.then(|| {
            session.spawn(&Launch {
                path: CHANGER,
                argv: &argv,
                environment: &session.environment(&[]),
                directory: None,
                stdio: [Some(reader.endpoint().0), None, None],
            })
        });
        match started {
            Some(Ok(mut child)) => {
                child.lend(reader);
                Some(child)
            }
            _ => {
                let _ = reader.release();
                None
            }
        }
    }

    fn ask_password(&mut self, window: &mut AppWindow) {
        let prompt = Prompt {
            title: "Change login mode",
            text: QUESTION,
            placeholder: "Your password",
            accept: "Change",
            masked: true,
        };
        if let Err(e) = window.prompt(ASK_PASSWORD, &prompt) {
            println!("nook-settings: cannot ask for the password: {e:?}");
            self.choose(window.ui(), self.saved);
            return;
        }
        for (name, at) in ["password", "cancel", "change"].iter().zip(window.dialog_spots()) {
            println!(
                "nook-settings: login {name} at {},{}",
                at.x + at.width as i32 / 2,
                at.y + at.height as i32 / 2
            );
        }
    }

    fn apply(&mut self, ui: &mut Ui, password: &str) {
        self.running.extend(self.start(password));
        let message = if self.is_waiting() { CHECKING } else { FAILED };
        ui.set_text(self.status, message);
        if !self.is_waiting() {
            self.choose(ui, self.saved);
        }
    }

    pub fn respond(&mut self, window: &mut AppWindow, response: Response) -> bool {
        match response {
            Response::Toggled(id, true) => {
                let Some(index) = self.choices.iter().position(|&choice| choice == id) else {
                    return false;
                };
                match (self.is_waiting(), index == self.saved) {
                    (true, _) => self.choose(window.ui(), self.chosen),
                    (false, true) => self.chosen = index,
                    (false, false) => {
                        self.chosen = index;
                        self.ask_password(window);
                    }
                }
                true
            }
            Response::Dialog(ASK_PASSWORD, answer) => {
                match (answer, window.take_typed()) {
                    (ACCEPTED, Some(password)) => self.apply(window.ui(), &password),
                    _ => self.choose(window.ui(), self.saved),
                }
                true
            }
            _ => false,
        }
    }
}
