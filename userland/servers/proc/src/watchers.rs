use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use hxrt::ipc::Notification;
use hxrt::space;
use hxrt::sys::abi::CPtr;

const WATCHERS_PER_PROCESS: usize = 64;

struct Watcher {
    owner: u64,
    waiter: u64,
    signal: CPtr,
}

impl Watcher {
    fn discard(self) {
        let _ = space::destroy(self.signal);
    }
}

pub struct ExitWatchers {
    waiting: BTreeMap<u64, Vec<Watcher>>,
}

impl ExitWatchers {
    pub const fn new() -> Self {
        Self {
            waiting: BTreeMap::new(),
        }
    }

    pub fn add(&mut self, pid: u64, owner: u64, waiter: u64, signal: CPtr) -> bool {
        let watcher = Watcher { owner, waiter, signal };
        let list = self.waiting.entry(pid).or_default();
        if let Some(known) = list.iter_mut().find(|w| (w.owner, w.waiter) == (owner, waiter)) {
            core::mem::replace(known, watcher).discard();
            return true;
        }
        if list.len() >= WATCHERS_PER_PROCESS {
            watcher.discard();
            return false;
        }
        list.push(watcher);
        true
    }

    pub fn ended(&mut self, pid: u64) {
        for watcher in self.waiting.remove(&pid).unwrap_or_default() {
            Notification(watcher.signal).signal();
            watcher.discard();
        }
        for list in self.waiting.values_mut() {
            for left in list.extract_if(.., |w| w.owner == pid) {
                left.discard();
            }
        }
        self.waiting.retain(|_, list| !list.is_empty());
    }
}
