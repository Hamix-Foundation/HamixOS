use alloc::vec::Vec;
use core::ops::{Index, IndexMut};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId {
    index: u32,
    generation: u32,
}

pub const ROOT: NodeId = NodeId {
    index: 0,
    generation: 0,
};

impl NodeId {
    pub(crate) const NONE: Self = Self {
        index: u32::MAX,
        generation: u32::MAX,
    };

    pub(crate) const fn index(self) -> usize {
        self.index as usize
    }
}

struct Slot<T> {
    generation: u32,
    is_live: bool,
    value: T,
}

pub(crate) struct Arena<T> {
    slots: Vec<Slot<T>>,
    free: Vec<u32>,
}

impl<T: Default> Arena<T> {
    pub(crate) fn new(root: T) -> Self {
        let mut arena = Self {
            slots: Vec::new(),
            free: Vec::new(),
        };
        arena.insert(root);
        arena
    }

    pub(crate) fn insert(&mut self, value: T) -> NodeId {
        if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.is_live = true;
            slot.value = value;
            return NodeId {
                index,
                generation: slot.generation,
            };
        }
        let index = self.slots.len() as u32;
        self.slots.push(Slot {
            generation: 0,
            is_live: true,
            value,
        });
        NodeId { index, generation: 0 }
    }

    pub(crate) fn remove(&mut self, id: NodeId) {
        if !self.is_live(id) {
            return;
        }
        let slot = &mut self.slots[id.index()];
        slot.is_live = false;
        slot.generation = slot.generation.wrapping_add(1);
        slot.value = T::default();
        self.free.push(id.index);
    }

    pub(crate) fn is_live(&self, id: NodeId) -> bool {
        self.slots
            .get(id.index())
            .is_some_and(|slot| slot.is_live && slot.generation == id.generation)
    }

    pub(crate) fn get(&self, id: NodeId) -> Option<&T> {
        self.is_live(id).then(|| &self.slots[id.index()].value)
    }

    pub(crate) fn get_mut(&mut self, id: NodeId) -> Option<&mut T> {
        match self.is_live(id) {
            true => Some(&mut self.slots[id.index()].value),
            false => None,
        }
    }

    pub(crate) fn slots(&self) -> usize {
        self.slots.len()
    }

    pub(crate) fn live(&self) -> usize {
        self.slots.len() - self.free.len()
    }

    pub(crate) fn id_at(&self, index: usize) -> NodeId {
        NodeId {
            index: index as u32,
            generation: self.slots[index].generation,
        }
    }

    pub(crate) fn ids(&self) -> impl DoubleEndedIterator<Item = NodeId> + '_ {
        (0..self.slots.len())
            .filter(|&index| self.slots[index].is_live)
            .map(|index| self.id_at(index))
    }
}

impl<T> Index<NodeId> for Arena<T> {
    type Output = T;

    fn index(&self, id: NodeId) -> &T {
        &self.slots[id.index()].value
    }
}

impl<T> IndexMut<NodeId> for Arena<T> {
    fn index_mut(&mut self, id: NodeId) -> &mut T {
        &mut self.slots[id.index()].value
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PerNode<T>(Vec<T>);

impl<T> Default for PerNode<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: Clone> PerNode<T> {
    pub(crate) fn filled(count: usize, value: T) -> Self {
        Self(alloc::vec![value; count])
    }
}

impl<T> PerNode<T> {
    pub(crate) fn get(&self, id: NodeId) -> Option<&T> {
        self.0.get(id.index())
    }

    pub(crate) fn get_mut(&mut self, id: NodeId) -> Option<&mut T> {
        self.0.get_mut(id.index())
    }

    pub(crate) fn resize_with(&mut self, count: usize, make: impl FnMut() -> T) {
        self.0.resize_with(count, make);
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

impl<T> Index<NodeId> for PerNode<T> {
    type Output = T;

    fn index(&self, id: NodeId) -> &T {
        &self.0[id.index()]
    }
}

impl<T> IndexMut<NodeId> for PerNode<T> {
    fn index_mut(&mut self, id: NodeId) -> &mut T {
        &mut self.0[id.index()]
    }
}
