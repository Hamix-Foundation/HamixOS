use alloc::vec::Vec;

use hxproto::vfs::{Error, NODE_EVENTS};
use hxproto::watchers::{Watcher, Watchers};

use crate::handles::Event;
use crate::namespace::Vnode;
use crate::share::has_share;

const WATCHED_LIMIT: usize = 4096;
const KINDS: usize = NODE_EVENTS.count_ones() as usize;

struct Watched {
    node: Vnode,
    uid: u32,
    descriptions: Vec<usize>,
    happened: [u64; KINDS],
    watchers: Watchers,
}

impl Watched {
    fn since(&self, stamp: u64) -> u16 {
        self.happened
            .iter()
            .enumerate()
            .filter(|&(_, &at)| at > stamp)
            .fold(0, |events, (kind, _)| events | 1 << kind)
    }
}

pub struct Changes {
    stamp: u64,
    watched: Vec<Watched>,
}

impl Changes {
    pub const fn new() -> Self {
        Self {
            stamp: 1,
            watched: Vec::new(),
        }
    }

    pub fn is_watched(&self, node: Vnode) -> bool {
        self.watched.iter().any(|w| w.node == node)
    }

    pub fn note(&mut self, node: Vnode, events: u16) {
        let Some(watched) = self.watched.iter_mut().find(|w| w.node == node) else {
            return;
        };
        self.stamp += 1;
        for (kind, at) in watched.happened.iter_mut().enumerate() {
            if events & 1 << kind != 0 {
                *at = self.stamp;
            }
        }
        watched.watchers.wake_all();
    }

    fn entry(&mut self, node: Vnode, uid: u32) -> Result<&mut Watched, Error> {
        let at = match self.watched.iter().position(|w| w.node == node) {
            Some(at) => at,
            None => {
                let holders = self.watched.iter().map(|w| w.uid);
                let has_room = self.watched.len() < WATCHED_LIMIT && has_share(holders, uid, WATCHED_LIMIT);
                if !has_room || self.watched.try_reserve(1).is_err() {
                    return Err(Error::NoMemory);
                }
                self.watched.push(Watched {
                    node,
                    uid,
                    descriptions: Vec::new(),
                    happened: [0; KINDS],
                    watchers: Watchers::new(),
                });
                self.watched.len() - 1
            }
        };
        Ok(&mut self.watched[at])
    }

    pub fn poll(
        &mut self,
        (node, description): (Vnode, usize),
        uid: u32,
        since: u64,
        wanted: u16,
        watcher: Option<Watcher>,
    ) -> Result<(u64, u16), Error> {
        let stamp = self.stamp;
        let watched = match self.entry(node, uid) {
            Ok(watched) => watched,
            Err(e) => {
                watcher.into_iter().for_each(Watcher::discard);
                return Err(e);
            }
        };
        if !watched.descriptions.contains(&description) {
            watched.descriptions.push(description);
        }
        let events = match since {
            0 => 0,
            since => watched.since(since) & wanted,
        };
        match watcher {
            Some(w) if events == 0 && since != 0 => watched.watchers.add(w),
            Some(w) => w.discard(),
            None => {}
        }
        Ok((stamp, events))
    }

    pub fn settle(&mut self, events: &[Event]) {
        if self.watched.is_empty() {
            return;
        }
        for event in events {
            if let Event::DescriptionFreed(freed) = event {
                self.watched
                    .iter_mut()
                    .for_each(|w| w.descriptions.retain(|description| description != freed));
            }
        }
        self.watched
            .iter_mut()
            .filter(|w| w.descriptions.is_empty())
            .for_each(|w| w.watchers.discard_all());
        self.watched.retain(|w| !w.descriptions.is_empty());
    }
}
