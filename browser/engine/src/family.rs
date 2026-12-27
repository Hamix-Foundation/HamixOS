use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use hxweb_wire::Url;

use crate::page::next_number;

const MAX_WINDOWS: usize = 24;
const MAX_DEPTH: usize = 5;
const MAX_PORTS: usize = 4096;
const MAX_LETTERS: usize = 4096;
const MAX_LETTER: usize = 32 << 20;

pub enum Letter {
    Message {
        to: u32,
        from: u32,
        origin: String,
        wanted: String,
        data: String,
    },
    Port {
        to: u32,
        data: String,
    },
    Go {
        to: u32,
        url: Url,
    },
}

#[derive(Default)]
struct Member {
    parent: Option<u32>,
    name: String,
    is_worker: bool,
}

#[derive(Clone, Copy)]
struct Port {
    owner: u32,
    peer: u32,
}

#[derive(Default)]
pub struct Family {
    ports: BTreeMap<u32, Port>,
    members: BTreeMap<u32, Member>,
    letters: VecDeque<Letter>,
}

pub type Kin = Rc<RefCell<Family>>;

impl Family {
    pub fn add(&mut self, window: u32, parent: Option<u32>, name: &str) -> bool {
        let depth = parent.map_or(0, |p| self.lineage(p).len());
        let fits = self.members.len() < MAX_WINDOWS && depth < MAX_DEPTH;
        if fits {
            let name = name.into();
            let member = Member {
                parent,
                name,
                is_worker: false,
            };
            self.members.insert(window, member);
        }
        fits
    }

    pub fn add_worker(&mut self, window: u32, parent: u32) -> bool {
        let is_added = self.add(window, Some(parent), "");
        if let Some(member) = self.members.get_mut(&window) {
            member.is_worker = true;
        }
        is_added
    }

    pub fn remove(&mut self, window: u32) {
        let all = self.members.iter();
        let below: Vec<u32> = all
            .filter(|(_, m)| m.parent == Some(window))
            .map(|(id, _)| *id)
            .collect();
        for child in below {
            self.remove(child);
        }
        self.ports.retain(|_, p| p.owner != window);
        self.members.remove(&window);
    }

    pub fn rename(&mut self, window: u32, name: &str) {
        if let Some(member) = self.members.get_mut(&window) {
            member.name = name.into();
        }
    }

    pub fn name(&self, window: u32) -> &str {
        self.members.get(&window).map_or("", |m| &m.name)
    }

    pub fn has(&self, window: u32) -> bool {
        self.members.contains_key(&window)
    }

    pub fn parent(&self, window: u32) -> Option<u32> {
        self.members.get(&window)?.parent
    }

    pub fn lineage(&self, window: u32) -> Vec<u32> {
        std::iter::successors(Some(window), |w| self.parent(*w)).collect()
    }

    pub fn top(&self, window: u32) -> u32 {
        self.lineage(window).last().copied().unwrap_or(window)
    }

    pub fn children(&self, window: u32) -> Vec<u32> {
        let all = self.members.iter();
        all.filter(|(_, m)| m.parent == Some(window) && !m.is_worker)
            .map(|(id, _)| *id)
            .collect()
    }

    pub fn named(&self, window: u32, name: &str) -> Option<u32> {
        let mut children = self.children(window).into_iter();
        children.find(|c| self.name(*c) == name)
    }

    pub fn pair(&mut self, owner: u32) -> Option<(u32, u32)> {
        if self.ports.len() >= MAX_PORTS {
            return None;
        }
        let (first, second) = (next_number(), next_number());
        self.ports.insert(first, Port { owner, peer: second });
        self.ports.insert(second, Port { owner, peer: first });
        Some((first, second))
    }

    pub fn hand_over(&mut self, port: u32, from: u32, to: u32) {
        if let Some(port) = self.ports.get_mut(&port).filter(|p| p.owner == from) {
            port.owner = to;
        }
    }

    pub fn owner(&self, port: u32) -> Option<u32> {
        self.ports.get(&port).map(|p| p.owner)
    }

    pub fn far_owner(&self, port: u32, from: u32) -> Option<(u32, u32)> {
        let peer = self.ports.get(&port).filter(|p| p.owner == from)?.peer;
        Some((peer, self.owner(peer)?))
    }

    pub fn shut(&mut self, port: u32, owner: u32) {
        if self.owner(port) == Some(owner) {
            self.ports.remove(&port);
        }
    }

    pub fn post(&mut self, letter: Letter) {
        let size = match &letter {
            Letter::Message { data, .. } | Letter::Port { data, .. } => data.len(),
            Letter::Go { .. } => 0,
        };
        if self.letters.len() < MAX_LETTERS && size < MAX_LETTER {
            self.letters.push_back(letter);
        }
    }

    pub fn forget_letters(&mut self, window: u32) {
        let ports = &self.ports;
        self.letters.retain(|letter| match letter {
            Letter::Message { from, .. } => *from != window,
            Letter::Port { to, .. } => ports.values().all(|p| p.owner != window || p.peer != *to),
            Letter::Go { .. } => true,
        });
    }

    pub fn take_letters(&mut self) -> VecDeque<Letter> {
        std::mem::take(&mut self.letters)
    }
}
