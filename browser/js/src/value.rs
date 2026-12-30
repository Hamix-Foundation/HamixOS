use std::cell::{Cell as Slot, Ref, RefCell};
use std::rc::Rc;

use crate::big::Big;

const FLATTEN_DEPTH: u32 = 400;
const SMALL_JOIN: usize = 24;
const LETTER_COUNT: usize = 256;

enum Repr {
    Narrow(Rc<[u8]>),
    Wide(Rc<[u16]>),
    Joined(Str, Str),
}

struct Text {
    length: u32,
    depth: Slot<u32>,
    known: Slot<(u32, u32)>,
    repr: RefCell<Repr>,
}

thread_local! {
    static LETTERS: [Str; LETTER_COUNT] =
        std::array::from_fn(|unit| Str::make(1, 0, Repr::Narrow(Rc::from([unit as u8]))));
}

#[derive(Clone)]
pub struct Str(Rc<Text>);

pub enum Units {
    Narrow(Rc<[u8]>),
    Wide(Rc<[u16]>),
}

impl Units {
    pub fn at(&self, index: usize) -> Option<u16> {
        match self {
            Self::Narrow(bytes) => bytes.get(index).map(|b| u16::from(*b)),
            Self::Wide(units) => units.get(index).copied(),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Narrow(bytes) => bytes.len(),
            Self::Wide(units) => units.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn slice(&self, from: usize, to: usize) -> Str {
        match self {
            Self::Narrow(bytes) if to == from + 1 => Str::letter(bytes[from]),
            Self::Narrow(bytes) => Str::narrow(bytes[from..to].into()),
            Self::Wide(units) => Str::from_units(&units[from..to]),
        }
    }

    pub fn to_vec(&self) -> Vec<u16> {
        match self {
            Self::Narrow(bytes) => bytes.iter().map(|b| u16::from(*b)).collect(),
            Self::Wide(units) => units.to_vec(),
        }
    }

    pub fn find(&self, needle: &Self, from: usize) -> Option<usize> {
        let (length, wanted) = (self.len(), needle.len());
        if wanted == 0 {
            return (from <= length).then_some(from);
        }
        if let (Self::Narrow(a), Self::Narrow(b)) = (self, needle) {
            let first = b[0];
            let mut at = from;
            while at + wanted <= length {
                let step = a[at..=length - wanted].iter().position(|c| *c == first)?;
                at += step;
                if a[at..at + wanted] == b[..] {
                    return Some(at);
                }
                at += 1;
            }
            return None;
        }
        (from..(length + 1).saturating_sub(wanted)).find(|i| (0..wanted).all(|j| self.at(i + j) == needle.at(j)))
    }

    pub fn rfind(&self, needle: &Self, from: usize) -> Option<usize> {
        let last = self.len().checked_sub(needle.len())?.min(from);
        (0..=last)
            .rev()
            .find(|i| (0..needle.len()).all(|j| self.at(i + j) == needle.at(j)))
    }
}

impl Str {
    fn make(length: usize, depth: u32, repr: Repr) -> Self {
        Self(Rc::new(Text {
            length: length as u32,
            depth: Slot::new(depth),
            known: Slot::new((0, 0)),
            repr: RefCell::new(repr),
        }))
    }

    pub fn letter(unit: u8) -> Self {
        LETTERS.with(|letters| letters[usize::from(unit)].clone())
    }

    pub fn known_in(&self, heap: u32) -> Option<u32> {
        let (known, name) = self.0.known.get();
        (known == heap).then_some(name)
    }

    pub fn note(&self, heap: u32, name: u32) {
        self.0.known.set((heap, name));
    }

    fn flat(&self) -> Ref<'_, Repr> {
        self.flatten();
        self.0.repr.borrow()
    }

    pub fn narrow(bytes: Rc<[u8]>) -> Self {
        Self::make(bytes.len(), 0, Repr::Narrow(bytes))
    }

    pub fn from_units(units: &[u16]) -> Self {
        match units.iter().all(|u| *u < 256) {
            true => Self::narrow(units.iter().map(|u| *u as u8).collect()),
            false => Self::make(units.len(), 0, Repr::Wide(units.into())),
        }
    }

    pub fn len(&self) -> usize {
        self.0.length as usize
    }

    pub fn is_empty(&self) -> bool {
        self.0.length == 0
    }

    pub fn join(&self, other: &Self) -> Self {
        if self.is_empty() {
            return other.clone();
        }
        if other.is_empty() {
            return self.clone();
        }
        let length = self.len() + other.len();
        let depth = self.0.depth.get().max(other.0.depth.get()) + 1;
        let joined = Self::make(length, depth, Repr::Joined(self.clone(), other.clone()));
        if length < SMALL_JOIN || depth > FLATTEN_DEPTH {
            joined.flatten();
        }
        joined
    }

    fn flatten(&self) {
        if !matches!(&*self.0.repr.borrow(), Repr::Joined(..)) {
            return;
        }
        let mut wide = Vec::new();
        let mut narrow: Vec<u8> = Vec::with_capacity(self.len());
        let mut is_wide = false;
        let mut stack = vec![self.clone()];
        while let Some(part) = stack.pop() {
            match &*part.0.repr.borrow() {
                Repr::Joined(a, b) => {
                    stack.push(b.clone());
                    stack.push(a.clone());
                }
                Repr::Narrow(bytes) if is_wide => wide.extend(bytes.iter().map(|b| u16::from(*b))),
                Repr::Narrow(bytes) => narrow.extend_from_slice(bytes),
                Repr::Wide(units) => {
                    if !is_wide {
                        is_wide = true;
                        wide = narrow.drain(..).map(u16::from).collect();
                    }
                    wide.extend_from_slice(units);
                }
            }
        }
        let flat = if is_wide {
            Repr::Wide(wide.into())
        } else {
            Repr::Narrow(narrow.into())
        };
        *self.0.repr.borrow_mut() = flat;
        self.0.depth.set(0);
    }

    pub fn units(&self) -> Units {
        match &*self.flat() {
            Repr::Narrow(bytes) => Units::Narrow(bytes.clone()),
            Repr::Wide(units) => Units::Wide(units.clone()),
            Repr::Joined(..) => Units::Narrow(Rc::from([])),
        }
    }

    pub fn at(&self, index: usize) -> Option<u16> {
        match &*self.flat() {
            Repr::Narrow(bytes) => bytes.get(index).map(|b| u16::from(*b)),
            Repr::Wide(units) => units.get(index).copied(),
            Repr::Joined(..) => None,
        }
    }

    pub fn slice(&self, from: usize, to: usize) -> Self {
        if from == 0 && to == self.len() {
            return self.clone();
        }
        if to == from + 1
            && let Some(unit) = self.at(from).and_then(|u| u8::try_from(u).ok())
        {
            return Self::letter(unit);
        }
        self.units().slice(from, to)
    }

    pub fn is(&self, text: &str) -> bool {
        match &*self.flat() {
            Repr::Narrow(bytes) if text.is_ascii() => **bytes == *text.as_bytes(),
            _ => self.to_string() == text,
        }
    }
}

impl std::fmt::Display for Str {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.units() {
            Units::Narrow(bytes) => match std::str::from_utf8(&bytes) {
                Ok(text) if text.is_ascii() => f.write_str(text),
                _ => f.write_str(&bytes.iter().map(|b| char::from(*b)).collect::<String>()),
            },
            Units::Wide(units) => f.write_str(&String::from_utf16_lossy(&units)),
        }
    }
}

impl From<&str> for Str {
    fn from(text: &str) -> Self {
        match text.is_ascii() {
            true => Self::narrow(text.as_bytes().into()),
            false => Self::from_units(&text.encode_utf16().collect::<Vec<_>>()),
        }
    }
}

impl From<String> for Str {
    fn from(text: String) -> Self {
        Self::from(text.as_str())
    }
}

impl PartialEq for Str {
    fn eq(&self, other: &Self) -> bool {
        if Rc::ptr_eq(&self.0, &other.0) {
            return true;
        }
        if self.len() != other.len() {
            return false;
        }
        match (&*self.flat(), &*other.flat()) {
            (Repr::Narrow(a), Repr::Narrow(b)) => a == b,
            (Repr::Wide(a), Repr::Wide(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for Str {}

impl std::hash::Hash for Str {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        match &*self.flat() {
            Repr::Narrow(bytes) => bytes.hash(state),
            Repr::Wide(units) => units.hash(state),
            Repr::Joined(..) => {}
        }
    }
}

impl PartialOrd for Str {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Str {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        if Rc::ptr_eq(&self.0, &other.0) {
            return std::cmp::Ordering::Equal;
        }
        match (&*self.flat(), &*other.flat()) {
            (Repr::Narrow(a), Repr::Narrow(b)) => a.cmp(b),
            (Repr::Wide(a), Repr::Wide(b)) => a.cmp(b),
            _ => self.units().to_vec().cmp(&other.units().to_vec()),
        }
    }
}

impl std::fmt::Debug for Str {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:?}", self.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Obj(pub u32);

impl Obj {
    pub const GHOST: Self = Self(0);
}

pub type Shared = Rc<RefCell<Value>>;

#[repr(C, u64)]
#[derive(Debug, Default)]
pub enum Value {
    #[default]
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(Str),
    Symbol(u32),
    Big(Rc<Big>),
    Object(Obj),
    Hole,
    Cell(Shared),
    Accessor(Rc<(Value, Value)>),
}

impl Clone for Value {
    #[inline(always)]
    fn clone(&self) -> Self {
        match self {
            Self::Number(n) => Self::Number(*n),
            Self::Object(o) => Self::Object(*o),
            other => other.copied(),
        }
    }
}

impl Value {
    fn copied(&self) -> Self {
        match self {
            Self::Undefined => Self::Undefined,
            Self::Null => Self::Null,
            Self::Bool(b) => Self::Bool(*b),
            Self::Number(n) => Self::Number(*n),
            Self::String(s) => Self::String(s.clone()),
            Self::Symbol(s) => Self::Symbol(*s),
            Self::Big(b) => Self::Big(b.clone()),
            Self::Object(o) => Self::Object(*o),
            Self::Hole => Self::Hole,
            Self::Cell(c) => Self::Cell(c.clone()),
            Self::Accessor(a) => Self::Accessor(a.clone()),
        }
    }

    #[inline(always)]
    pub(crate) fn discard(self) {
        match self {
            Self::String(_) | Self::Big(_) | Self::Cell(_) | Self::Accessor(_) => drop(self),
            _ => std::mem::forget(self),
        }
    }

    #[inline(always)]
    pub(crate) fn put(&mut self, value: Self) {
        std::mem::replace(self, value).discard();
    }

    pub const fn is_nullish(&self) -> bool {
        matches!(self, Self::Undefined | Self::Null)
    }

    pub const fn is_undefined(&self) -> bool {
        matches!(self, Self::Undefined)
    }

    pub const fn object(&self) -> Option<Obj> {
        match self {
            Self::Object(o) => Some(*o),
            _ => None,
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Self::Undefined | Self::Null | Self::Hole => false,
            Self::Bool(b) => *b,
            Self::Number(n) => *n != 0.0 && !n.is_nan(),
            Self::String(s) => !s.is_empty(),
            Self::Big(b) => !b.is_zero(),
            Self::Object(o) => *o != Obj::GHOST,
            _ => true,
        }
    }

    pub fn strictly_equals(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Undefined, Self::Undefined) | (Self::Null, Self::Null) => true,
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::Number(a), Self::Number(b)) => a == b,
            (Self::String(a), Self::String(b)) => a == b,
            (Self::Symbol(a), Self::Symbol(b)) => a == b,
            (Self::Big(a), Self::Big(b)) => a == b,
            (Self::Object(a), Self::Object(b)) => a == b,
            _ => false,
        }
    }

    pub fn same_value_zero(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a == b || a.is_nan() && b.is_nan(),
            _ => self.strictly_equals(other),
        }
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<Big> for Value {
    fn from(value: Big) -> Self {
        Self::Big(Rc::new(value))
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<usize> for Value {
    fn from(value: usize) -> Self {
        Self::Number(value as f64)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::String(value.into())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::String(value.into())
    }
}

impl From<Str> for Value {
    fn from(value: Str) -> Self {
        Self::String(value)
    }
}

impl From<Obj> for Value {
    fn from(value: Obj) -> Self {
        Self::Object(value)
    }
}
