use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::mem::take;
use core::ops::Deref;

use crate::namespace::NodeId;
use crate::reader::Path;

pub type Bytes = Rc<RefCell<Vec<u8>>>;
pub type Items = Rc<Pack>;
pub type Variable = Rc<Cell>;

#[derive(Debug, Default)]
pub struct Pack(RefCell<Vec<Value>>);

#[derive(Debug, Default)]
pub struct Cell(RefCell<Value>);

impl Deref for Pack {
    type Target = RefCell<Vec<Value>>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Deref for Cell {
    type Target = RefCell<Value>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Cell {
    pub const fn new(value: Value) -> Self {
        Self(RefCell::new(value))
    }
}

impl Drop for Pack {
    fn drop(&mut self) {
        dismantle(take(self.0.get_mut()));
    }
}

impl Drop for Cell {
    fn drop(&mut self) {
        let held = take(self.0.get_mut());
        if held.holds_others() {
            dismantle(vec![held]);
        }
    }
}

fn dismantle(mut waiting: Vec<Value>) {
    while let Some(value) = waiting.pop() {
        match value {
            Value::Package(items) | Value::Item(items, _) => {
                if let Some(mut pack) = Rc::into_inner(items) {
                    waiting.append(pack.0.get_mut());
                }
            }
            Value::Variable(variable) => {
                if let Some(mut cell) = Rc::into_inner(variable) {
                    waiting.push(take(cell.0.get_mut()));
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Debug, Default)]
pub enum Value {
    #[default]
    Nothing,
    Integer(u64),
    Text(String),
    Buffer(Bytes),
    Package(Items),
    Node(NodeId),
    Named(NodeId, Path),
    Item(Items, usize),
    Byte(Bytes, usize),
    Variable(Variable),
}

impl Value {
    pub fn buffer(bytes: Vec<u8>) -> Self {
        Self::Buffer(Rc::new(RefCell::new(bytes)))
    }

    pub fn package(items: Vec<Self>) -> Self {
        Self::Package(Rc::new(Pack(RefCell::new(items))))
    }

    pub fn as_integer(&self) -> Option<u64> {
        match self {
            Self::Integer(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<String> {
        match self {
            Self::Text(text) => Some(text.clone()),
            _ => None,
        }
    }

    pub fn items(&self) -> Option<Vec<Self>> {
        match self {
            Self::Package(items) => Some(items.borrow().clone()),
            _ => None,
        }
    }

    const fn holds_others(&self) -> bool {
        matches!(self, Self::Package(_) | Self::Item(..) | Self::Variable(_))
    }

    pub(crate) fn size(&self) -> u64 {
        let bytes = match self {
            Self::Text(text) => text.len(),
            Self::Buffer(bytes) => bytes.borrow().len(),
            Self::Package(items) => items.borrow().iter().map(Self::own_size).sum(),
            _ => 0,
        };
        bytes as u64
    }

    fn own_size(&self) -> usize {
        size_of::<Self>()
            + match self {
                Self::Text(text) => text.len(),
                Self::Buffer(bytes) => bytes.borrow().len(),
                _ => 0,
            }
    }

    pub const fn is_reference(&self) -> bool {
        matches!(
            self,
            Self::Node(_) | Self::Item(..) | Self::Byte(..) | Self::Variable(_) | Self::Named(..)
        )
    }

    pub fn detached(&self) -> Self {
        match self {
            Self::Buffer(bytes) => Self::buffer(bytes.borrow().clone()),
            Self::Package(items) => Self::package(items.borrow().iter().map(Self::shallow).collect()),
            other => other.clone(),
        }
    }

    fn shallow(&self) -> Self {
        match self {
            Self::Buffer(bytes) => Self::buffer(bytes.borrow().clone()),
            other => other.clone(),
        }
    }
}
