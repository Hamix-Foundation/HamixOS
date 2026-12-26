use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use hxproto::proc::{STDIN, STDOUT};
use hxproto::vfs;
use hxrt::ipc::Notification;
use hxrt::sync::Mutex;
use hxrt::thread;

const READ_BYTES: u32 = 256;
const LONGEST_LINE: usize = 1024;

pub struct Person {
    pub name: String,
    pub full_name: String,
}

pub enum News {
    Person(Person),
    Select(String),
    Ready,
    Refused(String),
    Accepted,
    Gone,
}

fn news_of(line: &str) -> Option<News> {
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    Some(match word {
        "user" => {
            let (name, full_name) = rest.split_once('\t').unwrap_or((rest, ""));
            News::Person(Person {
                name: name.into(),
                full_name: full_name.into(),
            })
        }
        "select" => News::Select(rest.into()),
        "ready" => News::Ready,
        "refused" => News::Refused(rest.into()),
        "accepted" => News::Accepted,
        _ => return None,
    })
}

fn listen(inbox: &Mutex<Vec<News>>, waker: Notification) {
    let mut pending = Vec::new();
    if let Some(input) = vfs::stream(STDIN) {
        while let Ok(part) = input.read(READ_BYTES) {
            if part.as_slice().is_empty() || pending.len() > LONGEST_LINE {
                break;
            }
            pending.extend_from_slice(part.as_slice());
            while let Some(end) = pending.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                let news = core::str::from_utf8(&line[..end]).ok().and_then(news_of);
                inbox.lock().extend(news);
            }
            waker.signal();
        }
    }
    inbox.lock().push(News::Gone);
    waker.signal();
}

pub struct Broker {
    inbox: Arc<Mutex<Vec<News>>>,
}

impl Broker {
    pub fn start(waker: Notification) -> Option<Self> {
        let inbox = Arc::new(Mutex::new(Vec::new()).ok()?);
        let shared = inbox.clone();
        thread::spawn(move || listen(&shared, waker)).ok()?;
        Some(Self { inbox })
    }

    pub fn news(&self) -> Vec<News> {
        core::mem::take(&mut *self.inbox.lock())
    }

    fn send(text: &str) -> bool {
        vfs::stream(STDOUT).is_some_and(|out| out.write_all(text.as_bytes()).is_ok())
    }

    pub fn log_in(name: &str, password: &str) -> bool {
        Self::send(&format!("login {name}\n{password}\n"))
    }

    pub fn shut_down() -> bool {
        Self::send("power off\n")
    }

    pub fn restart() -> bool {
        Self::send("power restart\n")
    }
}
