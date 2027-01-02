use alloc::string::{String, ToString};
use alloc::vec::Vec;

use hxinstall_plan::{LISTING_FILE, Listing, PROGRAM, PROGRESS_FILE, Plan};
use hxproto::proc::EXITED;
use hxproto::vfs;
use hxrt::println;
use nook_ui::app::{read_file, vfs_root};
use nook_ui::session::{Child, Launch, Session};

const NO_REASON: &str = "the installer stopped without a reason";

pub enum Progress {
    Running(u32, String),
    Starting,
}

pub enum Ended {
    Well,
    Badly(String),
}

pub struct Engine {
    session: Option<Session>,
    running: Vec<Child>,
}

fn reason() -> String {
    let text = read_file(PROGRESS_FILE).unwrap_or_default();
    let failed = text.trim().strip_prefix("failed ");
    failed.unwrap_or(NO_REASON).to_string()
}

pub fn listing() -> Option<Listing> {
    Listing::parse(&read_file(LISTING_FILE)?)
}

pub fn progress() -> Progress {
    let text = read_file(PROGRESS_FILE).unwrap_or_default();
    let shown = text.trim().split_once(' ');
    match shown.and_then(|(permille, words)| Some((permille.parse().ok()?, words))) {
        Some((permille, words)) => Progress::Running(permille, words.to_string()),
        None => Progress::Starting,
    }
}

impl Engine {
    pub fn connect() -> Self {
        Self {
            session: Session::connect(),
            running: Vec::new(),
        }
    }

    pub fn is_running(&self) -> bool {
        !self.running.is_empty()
    }

    fn spawn(&mut self, word: &str, input: Option<usize>) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        let started = session.spawn(&Launch {
            path: PROGRAM,
            argv: &[String::from("hxinstall"), String::from(word)],
            environment: &session.environment(&[]),
            directory: None,
            stdio: [input, None, None],
        });
        match started {
            Ok(child) => {
                self.running.push(child);
                true
            }
            Err(e) => {
                println!("nook-install: cannot start {PROGRAM} {word}: {e:?}");
                false
            }
        }
    }

    pub fn start(&mut self, word: &str) -> bool {
        self.spawn(word, None)
    }

    pub fn carry_out(&mut self, plan: &Plan) -> bool {
        let pipe = vfs_root().and_then(|root| root.pipe().ok());
        let Some((reader, writer)) = pipe else {
            return false;
        };
        let (Ok(reader), Ok(writer)) = (vfs::handle(reader), vfs::handle(writer)) else {
            return false;
        };
        let is_sent = writer.write_all(plan.render().as_bytes()).is_ok();
        let _ = writer.release();
        let is_started = is_sent && self.spawn("run", Some(reader.endpoint().0));
        match self.running.last_mut().filter(|_| is_started) {
            Some(child) => child.lend(reader),
            None => {
                let _ = reader.release();
            }
        }
        is_started
    }

    pub fn ended(&mut self) -> Option<Ended> {
        let exit = self.session.as_ref()?.reap(&mut self.running).pop()?;
        Some(match exit.how == EXITED && exit.code == 0 {
            true => Ended::Well,
            false => Ended::Badly(reason()),
        })
    }
}
