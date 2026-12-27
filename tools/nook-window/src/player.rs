use std::io::{self, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command as Program, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use hxweb_wire::{Hardware, MAX_MESSAGE, Notice, Order};

use crate::Event;

#[derive(Clone, Copy)]
pub enum Helper {
    Media,
    Gpu,
}

pub struct Player {
    child: Child,
    input: Mutex<ChildStdin>,
    notices: Arc<Mutex<Vec<Notice>>>,
}

fn program(helper: Helper) -> Option<PathBuf> {
    let (name, variable) = match helper {
        Helper::Media => ("nook-media", "NOOK_MEDIA"),
        Helper::Gpu => ("nook-gpu", "NOOK_GPU"),
    };
    let beside = || Some(std::env::current_exe().ok()?.with_file_name(name));
    let path = std::env::var_os(variable).map(PathBuf::from).or_else(beside)?;
    path.is_file().then_some(path)
}

fn start(helper: Helper) -> Option<Child> {
    Program::new(program(helper)?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .ok()
}

fn read_notice(source: &mut impl Read) -> io::Result<Notice> {
    let mut length = [0; 4];
    source.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_MESSAGE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::with_capacity(length);
    source.take(length as u64).read_to_end(&mut bytes)?;
    Notice::decode(&bytes).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

pub fn hardware() -> Option<Hardware> {
    static KNOWN: OnceLock<Option<Hardware>> = OnceLock::new();
    *KNOWN.get_or_init(|| {
        let mut child = start(Helper::Media)?;
        drop(child.stdin.take());
        let notice = read_notice(&mut child.stdout.take()?).ok();
        let _ = child.wait();
        match notice {
            Some(Notice::Able { hard }) => Some(hard),
            _ => None,
        }
    })
}

fn keep(notices: &mut Vec<Notice>, new: Notice) {
    if let Notice::Frame { film, .. } = &new {
        let is_older = |n: &Notice| matches!(n, Notice::Frame { film: other, .. } if other == film);
        notices.retain(|n| !is_older(n));
    }
    notices.push(new);
}

impl Player {
    pub fn start(helper: Helper, events: Sender<Event>) -> Option<Self> {
        let mut child = start(helper)?;
        let (input, output) = (child.stdin.take()?, child.stdout.take()?);
        let notices = Arc::new(Mutex::new(Vec::new()));
        let filled = notices.clone();
        std::thread::spawn(move || {
            let mut output = BufReader::new(output);
            while let Ok(notice) = read_notice(&mut output) {
                keep(&mut filled.lock().unwrap_or_else(PoisonError::into_inner), notice);
                if events.send(Event::Page).is_err() {
                    return;
                }
            }
        });
        Some(Self {
            child,
            input: Mutex::new(input),
            notices,
        })
    }

    pub fn play(&self, order: &Order) -> io::Result<()> {
        let bytes = order.encode();
        let mut input = self.input.lock().unwrap_or_else(PoisonError::into_inner);
        input.write_all(&(bytes.len() as u32).to_le_bytes())?;
        input.write_all(&bytes)
    }

    pub fn take_notices(&self) -> Vec<Notice> {
        std::mem::take(&mut self.notices.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
