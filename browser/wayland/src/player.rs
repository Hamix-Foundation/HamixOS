use std::io;
use std::process::{Child, Command as Program, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use hxweb_wire::{Hardware, Notice, Order};

use crate::Event;
use crate::host::{Helper, Host};
use crate::pipes::{read_all, read_frame, widen, write_all};

pub struct Player {
    child: Child,
    orders: Sender<Order>,
    notices: Arc<Mutex<Vec<Notice>>>,
    is_lost: Arc<AtomicBool>,
}

fn start(host: Host, helper: Helper) -> Option<Child> {
    Program::new((host.helper)(helper)?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .ok()
}

pub fn hardware(host: Host) -> Option<Hardware> {
    static KNOWN: OnceLock<Option<Hardware>> = OnceLock::new();
    *KNOWN.get_or_init(|| {
        let mut child = start(host, Helper::Media)?;
        drop(child.stdin.take());
        let notice = read_frame(&mut child.stdout.take()?).ok();
        let _ = child.wait();
        match Notice::decode(&notice?) {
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
    pub fn start(host: Host, helper: Helper, events: Sender<Event>) -> io::Result<Self> {
        let broken = || io::Error::from(io::ErrorKind::NotFound);
        let mut child = start(host, helper).ok_or_else(broken)?;
        let input = child.stdin.take().ok_or_else(broken)?;
        let output = child.stdout.take().ok_or_else(broken)?;
        widen(&input);
        widen(&output);
        let (orders, waiting) = mpsc::channel();
        let notices = Arc::new(Mutex::new(Vec::new()));
        let is_lost = Arc::new(AtomicBool::new(false));
        let (filled, lost) = (notices.clone(), is_lost.clone());
        std::thread::Builder::new().spawn(move || write_all(input, &waiting, Order::encode))?;
        std::thread::Builder::new().spawn(move || {
            read_all(output, Notice::decode, |notice| {
                keep(&mut filled.lock().unwrap_or_else(PoisonError::into_inner), notice);
                events.send(Event::Page).is_ok()
            });
            lost.store(true, Ordering::Release);
            let _ = events.send(Event::Page);
        })?;
        Ok(Self {
            child,
            orders,
            notices,
            is_lost,
        })
    }

    pub fn play(&self, order: Order) {
        let _ = self.orders.send(order);
    }

    pub fn is_lost(&self) -> bool {
        self.is_lost.load(Ordering::Acquire)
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
