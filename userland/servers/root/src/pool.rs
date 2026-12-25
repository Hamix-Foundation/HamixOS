use alloc::vec::Vec;

use hxrt::space;
use hxrt::sys::abi::{CPtr, Error, ObjectType};
use hxrt::sys::invoke::cnode_revoke;

const CPTR_DEPTH: usize = usize::BITS as usize;
pub const MIN_BITS: u8 = 12;
const MIN_ROOT_BITS: u8 = 21;
const MAX_ROOT_BITS: u8 = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockId(usize);

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Free,
    Used,
    Split(usize, usize),
}

struct Node {
    cap: CPtr,
    bits: u8,
    parent: Option<usize>,
    state: State,
}

pub struct Pool {
    nodes: Vec<Option<Node>>,
    vacant: Vec<usize>,
    total: usize,
    free: usize,
    roots: usize,
}

const fn bytes(bits: u8) -> usize {
    1 << bits
}

impl Pool {
    pub const fn new() -> Self {
        Self {
            nodes: Vec::new(),
            vacant: Vec::new(),
            total: 0,
            free: 0,
            roots: 0,
        }
    }

    pub fn fill(&mut self, mut budget: usize) {
        for bits in (MIN_ROOT_BITS..=MAX_ROOT_BITS).rev() {
            while budget >= bytes(bits) {
                let Ok(cap) = space::create(ObjectType::Untyped, bits as usize) else {
                    break;
                };
                self.insert(Node {
                    cap,
                    bits,
                    parent: None,
                    state: State::Free,
                });
                self.total += bytes(bits);
                self.free += bytes(bits);
                self.roots += 1;
                budget -= bytes(bits);
            }
        }
    }

    pub fn adopt(&mut self, cap: CPtr, bits: u8) {
        self.insert(Node {
            cap,
            bits,
            parent: None,
            state: State::Free,
        });
        self.total += bytes(bits);
        self.free += bytes(bits);
        self.roots += 1;
    }

    pub fn total_bytes(&self) -> usize {
        self.total
    }

    pub fn free_bytes(&self) -> usize {
        self.free
    }

    pub fn is_whole(&self) -> bool {
        self.free == self.total && self.nodes.len() - self.vacant.len() == self.roots
    }

    pub fn cap(&self, id: BlockId) -> CPtr {
        self.node(id.0).cap
    }

    pub fn alloc(&mut self, bits: u8) -> Result<BlockId, Error> {
        let bits = bits.max(MIN_BITS);
        let mut index = self
            .live()
            .filter(|(_, n)| n.state == State::Free && n.bits >= bits)
            .min_by_key(|(_, n)| n.bits)
            .map(|(i, _)| i)
            .ok_or(Error::NotEnoughMemory)?;
        while self.node(index).bits > bits {
            index = self.split(index)?;
        }
        self.node_mut(index).state = State::Used;
        self.free -= bytes(bits);
        Ok(BlockId(index))
    }

    pub fn release(&mut self, id: BlockId) -> Result<(), Error> {
        let node = self.node(id.0);
        if node.state != State::Used {
            return Err(Error::IllegalOperation);
        }
        cnode_revoke(space::cnode(), node.cap, CPTR_DEPTH)?;
        let size = bytes(node.bits);
        self.node_mut(id.0).state = State::Free;
        self.free += size;
        self.merge(id.0)
    }

    fn split(&mut self, index: usize) -> Result<usize, Error> {
        let (cap, bits) = (self.node(index).cap, self.node(index).bits - 1);
        let mut halves = [0; 2];
        for (i, half) in halves.iter_mut().enumerate() {
            let created = space::alloc_slot().and_then(|slot| {
                space::retype(cap, ObjectType::Untyped, bits as usize, slot)
                    .map(|()| slot)
                    .inspect_err(|_| space::free_slot(slot))
            });
            match created {
                Ok(slot) => *half = slot,
                Err(e) => {
                    halves[..i].iter().for_each(|&s| {
                        let _ = space::destroy(s);
                    });
                    return Err(e);
                }
            }
        }
        let [a, b] = halves.map(|cap| {
            self.insert(Node {
                cap,
                bits,
                parent: Some(index),
                state: State::Free,
            })
        });
        self.node_mut(index).state = State::Split(a, b);
        Ok(a)
    }

    fn merge(&mut self, mut index: usize) -> Result<(), Error> {
        while let Some(parent) = self.node(index).parent {
            let State::Split(a, b) = self.node(parent).state else {
                return Err(Error::IllegalOperation);
            };
            if self.node(a).state != State::Free || self.node(b).state != State::Free {
                return Ok(());
            }
            for half in [a, b] {
                space::destroy(self.node(half).cap)?;
                self.nodes[half] = None;
                self.vacant.push(half);
            }
            self.node_mut(parent).state = State::Free;
            index = parent;
        }
        Ok(())
    }

    fn insert(&mut self, node: Node) -> usize {
        match self.vacant.pop() {
            Some(i) => {
                self.nodes[i] = Some(node);
                i
            }
            None => {
                self.nodes.push(Some(node));
                self.nodes.len() - 1
            }
        }
    }

    fn live(&self) -> impl Iterator<Item = (usize, &Node)> {
        self.nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| n.as_ref().map(|n| (i, n)))
    }

    fn node(&self, index: usize) -> &Node {
        match &self.nodes[index] {
            Some(n) => n,
            None => hxrt::abort(),
        }
    }

    fn node_mut(&mut self, index: usize) -> &mut Node {
        match &mut self.nodes[index] {
            Some(n) => n,
            None => hxrt::abort(),
        }
    }
}

impl hxspawn::Memory for Pool {
    type Block = BlockId;

    fn alloc(&mut self, bits: u8) -> Result<BlockId, Error> {
        Pool::alloc(self, bits)
    }

    fn cap(&self, block: BlockId) -> CPtr {
        Pool::cap(self, block)
    }

    fn release(&mut self, block: BlockId) -> Result<(), Error> {
        Pool::release(self, block)
    }
}
