use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use crate::reader::{Path, Reader, Segment};
use crate::value::{Bytes, Value};
use crate::{Error, Space};

pub type NodeId = usize;

pub const ROOT: NodeId = 0;
const MOST_NODES: usize = 1 << 16;
const DEEPEST_ALIAS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionSpace {
    Fixed(Space),
    PciConfig,
    Unsupported,
}

#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub space: RegionSpace,
    pub offset: u64,
    pub length: u64,
}

#[derive(Clone, Copy, Debug)]
pub enum Source {
    Region(NodeId),
    Indexed { index: NodeId, data: NodeId },
    Banked { region: NodeId, bank: NodeId, value: u64 },
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub source: Source,
    pub first_bit: u64,
    pub bits: u64,
    pub access: u8,
    pub update: u8,
}

#[derive(Clone)]
pub enum Object {
    Scope,
    Device,
    Method { arguments: u8, body: Reader },
    KnowsSystems,
    Value(Value),
    Region(Region),
    Field(Field),
    Slice { bytes: Bytes, first_bit: u64, bits: u64 },
    Mutex,
    Event(Rc<core::cell::Cell<u32>>),
    Alias(NodeId),
}

struct Node {
    name: Segment,
    parent: NodeId,
    children: Vec<NodeId>,
    object: Object,
}

pub struct Namespace {
    nodes: Vec<Node>,
}

impl Namespace {
    pub fn new() -> Self {
        Self {
            nodes: alloc::vec![Node {
                name: *b"\\___",
                parent: ROOT,
                children: Vec::new(),
                object: Object::Scope,
            }],
        }
    }

    pub fn object(&self, node: NodeId) -> &Object {
        self.nodes.get(node).map_or(&Object::Scope, |node| &node.object)
    }

    pub fn set(&mut self, node: NodeId, object: Object) {
        if let Some(node) = self.nodes.get_mut(node) {
            node.object = object;
        }
    }

    pub fn parent(&self, node: NodeId) -> NodeId {
        self.nodes.get(node).map_or(ROOT, |node| node.parent)
    }

    pub fn child(&self, node: NodeId, name: Segment) -> Option<NodeId> {
        let children = &self.nodes.get(node)?.children;
        children.iter().copied().find(|&child| self.nodes[child].name == name)
    }

    pub fn follow(&self, mut node: NodeId) -> NodeId {
        for _ in 0..DEEPEST_ALIAS {
            match self.object(node) {
                Object::Alias(target) => node = *target,
                _ => break,
            }
        }
        node
    }

    fn start(&self, scope: NodeId, path: &Path) -> NodeId {
        let first = if path.is_absolute { ROOT } else { scope };
        (0..path.parents).fold(first, |node, _| self.parent(node))
    }

    fn descend(&self, from: NodeId, segments: &[Segment]) -> Option<NodeId> {
        segments.iter().try_fold(from, |node, &name| {
            self.child(node, name).map(|child| self.follow(child))
        })
    }

    pub fn find(&self, scope: NodeId, path: &Path) -> Option<NodeId> {
        let start = self.start(scope, path);
        if path.is_absolute || path.parents > 0 || path.segments.len() != 1 {
            return self.descend(start, &path.segments);
        }
        let mut at = start;
        loop {
            if let Some(found) = self.descend(at, &path.segments) {
                return Some(found);
            }
            if at == ROOT {
                return None;
            }
            at = self.parent(at);
        }
    }

    pub fn create(&mut self, scope: NodeId, path: &Path, object: Object) -> Result<NodeId, Error> {
        let start = self.start(scope, path);
        let (&name, parents) = path.segments.split_last().ok_or(Error::BadName)?;
        let parent = self.descend(start, parents).ok_or(Error::NotFound)?;
        if let Some(existing) = self.child(parent, name) {
            self.nodes[existing].object = object;
            return Ok(existing);
        }
        if self.nodes.len() >= MOST_NODES {
            return Err(Error::TooLarge);
        }
        let node = self.nodes.len();
        self.nodes.push(Node {
            name,
            parent,
            children: Vec::new(),
            object,
        });
        self.nodes[parent].children.push(node);
        Ok(node)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn truncate(&mut self, length: usize) {
        while self.nodes.len() > length.max(1) {
            let Some(node) = self.nodes.pop() else {
                return;
            };
            let gone = self.nodes.len();
            if let Some(parent) = self.nodes.get_mut(node.parent) {
                parent.children.retain(|&child| child != gone);
            }
        }
    }

    pub fn path(&self, mut node: NodeId) -> String {
        let mut names = Vec::new();
        while let Some(found) = self.nodes.get(node).filter(|_| node != ROOT) {
            names.push(found.name);
            node = found.parent;
        }
        let names: Vec<String> = names
            .iter()
            .rev()
            .map(|name| String::from_utf8_lossy(name).trim_end_matches('_').into())
            .collect();
        alloc::format!("\\{}", names.join("."))
    }

    pub fn walk(&self, from: NodeId, visit: &mut impl FnMut(NodeId)) {
        let mut waiting = alloc::vec![from];
        while let Some(node) = waiting.pop() {
            visit(node);
            waiting.extend(self.nodes[node].children.iter().rev());
        }
    }
}
