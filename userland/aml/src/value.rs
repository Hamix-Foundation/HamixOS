use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;

use crate::namespace::NodeId;
use crate::reader::Path;

pub type Bytes = Rc<RefCell<Vec<u8>>>;
pub type Items = Rc<RefCell<Vec<Value>>>;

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
    Variable(Rc<RefCell<Value>>),
}

impl Value {
    pub fn buffer(bytes: Vec<u8>) -> Self {
        Self::Buffer(Rc::new(RefCell::new(bytes)))
    }

    pub fn package(items: Vec<Self>) -> Self {
        Self::Package(Rc::new(RefCell::new(items)))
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
