use alloc::vec::Vec;

use hxproto::{Cap, root};
use hxrt::space;
use hxrt::sys::abi::{CPtr, Error, ObjectType};
use hxrt::sys::invoke::cnode_revoke;

const CPTR_DEPTH: usize = usize::BITS as usize;
const CHUNK_BITS: u8 = 23;
const KEPT_CHUNKS: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block(usize);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Free,
    Taken,
    Split([usize; 2]),
}

#[derive(Clone, Copy)]
struct Node {
    cap: CPtr,
    bits: u8,
    parent: Option<usize>,
    loan: u64,
    using: Use,
}

pub struct Blocks {
    root: root::Client,
    nodes: Vec<Option<Node>>,
    vacant: Vec<usize>,
    next_loan: u64,
}

impl Blocks {
    pub fn system_usage(&self) -> Option<root::Usage> {
        self.root.system_usage().ok()
    }

    pub fn free_bytes(&self) -> usize {
        let unclaimed = self
            .system_usage()
            .map_or(0, |usage| usage.limit.saturating_sub(usage.used) as usize);
        let kept = self
            .live()
            .filter(|(_, n)| n.using == Use::Free)
            .map(|(_, n)| 1usize << n.bits);
        kept.sum::<usize>().saturating_add(unclaimed)
    }

    pub fn server(&self, index: u32) -> Option<root::ServerInfo> {
        self.root.server(index).ok().flatten()
    }

    pub fn processor(&self) -> Option<root::Processor> {
        self.root.processor().ok()
    }

    pub fn new(root: root::Client) -> Self {
        Self {
            root,
            nodes: Vec::new(),
            vacant: Vec::new(),
            next_loan: 1,
        }
    }

    pub fn all_free(&self) -> bool {
        self.in_use() == 0
    }

    pub fn in_use(&self) -> usize {
        self.live().filter(|(_, n)| n.using == Use::Taken).count()
    }

    fn live(&self) -> impl Iterator<Item = (usize, &Node)> {
        self.nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| n.as_ref().map(|n| (i, n)))
    }

    fn node(&self, index: usize) -> Result<Node, Error> {
        self.nodes.get(index).copied().flatten().ok_or(Error::InvalidArgument)
    }

    fn set_use(&mut self, index: usize, using: Use) {
        if let Some(Some(n)) = self.nodes.get_mut(index) {
            n.using = using;
        }
    }

    fn insert(&mut self, node: Node) -> Result<usize, Error> {
        if let Some(index) = self.vacant.pop() {
            self.nodes[index] = Some(node);
            return Ok(index);
        }
        self.nodes.try_reserve(1).map_err(|_| Error::NotEnoughMemory)?;
        self.nodes.push(Some(node));
        Ok(self.nodes.len() - 1)
    }

    fn remove(&mut self, index: usize) {
        if let Some(n) = self.nodes.get_mut(index).and_then(Option::take) {
            let _ = space::destroy(n.cap);
            self.vacant.push(index);
        }
    }

    fn free_fitting(&self, bits: u8, largest: u8) -> Option<usize> {
        self.live()
            .filter(|(_, n)| n.using == Use::Free && n.bits >= bits && n.bits <= largest)
            .min_by_key(|(_, n)| n.bits)
            .map(|(i, _)| i)
    }

    fn place(&mut self, bits: u8) -> Result<usize, Error> {
        if let Some(i) = self.free_fitting(bits, bits.max(CHUNK_BITS)) {
            return Ok(i);
        }
        match self.grant(bits) {
            Ok(i) => Ok(i),
            Err(e) => self.free_fitting(bits, u8::MAX).ok_or(e),
        }
    }

    fn grant(&mut self, bits: u8) -> Result<usize, Error> {
        self.vacant.try_reserve(2).map_err(|_| Error::NotEnoughMemory)?;
        let wanted = [bits.max(CHUNK_BITS), bits];
        let loan = self.next_loan;
        let Some((cap, bits)) = wanted.into_iter().find_map(|b| match self.root.lend(b, loan) {
            Ok(Cap::Slot(cap)) => Some((cap, b)),
            _ => None,
        }) else {
            return Err(Error::NotEnoughMemory);
        };
        self.next_loan += 1;
        self.insert(Node {
            cap,
            bits,
            parent: None,
            loan,
            using: Use::Free,
        })
        .inspect_err(|_| {
            let _ = space::destroy(cap);
            let _ = self.root.reclaim(loan);
        })
    }

    fn half(&mut self, parent: usize, bits: u8) -> Result<usize, Error> {
        let cap = space::alloc_slot()?;
        let untyped = self.node(parent)?.cap;
        if let Err(e) = space::retype(untyped, ObjectType::Untyped, usize::from(bits), cap) {
            space::free_slot(cap);
            return Err(e);
        }
        self.insert(Node {
            cap,
            bits,
            parent: Some(parent),
            loan: 0,
            using: Use::Free,
        })
        .inspect_err(|_| {
            let _ = space::destroy(cap);
        })
    }

    fn split(&mut self, index: usize) -> Result<usize, Error> {
        let bits = self.node(index)?.bits - 1;
        let first = self.half(index, bits)?;
        let second = match self.half(index, bits) {
            Ok(s) => s,
            Err(e) => {
                self.remove(first);
                let _ = cnode_revoke(space::cnode(), self.node(index)?.cap, CPTR_DEPTH);
                return Err(e);
            }
        };
        self.set_use(index, Use::Split([first, second]));
        Ok(first)
    }

    fn merge_up(&mut self, mut index: usize) {
        while let Ok(Node {
            parent: Some(parent), ..
        }) = self.node(index)
        {
            let Ok(Node {
                using: Use::Split(halves),
                cap,
                ..
            }) = self.node(parent)
            else {
                return;
            };
            if halves.iter().any(|&h| self.node(h).map(|n| n.using) != Ok(Use::Free)) {
                return;
            }
            halves.into_iter().for_each(|h| self.remove(h));
            let _ = cnode_revoke(space::cnode(), cap, CPTR_DEPTH);
            self.set_use(parent, Use::Free);
            index = parent;
        }
        self.give_back(index);
    }

    fn kept_chunks(&self) -> usize {
        self.live()
            .filter(|(_, n)| n.parent.is_none() && n.using == Use::Free && n.bits == CHUNK_BITS)
            .count()
    }

    fn give_back(&mut self, index: usize) {
        let Ok(node) = self.node(index) else { return };
        if node.parent.is_some() || node.using != Use::Free {
            return;
        }
        if node.bits <= CHUNK_BITS && self.kept_chunks() <= KEPT_CHUNKS {
            return;
        }
        self.remove(index);
        let _ = self.root.reclaim(node.loan);
    }
}

impl hxspawn::Memory for Blocks {
    type Block = Block;

    fn alloc(&mut self, bits: u8) -> Result<Block, Error> {
        let mut index = self.place(bits)?;
        while self.node(index)?.bits > bits {
            match self.split(index) {
                Ok(half) => index = half,
                Err(e) => {
                    self.merge_up(index);
                    return Err(e);
                }
            }
        }
        self.set_use(index, Use::Taken);
        Ok(Block(index))
    }

    fn cap(&self, block: Block) -> CPtr {
        self.node(block.0).map_or(0, |n| n.cap)
    }

    fn release(&mut self, block: Block) -> Result<(), Error> {
        let node = self.node(block.0)?;
        cnode_revoke(space::cnode(), node.cap, CPTR_DEPTH)?;
        self.set_use(block.0, Use::Free);
        self.merge_up(block.0);
        Ok(())
    }
}
