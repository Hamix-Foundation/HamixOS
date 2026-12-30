use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::big::Big;
use crate::code::Closure;
use crate::regex::Regex;
use crate::value::{Obj, Shared, Str, Value};
use crate::vm::Suspended;

pub const WRITABLE: u8 = 1;
pub const ENUMERABLE: u8 = 2;
pub const CONFIGURABLE: u8 = 4;
pub const PLAIN: u8 = 7;
pub const HIDDEN: u8 = WRITABLE | CONFIGURABLE;

const LINEAR: usize = 8;
const MAX_SHARED: usize = 40;
const MAX_SHAPES: usize = 1 << 17;
const MAX_GAP: usize = 32;
const MAX_ARRAY_GAP: usize = 1 << 11;
pub const MAX_ARRAY: usize = 1 << 22;
const FIRST_COLLECTION: usize = 1 << 15;
const BARE: u32 = 0;
static NEXT_HEAP: AtomicU32 = AtomicU32::new(1);
const FIRST_OBJECTS: usize = 1 << 10;

#[derive(Clone, Copy, Default)]
pub struct QuickHasher(u64);

impl Hasher for QuickHasher {
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }

    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        words.iter().for_each(|w| self.write_u64(u64::from_le_bytes(*w)));
        if !rest.is_empty() {
            self.write_u64(rest.iter().fold(0, |w, b| w << 8 | u64::from(*b)));
        }
    }

    fn write_u8(&mut self, value: u8) {
        self.write_u64(u64::from(value));
    }

    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }

    fn write_isize(&mut self, value: isize) {
        self.write_u64(value as u64);
    }
}

pub type QuickMap<K, V> = HashMap<K, V, BuildHasherDefault<QuickHasher>>;
pub type QuickSet<T> = HashSet<T, BuildHasherDefault<QuickHasher>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Name(u32),
    Symbol(u32),
    Index(u32),
}

#[derive(Default)]
struct PropertyTable {
    props: Vec<(Key, u8)>,
    index: QuickMap<Key, u32>,
}

#[derive(Default)]
struct Shape {
    table: u32,
    count: u32,
    first: Option<((Key, u8), u32)>,
    others: Option<Box<QuickMap<(Key, u8), u32>>>,
}

#[derive(Default)]
struct Own {
    props: Vec<Option<(Key, u8)>>,
    index: QuickMap<Key, u32>,
}

enum Layout {
    Shared(u32),
    Own(Box<Own>),
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub enum HashKey {
    Undefined,
    Null,
    Bool(bool),
    Number(u64),
    String(Str),
    Symbol(u32),
    Big(Rc<Big>),
    Object(Obj),
}

impl From<&Value> for HashKey {
    fn from(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(b) => Self::Bool(*b),
            Value::Number(n) if n.is_nan() => Self::Number(f64::NAN.to_bits()),
            Value::Number(n) => Self::Number((*n + 0.0).to_bits()),
            Value::String(s) => Self::String(s.clone()),
            Value::Symbol(s) => Self::Symbol(*s),
            Value::Big(b) => Self::Big(b.clone()),
            Value::Object(o) => Self::Object(*o),
            _ => Self::Undefined,
        }
    }
}

#[derive(Default)]
pub struct Table {
    pub entries: Vec<Option<(Value, Value)>>,
    index: QuickMap<HashKey, u32>,
}

impl Table {
    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub fn get(&self, key: &Value) -> Option<&Value> {
        let at = *self.index.get(&HashKey::from(key))?;
        self.entries[at as usize].as_ref().map(|e| &e.1)
    }

    pub fn has(&self, key: &Value) -> bool {
        self.index.contains_key(&HashKey::from(key))
    }

    pub fn set(&mut self, key: Value, value: Value) {
        let hash = HashKey::from(&key);
        match self.index.get(&hash) {
            Some(at) => self.entries[*at as usize] = Some((key, value)),
            None => {
                self.index.insert(hash, self.entries.len() as u32);
                self.entries.push(Some((key, value)));
            }
        }
    }

    pub fn remove(&mut self, key: &Value) -> bool {
        match self.index.remove(&HashKey::from(key)) {
            Some(at) => {
                self.entries[at as usize] = None;
                true
            }
            None => false,
        }
    }

    pub fn clear(&mut self) {
        self.index.clear();
        self.entries.iter_mut().for_each(|e| *e = None);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Walk {
    Keys,
    Values,
    Entries,
}

#[derive(Clone)]
pub struct Reaction {
    pub on_value: Value,
    pub on_error: Value,
    pub result: Option<Obj>,
    pub waiting: Option<Obj>,
}

pub enum PromiseState {
    Pending(Vec<Reaction>),
    Fulfilled(Value),
    Rejected(Value),
}

pub type Bytes = Rc<RefCell<Vec<u8>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element {
    I8,
    U8,
    U8Clamped,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
}

impl Element {
    pub const fn size(self) -> usize {
        match self {
            Self::I8 | Self::U8 | Self::U8Clamped => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }
}

#[derive(Clone)]
pub struct Typed {
    pub element: Element,
    pub bytes: Bytes,
    pub offset: usize,
    pub length: usize,
    pub buffer: Obj,
}

#[derive(Default)]
pub enum Kind {
    #[default]
    Plain,
    Array,
    Arguments,
    Function(Box<Closure>),
    Native(u32),
    Bound(Box<(Value, Value, Vec<Value>)>),
    Error,
    Boxed(Value),
    Date(f64),
    Regex(Rc<Regex>),
    Map(Box<Table>),
    Set(Box<Table>),
    Promise(Box<PromiseState>),
    Resolver(Obj, bool),
    ArrayWalk(Value, u32, Walk),
    TableWalk(Obj, u32, Walk),
    TextWalk(Str, u32),
    MatchWalk(Box<(Rc<Regex>, Str, usize, bool)>),
    Coroutine(Box<Suspended>),
    Running,
    Finished,
    Proxy(Box<(Value, Value)>, bool),
    Buffer(Bytes),
    Typed(Box<Typed>),
    Host(u32, u32),
}

pub struct Object {
    pub proto: Option<Obj>,
    pub elements: Vec<Value>,
    pub kind: Kind,
    pub extensible: bool,
    pub frozen: bool,
    pub fixed_length: bool,
    pub reach: u32,
    slots: Vec<Value>,
    layout: Layout,
    children: u32,
    marked: bool,
}

const _: () = assert!(std::mem::size_of::<Object>() <= 112);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub slot: u32,
    pub flags: u8,
}

pub struct Heap {
    objects: Vec<Object>,
    pub held: Vec<Obj>,
    free: Vec<u32>,
    shapes: Vec<Shape>,
    tables: Vec<PropertyTable>,
    parents: Vec<Obj>,
    id: u32,
    names: Vec<Str>,
    name_index: QuickMap<Str, u32>,
    pub symbols: Vec<Str>,
    pub bare_symbols: std::collections::HashSet<u32>,
    pub epoch: u32,
    pub live: usize,
    pub limit: usize,
}

impl PropertyTable {
    fn find(&self, key: Key, count: u32) -> Option<u32> {
        match self.props.len() <= LINEAR {
            true => self.props[..count as usize]
                .iter()
                .position(|p| p.0 == key)
                .map(|i| i as u32),
            false => self.index.get(&key).copied().filter(|slot| *slot < count),
        }
    }

    fn push(&mut self, key: Key, flags: u8) {
        self.props.push((key, flags));
        match self.props.len() {
            0..=LINEAR => {}
            _ if self.index.is_empty() => {
                self.index = self.props.iter().enumerate().map(|(i, p)| (p.0, i as u32)).collect();
            }
            length => {
                self.index.insert(key, length as u32 - 1);
            }
        }
    }
}

impl Shape {
    fn after(&self, step: (Key, u8)) -> Option<u32> {
        match &self.first {
            Some((known, next)) if *known == step => Some(*next),
            _ => self.others.as_ref()?.get(&step).copied(),
        }
    }

    fn lead(&mut self, step: (Key, u8), next: u32) {
        match self.first {
            None => self.first = Some((step, next)),
            Some(_) => {
                self.others.get_or_insert_default().insert(step, next);
            }
        }
    }
}

impl Object {
    pub fn is_callable(&self) -> bool {
        match &self.kind {
            Kind::Function(_) | Kind::Native(_) | Kind::Bound(_) | Kind::Resolver(..) => true,
            Kind::Proxy(_, is_callable) => *is_callable,
            _ => false,
        }
    }
}

impl Default for Heap {
    fn default() -> Self {
        let mut heap = Self {
            objects: Vec::new(),
            held: Vec::new(),
            free: Vec::new(),
            shapes: Vec::new(),
            tables: Vec::new(),
            parents: Vec::new(),
            id: NEXT_HEAP.fetch_add(1, Ordering::Relaxed),
            names: Vec::new(),
            name_index: QuickMap::default(),
            symbols: Vec::new(),
            bare_symbols: Default::default(),
            epoch: 0,
            live: 0,
            limit: FIRST_COLLECTION,
        };
        heap.add_root();
        heap.alloc(None, Kind::Plain);
        heap
    }
}

impl Heap {
    pub fn name(&mut self, text: &Str) -> u32 {
        if let Some(known) = text.known_in(self.id) {
            return known;
        }
        if let Some(known) = self.name_index.get(text) {
            text.note(self.id, *known);
            return *known;
        }
        let id = self.names.len() as u32;
        text.note(self.id, id);
        self.names.push(text.clone());
        self.name_index.insert(text.clone(), id);
        id
    }

    pub fn key(&mut self, text: &Str) -> Key {
        if let Some(known) = text.known_in(self.id) {
            return Key::Name(known);
        }
        match index_of(text) {
            Some(index) => Key::Index(index),
            None => Key::Name(self.name(text)),
        }
    }

    pub fn named(&mut self, text: &str) -> Key {
        self.key(&Str::from(text))
    }

    pub fn text_of(&self, key: Key) -> Str {
        match key {
            Key::Name(id) => self.names[id as usize].clone(),
            Key::Symbol(id) => self.symbols[id as usize].clone(),
            Key::Index(index) => index.to_string().into(),
        }
    }

    pub fn symbol(&mut self, description: &str) -> u32 {
        self.symbols.push(description.into());
        self.symbols.len() as u32 - 1
    }

    fn root(&mut self, proto: Option<Obj>) -> u32 {
        let Some(proto) = proto else {
            return BARE;
        };
        let known = self.get(proto).children;
        if known != BARE {
            return known;
        }
        let id = self.add_root();
        self.get_mut(proto).children = id;
        self.parents.push(proto);
        id
    }

    fn add_root(&mut self) -> u32 {
        self.tables.push(PropertyTable::default());
        self.shapes.push(Shape {
            table: self.tables.len() as u32 - 1,
            ..Shape::default()
        });
        self.shapes.len() as u32 - 1
    }

    pub fn alloc(&mut self, proto: Option<Obj>, kind: Kind) -> Obj {
        self.live += 1;
        let layout = Layout::Shared(self.root(proto));
        let object = Object {
            proto,
            elements: Vec::new(),
            kind,
            extensible: true,
            frozen: false,
            fixed_length: false,
            reach: 0,
            slots: Vec::new(),
            layout,
            children: BARE,
            marked: false,
        };
        let obj = match self.free.pop() {
            Some(at) => {
                self.objects[at as usize] = object;
                Obj(at)
            }
            None => {
                if self.objects.len() == self.objects.capacity() {
                    self.objects.reserve_exact((self.objects.len() / 2).max(FIRST_OBJECTS));
                }
                self.objects.push(object);
                Obj(self.objects.len() as u32 - 1)
            }
        };
        self.held.push(obj);
        obj
    }

    pub fn hold(&mut self, value: &Value) {
        if let Value::Object(obj) = value {
            self.held.push(*obj);
        }
    }

    pub fn length(&self, obj: Obj) -> usize {
        let object = self.get(obj);
        object.elements.len().max(object.reach as usize)
    }

    pub fn shorten(&mut self, obj: Obj, length: u32) {
        if self.get(obj).reach == 0 {
            return;
        }
        for (key, _) in self.keys(obj) {
            if matches!(key, Key::Index(index) if index >= length) {
                self.remove(obj, key);
            }
        }
        self.get_mut(obj).reach = length;
    }

    pub fn get(&self, obj: Obj) -> &Object {
        &self.objects[obj.0 as usize]
    }

    pub fn get_mut(&mut self, obj: Obj) -> &mut Object {
        &mut self.objects[obj.0 as usize]
    }

    pub fn shape_of(&self, obj: Obj) -> Option<u32> {
        match self.get(obj).layout {
            Layout::Shared(shape) => Some(shape),
            Layout::Own(_) => None,
        }
    }

    pub fn find(&self, obj: Obj, key: Key) -> Option<Place> {
        let object = self.get(obj);
        match &object.layout {
            Layout::Shared(shape) => {
                let shape = &self.shapes[*shape as usize];
                let table = &self.tables[shape.table as usize];
                let slot = table.find(key, shape.count)?;
                Some(Place {
                    slot,
                    flags: table.props[slot as usize].1,
                })
            }
            Layout::Own(own) => {
                let slot = *own.index.get(&key)?;
                let flags = own.props[slot as usize].map_or(0, |p| p.1);
                Some(Place { slot, flags })
            }
        }
    }

    pub fn slot(&self, obj: Obj, slot: u32) -> &Value {
        &self.get(obj).slots[slot as usize]
    }

    pub fn never_cache(&mut self, obj: Obj) {
        self.detach(obj);
    }

    pub fn set_slot(&mut self, obj: Obj, slot: u32, value: Value) {
        self.get_mut(obj).slots[slot as usize] = value;
    }

    fn shape_props(&self, shape: u32) -> &[(Key, u8)] {
        let shape = &self.shapes[shape as usize];
        &self.tables[shape.table as usize].props[..shape.count as usize]
    }

    fn detach(&mut self, obj: Obj) -> &mut Own {
        if let Layout::Shared(shape) = self.get(obj).layout {
            let props = self.shape_props(shape);
            let own = Own {
                props: props.iter().map(|p| Some(*p)).collect(),
                index: props.iter().enumerate().map(|(i, p)| (p.0, i as u32)).collect(),
            };
            self.get_mut(obj).layout = Layout::Own(Box::new(own));
        }
        match &mut self.objects[obj.0 as usize].layout {
            Layout::Own(own) => own,
            Layout::Shared(_) => unreachable!("the layout was detached above"),
        }
    }

    fn touch(&mut self, obj: Obj) {
        if self.get(obj).children != BARE {
            self.epoch += 1;
        }
    }

    pub fn define(&mut self, obj: Obj, key: Key, value: Value, flags: u8) {
        self.touch(obj);
        if let (Key::Name(_), Layout::Shared(shape)) = (key, &self.get(obj).layout)
            && let Some(next) = self.shapes[*shape as usize].after((key, flags))
        {
            return self.extend(obj, next, value);
        }
        if let Key::Index(index) = key
            && flags == PLAIN
            && (self.get(obj).reach == 0 || self.find(obj, key).is_none())
            && self.set_element(obj, index as usize, value.clone())
        {
            return;
        }
        if let Some(place) = self.find(obj, key) {
            if place.flags != flags {
                self.detach(obj).props[place.slot as usize] = Some((key, flags));
            }
            self.get_mut(obj).slots[place.slot as usize] = value;
            return;
        }
        let shared = match self.get(obj).layout {
            Layout::Shared(shape) if (self.shapes[shape as usize].count as usize) < MAX_SHARED => Some(shape),
            _ => None,
        };
        let next = shared.and_then(|shape| self.extended(shape, key, flags));
        match next {
            Some(next) => self.get_mut(obj).layout = Layout::Shared(next),
            None => {
                let own = self.detach(obj);
                own.index.insert(key, own.props.len() as u32);
                own.props.push(Some((key, flags)));
            }
        }
        self.get_mut(obj).slots.push(value);
    }

    pub fn extend(&mut self, obj: Obj, shape: u32, value: Value) {
        let object = self.get_mut(obj);
        object.layout = Layout::Shared(shape);
        object.slots.push(value);
    }

    pub fn is_parent(&self, obj: Obj) -> bool {
        self.get(obj).children != BARE
    }

    pub fn expect(&mut self, obj: Obj, slots: usize) {
        self.get_mut(obj).slots.reserve_exact(slots);
    }

    fn extended(&mut self, shape: u32, key: Key, flags: u8) -> Option<u32> {
        if let Some(next) = self.shapes[shape as usize].after((key, flags)) {
            return Some(next);
        }
        if self.shapes.len() >= MAX_SHAPES {
            return None;
        }
        let (mut table, count) = (self.shapes[shape as usize].table, self.shapes[shape as usize].count);
        if self.tables[table as usize].props.len() != count as usize {
            let mut copy = PropertyTable::default();
            self.shape_props(shape).iter().for_each(|p| copy.push(p.0, p.1));
            self.tables.push(copy);
            table = self.tables.len() as u32 - 1;
        }
        self.tables[table as usize].push(key, flags);
        self.shapes.push(Shape {
            table,
            count: count + 1,
            ..Shape::default()
        });
        let next = self.shapes.len() as u32 - 1;
        self.shapes[shape as usize].lead((key, flags), next);
        Some(next)
    }

    fn set_element(&mut self, obj: Obj, index: usize, value: Value) -> bool {
        let object = self.get_mut(obj);
        if matches!(object.kind, Kind::Typed(_)) {
            return false;
        }
        if index < object.elements.len() {
            object.elements[index] = value;
            return true;
        }
        let is_array = matches!(object.kind, Kind::Array);
        let gap = if is_array { MAX_ARRAY_GAP } else { MAX_GAP };
        if index > (object.elements.len() * 2 + gap).min(MAX_ARRAY) {
            if is_array {
                object.reach = object.reach.max(index as u32 + 1);
            }
            return false;
        }
        let grown = (index - object.elements.len()) / 8;
        object.elements.resize(index, Value::Hole);
        object.elements.push(value);
        self.live += grown;
        true
    }

    pub fn remove(&mut self, obj: Obj, key: Key) {
        self.touch(obj);
        if let Key::Index(index) = key
            && let Some(element) = self.get_mut(obj).elements.get_mut(index as usize)
        {
            *element = Value::Hole;
            return;
        }
        if self.find(obj, key).is_none() {
            return;
        }
        let own = self.detach(obj);
        if let Some(slot) = own.index.remove(&key) {
            own.props[slot as usize] = None;
            self.get_mut(obj).slots[slot as usize] = Value::Undefined;
        }
    }

    pub fn set_flags(&mut self, obj: Obj, change: impl Fn(u8) -> u8) {
        self.touch(obj);
        for (_, flags) in self.detach(obj).props.iter_mut().flatten() {
            *flags = change(*flags);
        }
    }

    pub fn set_proto(&mut self, obj: Obj, proto: Option<Obj>) {
        self.touch(obj);
        let empty = matches!(self.get(obj).layout, Layout::Shared(shape) if self.shapes[shape as usize].count == 0);
        let root = self.root(proto);
        match empty {
            true => self.get_mut(obj).layout = Layout::Shared(root),
            false => {
                self.detach(obj);
            }
        }
        self.get_mut(obj).proto = proto;
    }

    pub fn keys(&self, obj: Obj) -> Vec<(Key, u8)> {
        let object = self.get(obj);
        let elements = object.elements.iter().enumerate();
        let own_flags = if object.frozen { ENUMERABLE } else { PLAIN };
        let mut out: Vec<(Key, u8)> = elements
            .filter(|(_, v)| !matches!(v, Value::Hole))
            .map(|(i, _)| (Key::Index(i as u32), own_flags))
            .collect();
        let named: Vec<(Key, u8)> = match &object.layout {
            Layout::Shared(shape) => self.shape_props(*shape).to_vec(),
            Layout::Own(own) => own.props.iter().flatten().copied().collect(),
        };
        let is_index = |k: &Key| matches!(k, Key::Index(_));
        let mut far: Vec<(Key, u8)> = named.iter().filter(|p| is_index(&p.0)).copied().collect();
        far.sort_by_key(|p| match p.0 {
            Key::Index(i) => i,
            _ => 0,
        });
        out.extend(far);
        out.extend(named.iter().filter(|p| matches!(p.0, Key::Name(_))));
        out.extend(named.iter().filter(|p| matches!(p.0, Key::Symbol(_))));
        out
    }

    pub fn collect(&mut self, roots: impl FnOnce(&mut Vec<Obj>)) {
        let mut pending = Vec::new();
        roots(&mut pending);
        pending.push(Obj::GHOST);
        pending.extend(self.parents.iter().chain(&self.held));
        while let Some(obj) = pending.pop() {
            let object = &mut self.objects[obj.0 as usize];
            if std::mem::replace(&mut object.marked, true) {
                continue;
            }
            let start = pending.len();
            trace(object, &mut pending);
            let mut kept = start;
            for at in start..pending.len() {
                let next = pending[at];
                pending[kept] = next;
                kept += usize::from(!self.objects[next.0 as usize].marked);
            }
            pending.truncate(kept);
        }
        self.live = 0;
        self.free.clear();
        let used = self.objects.iter().rposition(|o| o.marked).map_or(0, |at| at + 1);
        self.objects.truncate(used);
        if self.objects.capacity() > used.max(FIRST_COLLECTION) * 2 {
            self.objects.shrink_to(used.max(FIRST_COLLECTION));
            self.free.shrink_to(used);
        }
        for (at, object) in self.objects.iter_mut().enumerate() {
            if std::mem::take(&mut object.marked) {
                self.live += 1 + object.elements.len() / 8;
                continue;
            }
            object.kind = Kind::Plain;
            object.elements = Vec::new();
            object.slots = Vec::new();
            object.layout = Layout::Shared(0);
            object.proto = None;
            object.children = BARE;
            object.reach = 0;
            self.free.push(at as u32);
        }
        self.limit = (self.live * 2).max(FIRST_COLLECTION);
    }
}

pub fn index_of(text: &Str) -> Option<u32> {
    let length = text.len();
    if length == 0 || length > 10 {
        return None;
    }
    let first = text.at(0)?;
    if !(48..58).contains(&first) || first == 48 && length > 1 {
        return None;
    }
    let mut value = 0u64;
    for i in 0..length {
        let unit = text.at(i).filter(|u| (48..58).contains(u))?;
        value = value * 10 + u64::from(unit - 48);
    }
    u32::try_from(value).ok().filter(|v| *v != u32::MAX)
}

pub fn reach(value: &Value, out: &mut Vec<Obj>) {
    match value {
        Value::Object(obj) => out.push(*obj),
        Value::Cell(cell) => reach(&cell.borrow(), out),
        Value::Accessor(pair) => {
            reach(&pair.0, out);
            reach(&pair.1, out);
        }
        _ => {}
    }
}

pub fn reach_all<'a>(values: impl IntoIterator<Item = &'a Value>, out: &mut Vec<Obj>) {
    values.into_iter().for_each(|v| reach(v, out));
}

pub fn reach_cells(cells: &[Shared], out: &mut Vec<Obj>) {
    cells.iter().for_each(|c| reach(&c.borrow(), out));
}

impl Reaction {
    pub fn trace(&self, out: &mut Vec<Obj>) {
        reach_all([&self.on_value, &self.on_error], out);
        out.extend(self.result.iter().chain(&self.waiting));
    }
}

fn trace(object: &Object, out: &mut Vec<Obj>) {
    out.extend(object.proto);
    reach_all(object.elements.iter().chain(&object.slots), out);
    match &object.kind {
        Kind::Function(closure) => {
            reach_cells(&closure.cells, out);
            reach(&closure.this, out);
            out.extend(closure.home);
            reach_all(closure.fields.iter().map(|f| &f.1), out);
        }
        Kind::Bound(bound) => {
            reach_all([&bound.0, &bound.1], out);
            reach_all(&bound.2, out);
        }
        Kind::Boxed(value) | Kind::ArrayWalk(value, ..) => reach(value, out),
        Kind::Map(table) | Kind::Set(table) => {
            for (key, value) in table.entries.iter().flatten() {
                reach_all([key, value], out);
            }
        }
        Kind::Promise(state) => match &**state {
            PromiseState::Pending(reactions) => reactions.iter().for_each(|r| r.trace(out)),
            PromiseState::Fulfilled(value) | PromiseState::Rejected(value) => reach(value, out),
        },
        Kind::Resolver(obj, _) | Kind::TableWalk(obj, ..) => out.push(*obj),
        Kind::Coroutine(suspended) => suspended.trace(out),
        Kind::Proxy(pair, _) => reach_all([&pair.0, &pair.1], out),
        Kind::Typed(typed) => out.push(typed.buffer),
        _ => {}
    }
}
