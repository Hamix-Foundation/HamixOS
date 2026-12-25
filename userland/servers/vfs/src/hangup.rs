use alloc::collections::VecDeque;
use alloc::sync::Arc;

use hxproto::proc::{self, signal::SIGHUP};
use hxrt::ipc::{Endpoint, Notification};
use hxrt::space;
use hxrt::sync::Mutex;
use hxrt::sys::abi::CPtr;

struct Hangup {
    signaler: CPtr,
    group: u64,
}

pub struct Hangups {
    queue: Arc<Mutex<VecDeque<Hangup>>>,
    wake: Notification,
}

fn deliver(hangup: Hangup) {
    if hangup.group != 0 {
        let _ = proc::Client::adopt(Endpoint(hangup.signaler)).signal_group(hangup.group, SIGHUP);
    }
    let _ = space::destroy(hangup.signaler);
}

impl Hangups {
    pub fn start() -> Option<Self> {
        let queue = Arc::new(Mutex::new(VecDeque::new()).ok()?);
        let wake = Notification::new().ok()?;
        let shared = queue.clone();
        hxrt::thread::spawn(move || {
            loop {
                wake.wait();
                let pending: VecDeque<Hangup> = core::mem::take(&mut *shared.lock());
                pending.into_iter().for_each(deliver);
            }
        })
        .ok()?;
        Some(Self { queue, wake })
    }

    pub fn send(&self, signaler: CPtr, group: u64) {
        self.queue.lock().push_back(Hangup { signaler, group });
        self.wake.signal();
    }
}
