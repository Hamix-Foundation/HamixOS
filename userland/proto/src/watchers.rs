use alloc::collections::VecDeque;

use hxrt::sys::abi::CPtr;

use crate::genuine::same_object;

const LIMIT: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Watcher {
    pub owner: usize,
    pub cap: CPtr,
}

impl Watcher {
    pub fn wake(self) {
        hxrt::sys::signal(self.cap);
        self.discard();
    }

    pub fn discard(self) {
        let _ = hxrt::space::destroy(self.cap);
    }

    fn renews(&self, earlier: &Self) -> bool {
        self.owner == earlier.owner && same_object(self.cap, earlier.cap)
    }
}

#[derive(Default)]
pub struct Watchers(VecDeque<Watcher>);

impl Watchers {
    pub const fn new() -> Self {
        Self(VecDeque::new())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn add(&mut self, watcher: Watcher) {
        if self.0.len() == LIMIT {
            self.drop_absent();
        }
        if let Some(at) = self.0.iter().position(|earlier| watcher.renews(earlier)) {
            self.0.remove(at).into_iter().for_each(Watcher::discard);
        } else if self.0.len() == LIMIT {
            self.0.pop_front().into_iter().for_each(Watcher::wake);
        }
        self.0.push_back(watcher);
    }

    pub fn signal_all(&self) {
        self.0.iter().for_each(|watcher| hxrt::sys::signal(watcher.cap));
    }

    fn drop_absent(&mut self) {
        self.0.retain(|watcher| {
            let present = hxrt::space::is_present(watcher.cap);
            if !present {
                watcher.discard();
            }
            present
        });
    }

    pub fn wake_all(&mut self) {
        self.0.drain(..).for_each(Watcher::wake);
    }

    pub fn discard_all(&mut self) {
        self.0.drain(..).for_each(Watcher::discard);
    }
}
