use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};

use crate::field::{read_bits, write_bits};
use crate::namespace::{Field, Namespace, NodeId, Object, ROOT, Region, RegionSpace, Source};
use crate::reader::{Path, Reader, starts_name};
use crate::table::HEADER_BYTES;
use crate::value::{Cell as Holder, Value, Variable};
use crate::{Error, Header, Host, Space, convert};

const MOST_STEPS: u64 = 4_000_000;
const DEEPEST_CALL: usize = 48;
const DEEPEST_TERM: usize = 96;
const LARGEST_OBJECT: u64 = 1 << 20;
const MOST_COPIED: u64 = 1 << 26;
const LONGEST_LOOP_US: u64 = 5_000_000;
const REVISION: u64 = 2;
const KNOWN_SYSTEMS: [&str; 12] = [
    "Windows 2000",
    "Windows 2001",
    "Windows 2001 SP1",
    "Windows 2001 SP2",
    "Windows 2001.1",
    "Windows 2006",
    "Windows 2009",
    "Windows 2012",
    "Windows 2013",
    "Windows 2015",
    "Module Device",
    "Processor Device",
];

const EXTENDED: u8 = 0x5b;
const LOCAL_FIRST: u8 = 0x60;
const LOCAL_LAST: u8 = 0x67;
const ARGUMENT_FIRST: u8 = 0x68;
const ARGUMENT_LAST: u8 = 0x6e;
const LOCALS: usize = 8;
const ARGUMENTS: usize = 7;

enum Flow {
    Next(Value),
    Return(Value),
    Break,
    Continue,
}

enum Target {
    Discard,
    Variable(Variable),
    Argument(Variable),
    Node(NodeId),
    Item(Value),
}

struct Frame {
    scope: NodeId,
    locals: [Variable; LOCALS],
    arguments: [Variable; ARGUMENTS],
}

impl Frame {
    fn new(scope: NodeId, given: Vec<Value>) -> Self {
        let mut given = given.into_iter();
        Self {
            scope,
            locals: core::array::from_fn(|_| Variable::default()),
            arguments: core::array::from_fn(|_| Rc::new(Holder::new(given.next().unwrap_or_default()))),
        }
    }

    fn inside(&self, scope: NodeId) -> Self {
        Self {
            scope,
            locals: self.locals.clone(),
            arguments: self.arguments.clone(),
        }
    }
}

pub struct Interpreter<H: Host> {
    pub host: H,
    pub(crate) names: Namespace,
    steps: u64,
    copied: u64,
    calls: usize,
    terms: usize,
    is_wide: bool,
    notices: Vec<(NodeId, u64)>,
}

impl<H: Host> Interpreter<H> {
    pub fn new(host: H) -> Self {
        let mut names = Namespace::new();
        let mut add = |name: &str, object: Object| {
            let path = Path::parse(name).unwrap_or_default();
            let _ = names.create(ROOT, &path, object);
        };
        for scope in ["_SB_", "_GPE", "_PR_", "_SI_", "_TZ_"] {
            add(scope, Object::Scope);
        }
        add("_GL_", Object::Mutex);
        add("_OS_", Object::Value(Value::Text("Microsoft Windows NT".into())));
        add("_REV", Object::Value(Value::Integer(REVISION)));
        add("_OSI", Object::KnowsSystems);
        Self {
            host,
            names,
            steps: 0,
            copied: 0,
            calls: 0,
            terms: 0,
            is_wide: true,
            notices: Vec::new(),
        }
    }

    pub(crate) const fn width(&self) -> usize {
        if self.is_wide { 8 } else { 4 }
    }

    const fn fit(&self, value: u64) -> u64 {
        if self.is_wide { value } else { value & u32::MAX as u64 }
    }

    pub fn load(&mut self, table: &[u8]) -> Result<(), Error> {
        let header = Header::read(table)?;
        let code = table.get(HEADER_BYTES..header.length).ok_or(Error::Truncated)?;
        if &header.signature == b"DSDT" {
            self.is_wide = header.revision >= 2;
        }
        self.steps = 0;
        self.copied = 0;
        let mut reader = Reader::new(code.into());
        let frame = Frame::new(ROOT, Vec::new());
        self.run_block(&mut reader, &frame).map(drop)
    }

    pub fn find(&self, path: &str) -> Option<NodeId> {
        self.names.find(ROOT, &Path::parse(path).ok()?)
    }

    pub fn child(&self, node: NodeId, name: &str) -> Option<NodeId> {
        let &[segment] = Path::parse(name).ok()?.segments.as_slice() else {
            return None;
        };
        self.names.child(node, segment).map(|child| self.names.follow(child))
    }

    pub fn path(&self, node: NodeId) -> String {
        self.names.path(node)
    }

    pub fn devices(&self) -> Vec<NodeId> {
        let mut found = Vec::new();
        self.names.walk(ROOT, &mut |node| {
            if matches!(self.names.object(node), Object::Device) {
                found.push(node);
            }
        });
        found
    }

    pub fn call(&mut self, node: NodeId, name: &str, arguments: Vec<Value>) -> Result<Value, Error> {
        let method = self.child(node, name).ok_or(Error::NotFound)?;
        self.run(method, arguments)
    }

    pub fn run(&mut self, method: NodeId, arguments: Vec<Value>) -> Result<Value, Error> {
        self.steps = 0;
        self.copied = 0;
        self.evaluate(method, arguments)
    }

    pub fn take_notices(&mut self) -> Vec<(NodeId, u64)> {
        core::mem::take(&mut self.notices)
    }

    pub(crate) fn evaluate(&mut self, node: NodeId, arguments: Vec<Value>) -> Result<Value, Error> {
        match self.names.object(node) {
            Object::Method { body, .. } => {
                let mut body = body.clone();
                if self.calls >= DEEPEST_CALL {
                    return Err(Error::TooDeep);
                }
                self.calls += 1;
                let created = self.names.len();
                let frame = Frame::new(node, arguments);
                let outcome = self.run_block(&mut body, &frame);
                self.calls -= 1;
                self.names.truncate(created);
                match outcome? {
                    Flow::Return(value) => Ok(value),
                    _ => Ok(Value::Integer(0)),
                }
            }
            Object::KnowsSystems => {
                let asked = arguments.first().and_then(Value::as_text).unwrap_or_default();
                Ok(self.truth(KNOWN_SYSTEMS.contains(&asked.as_str())))
            }
            _ => self.read_node(node),
        }
    }

    const fn truth(&self, is_true: bool) -> Value {
        Value::Integer(if is_true { self.fit(u64::MAX) } else { 0 })
    }

    fn read_node(&mut self, node: NodeId) -> Result<Value, Error> {
        match self.names.object(node) {
            Object::Value(value) => Ok(value.clone()),
            Object::Field(field) => {
                let field = *field;
                self.read_field(&field)
            }
            Object::Slice { bytes, first_bit, bits } => {
                let found = read_bits(&bytes.borrow(), *first_bit, *bits);
                let bits = *bits;
                Ok(self.value_of_bits(found, bits))
            }
            _ => Ok(Value::Node(node)),
        }
    }

    fn write_node(&mut self, node: NodeId, value: Value, is_copy: bool) -> Result<(), Error> {
        let width = self.width();
        match self.names.object(node) {
            Object::Field(field) if !is_copy => {
                let field = *field;
                self.write_field(&field, &value)
            }
            Object::Slice { bytes, first_bit, bits } if !is_copy => {
                let new = convert::bytes(&value, size_of::<u64>())?;
                write_bits(&mut bytes.borrow_mut(), *first_bit, *bits, &new);
                Ok(())
            }
            Object::Value(old) if !is_copy => {
                let new = convert::like(old, value, width)?;
                self.names.set(node, Object::Value(new));
                Ok(())
            }
            Object::Value(_) | Object::Field(_) | Object::Slice { .. } => {
                self.names.set(node, Object::Value(value.detached()));
                Ok(())
            }
            _ => Err(Error::WrongType),
        }
    }

    fn charge(&mut self, value: &Value) -> Result<(), Error> {
        let size = value.size();
        self.copied = self.copied.saturating_add(size);
        match size > LARGEST_OBJECT || self.copied > MOST_COPIED {
            true => Err(Error::TooLarge),
            false => Ok(()),
        }
    }

    fn store(&mut self, target: &Target, value: Value, is_copy: bool) -> Result<(), Error> {
        self.charge(&value)?;
        match target {
            Target::Discard => Ok(()),
            Target::Variable(variable) => {
                *variable.borrow_mut() = value.detached();
                Ok(())
            }
            Target::Argument(variable) => {
                let held = variable.borrow().clone();
                match held.is_reference() {
                    true => self.store_through(&held, value),
                    false => {
                        *variable.borrow_mut() = value.detached();
                        Ok(())
                    }
                }
            }
            Target::Node(node) => self.write_node(*node, value, is_copy),
            Target::Item(place) => self.store_through(place, value),
        }
    }

    fn store_through(&mut self, place: &Value, value: Value) -> Result<(), Error> {
        match place {
            Value::Item(items, index) => {
                let new = value.detached();
                let mut items = items.try_borrow_mut().map_err(|_| Error::Refused)?;
                *items.get_mut(*index).ok_or(Error::OutOfRange)? = new;
                Ok(())
            }
            Value::Byte(bytes, index) => {
                let new = convert::integer(&value)? as u8;
                *bytes.borrow_mut().get_mut(*index).ok_or(Error::OutOfRange)? = new;
                Ok(())
            }
            Value::Variable(variable) => {
                *variable.borrow_mut() = value.detached();
                Ok(())
            }
            Value::Node(node) => self.write_node(*node, value, false),
            _ => Err(Error::WrongType),
        }
    }

    fn follow(&mut self, place: &Value) -> Result<Value, Error> {
        match place {
            Value::Item(items, index) => {
                let found = items.borrow().get(*index).cloned().ok_or(Error::OutOfRange)?;
                match found {
                    Value::Named(scope, path) => {
                        let node = self.names.find(scope, &path).ok_or(Error::NotFound)?;
                        self.read_node(node)
                    }
                    other => Ok(other),
                }
            }
            Value::Byte(bytes, index) => {
                let byte = bytes.borrow().get(*index).copied().ok_or(Error::OutOfRange)?;
                Ok(Value::Integer(byte.into()))
            }
            Value::Variable(variable) => Ok(variable.borrow().clone()),
            Value::Node(node) => self.read_node(*node),
            Value::Named(scope, path) => {
                let node = self.names.find(*scope, path).ok_or(Error::NotFound)?;
                self.read_node(node)
            }
            Value::Text(text) => {
                let node = self.find(text).ok_or(Error::NotFound)?;
                self.read_node(node)
            }
            _ => Err(Error::WrongType),
        }
    }

    fn run_block(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Flow, Error> {
        while !reader.is_done() {
            match self.term(reader, frame)? {
                Flow::Next(_) => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Next(Value::Nothing))
    }

    fn operand(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Value, Error> {
        match self.term(reader, frame)? {
            Flow::Next(value) => Ok(value),
            _ => Err(Error::WrongType),
        }
    }

    fn integer(&mut self, reader: &mut Reader, frame: &Frame) -> Result<u64, Error> {
        let value = self.operand(reader, frame)?;
        convert::integer(&value).map(|value| self.fit(value))
    }

    fn term(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Flow, Error> {
        self.steps += 1;
        if self.steps > MOST_STEPS {
            return Err(Error::TooLong);
        }
        if self.terms >= DEEPEST_TERM {
            return Err(Error::TooDeep);
        }
        self.terms += 1;
        let outcome = self.plain_term(reader, frame);
        self.terms -= 1;
        outcome
    }

    fn plain_term(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Flow, Error> {
        if starts_name(reader.peek()?) {
            return self.name(reader, frame).map(Flow::Next);
        }
        let opcode = reader.byte()?;
        let value = match opcode {
            0x00 => Value::Integer(0),
            0x01 => Value::Integer(1),
            0xff => Value::Integer(self.fit(u64::MAX)),
            0x0a => Value::Integer(reader.integer(1)?),
            0x0b => Value::Integer(reader.integer(2)?),
            0x0c => Value::Integer(reader.integer(4)?),
            0x0e => Value::Integer(reader.integer(8)?),
            0x0d => Value::Text(String::from_utf8_lossy(&reader.string()?).into_owned()),
            0x11 => self.buffer(reader, frame)?,
            0x12 | 0x13 => self.package(reader, frame, opcode == 0x13)?,
            0x06 | 0x08 | 0x10 | 0x14 | 0x15 => {
                self.define(opcode, reader, frame)?;
                Value::Nothing
            }
            EXTENDED => self.extended(reader, frame)?,
            LOCAL_FIRST..=LOCAL_LAST => frame.locals[usize::from(opcode - LOCAL_FIRST)].borrow().clone(),
            ARGUMENT_FIRST..=ARGUMENT_LAST => frame.arguments[usize::from(opcode - ARGUMENT_FIRST)].borrow().clone(),
            0xa0 => return self.condition(reader, frame),
            0xa1 => {
                reader.package()?;
                Value::Nothing
            }
            0xa2 => return self.repeat(reader, frame),
            0xa3 | 0xcc => Value::Nothing,
            0xa4 => return self.operand(reader, frame).map(Flow::Return),
            0xa5 => return Ok(Flow::Break),
            0x9f => return Ok(Flow::Continue),
            _ => self.operation(opcode, reader, frame)?,
        };
        Ok(Flow::Next(value))
    }

    fn name(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Value, Error> {
        let path = reader.path()?;
        let node = self.names.find(frame.scope, &path).ok_or(Error::NotFound)?;
        let count = match self.names.object(node) {
            Object::Method { arguments, .. } => usize::from(*arguments),
            Object::KnowsSystems => 1,
            _ => return self.read_node(node),
        };
        let mut arguments = Vec::with_capacity(count);
        for _ in 0..count {
            arguments.push(self.operand(reader, frame)?);
        }
        self.evaluate(node, arguments)
    }

    fn condition(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Flow, Error> {
        let mut inside = reader.package()?;
        let is_true = self.integer(&mut inside, frame)? != 0;
        let mut otherwise = match reader.peek() {
            Ok(0xa1) => {
                reader.byte()?;
                Some(reader.package()?)
            }
            _ => None,
        };
        match (is_true, &mut otherwise) {
            (true, _) => self.run_block(&mut inside, frame),
            (false, Some(otherwise)) => self.run_block(otherwise, frame),
            (false, None) => Ok(Flow::Next(Value::Nothing)),
        }
    }

    fn repeat(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Flow, Error> {
        let inside = reader.package()?;
        let started = self.host.now();
        loop {
            let mut round = inside.clone();
            if self.integer(&mut round, frame)? == 0 {
                break;
            }
            match self.run_block(&mut round, frame)? {
                Flow::Break => break,
                Flow::Return(value) => return Ok(Flow::Return(value)),
                Flow::Next(_) | Flow::Continue => {}
            }
            if self.host.now().saturating_sub(started) > LONGEST_LOOP_US {
                return Err(Error::TooLong);
            }
        }
        Ok(Flow::Next(Value::Nothing))
    }

    fn buffer(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Value, Error> {
        let mut inside = reader.package()?;
        let size = self.integer(&mut inside, frame)?;
        let mut bytes = inside.rest();
        if size > LARGEST_OBJECT {
            return Err(Error::TooLarge);
        }
        bytes.resize(bytes.len().max(size as usize), 0);
        let made = Value::buffer(bytes);
        self.charge(&made)?;
        Ok(made)
    }

    fn package(&mut self, reader: &mut Reader, frame: &Frame, is_variable: bool) -> Result<Value, Error> {
        let mut inside = reader.package()?;
        let count = match is_variable {
            true => self.integer(&mut inside, frame)?,
            false => inside.byte()?.into(),
        };
        if count > LARGEST_OBJECT / size_of::<Value>() as u64 {
            return Err(Error::TooLarge);
        }
        let mut items = Vec::new();
        while !inside.is_done() && (items.len() as u64) < count {
            items.push(match starts_name(inside.peek()?) {
                true => Value::Named(frame.scope, inside.path()?),
                false => self.operand(&mut inside, frame)?,
            });
        }
        items.resize_with(count as usize, Value::default);
        let made = Value::package(items);
        self.charge(&made)?;
        Ok(made)
    }

    fn create(&mut self, frame: &Frame, path: &Path, object: Object) -> Result<NodeId, Error> {
        self.names.create(frame.scope, path, object)
    }

    fn define(&mut self, opcode: u8, reader: &mut Reader, frame: &Frame) -> Result<(), Error> {
        match opcode {
            0x06 => {
                let source = reader.path()?;
                let alias = reader.path()?;
                let target = self.names.find(frame.scope, &source).ok_or(Error::NotFound)?;
                self.create(frame, &alias, Object::Alias(target))?;
            }
            0x08 => {
                let path = reader.path()?;
                let value = self.operand(reader, frame)?;
                self.charge(&value)?;
                self.create(frame, &path, Object::Value(value.detached()))?;
            }
            0x10 => {
                let mut inside = reader.package()?;
                let path = inside.path()?;
                if let Some(scope) = self.names.find(frame.scope, &path) {
                    self.run_inside(&mut inside, frame, scope);
                }
            }
            0x14 => {
                let mut inside = reader.package()?;
                let path = inside.path()?;
                let arguments = inside.byte()? & 0b111;
                let method = Object::Method {
                    arguments,
                    body: inside,
                };
                self.create(frame, &path, method)?;
            }
            _ => {
                reader.path()?;
                reader.integer(2)?;
            }
        }
        Ok(())
    }

    fn run_inside(&mut self, inside: &mut Reader, frame: &Frame, scope: NodeId) {
        let _ = self.run_block(inside, &frame.inside(scope));
    }

    fn extended(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Value, Error> {
        let opcode = reader.byte()?;
        Ok(match opcode {
            0x01 => {
                let path = reader.path()?;
                reader.byte()?;
                self.create(frame, &path, Object::Mutex)?;
                Value::Nothing
            }
            0x02 => {
                let path = reader.path()?;
                self.create(frame, &path, Object::Event(Rc::new(Cell::new(0))))?;
                Value::Nothing
            }
            0x12 => {
                let found = self.reference(reader, frame)?;
                let target = self.target(reader, frame)?;
                let is_found = found.is_some();
                if let Some(found) = found {
                    self.store(&target, found, false)?;
                }
                self.truth(is_found)
            }
            0x13 => {
                let source = self.operand(reader, frame)?;
                let first_bit = self.integer(reader, frame)?;
                let bits = self.integer(reader, frame)?;
                self.slice(reader, frame, source, first_bit, bits)?;
                Value::Nothing
            }
            0x21 => {
                let time = self.integer(reader, frame)?;
                self.host.pause(time);
                Value::Nothing
            }
            0x22 => {
                let time = self.integer(reader, frame)?;
                self.host.pause(time.saturating_mul(1000).min(LONGEST_LOOP_US));
                Value::Nothing
            }
            0x23 => {
                self.target(reader, frame)?;
                reader.integer(2)?;
                Value::Integer(0)
            }
            0x24 | 0x26 | 0x27 => {
                if let Target::Node(node) = self.target(reader, frame)?
                    && let Object::Event(count) = self.names.object(node)
                {
                    count.set(if opcode == 0x24 {
                        count.get().saturating_add(1)
                    } else {
                        0
                    });
                }
                Value::Nothing
            }
            0x25 => {
                let event = self.target(reader, frame)?;
                self.integer(reader, frame)?;
                let has_come = match event {
                    Target::Node(node) => match self.names.object(node) {
                        Object::Event(count) if count.get() > 0 => {
                            count.set(count.get() - 1);
                            true
                        }
                        _ => false,
                    },
                    _ => false,
                };
                self.truth(!has_come)
            }
            0x28 | 0x29 => {
                let value = self.integer(reader, frame)?;
                let converted = if opcode == 0x28 { from_bcd(value) } else { to_bcd(value) };
                self.result(reader, frame, Value::Integer(converted))?
            }
            0x30 => Value::Integer(REVISION),
            0x31 => Value::Nothing,
            0x32 => {
                reader.byte()?;
                reader.integer(4)?;
                self.integer(reader, frame)?;
                return Err(Error::Refused);
            }
            0x33 => Value::Integer(self.host.now().saturating_mul(10)),
            0x80 => {
                self.define_region(reader, frame)?;
                Value::Nothing
            }
            0x81 | 0x86 | 0x87 => {
                self.define_fields(opcode, reader, frame)?;
                Value::Nothing
            }
            0x82..=0x85 => {
                let mut inside = reader.package()?;
                let path = inside.path()?;
                let object = if opcode == 0x82 { Object::Device } else { Object::Scope };
                inside.integer(match opcode {
                    0x83 => 6,
                    0x84 => 3,
                    _ => 0,
                })?;
                let node = self.create(frame, &path, object)?;
                self.run_inside(&mut inside, frame, node);
                Value::Nothing
            }
            _ => return Err(Error::UnknownOpcode(opcode)),
        })
    }

    fn define_region(&mut self, reader: &mut Reader, frame: &Frame) -> Result<(), Error> {
        let path = reader.path()?;
        let space = match reader.byte()? {
            0 => RegionSpace::Fixed(Space::Memory),
            1 => RegionSpace::Fixed(Space::Port),
            2 => RegionSpace::PciConfig,
            3 => RegionSpace::Fixed(Space::EmbeddedController),
            5 => RegionSpace::Fixed(Space::Cmos),
            _ => RegionSpace::Unsupported,
        };
        let offset = self.integer(reader, frame)?;
        let length = self.integer(reader, frame)?;
        let region = Region { space, offset, length };
        self.create(frame, &path, Object::Region(region)).map(drop)
    }

    fn define_fields(&mut self, opcode: u8, reader: &mut Reader, frame: &Frame) -> Result<(), Error> {
        let mut inside = reader.package()?;
        let path = inside.path()?;
        let first = self.names.find(frame.scope, &path).ok_or(Error::NotFound)?;
        let source = match opcode {
            0x81 => Source::Region(first),
            _ => {
                let path = inside.path()?;
                let second = self.names.find(frame.scope, &path).ok_or(Error::NotFound)?;
                match opcode {
                    0x86 => Source::Indexed {
                        index: first,
                        data: second,
                    },
                    _ => Source::Banked {
                        region: first,
                        bank: second,
                        value: self.integer(&mut inside, frame)?,
                    },
                }
            }
        };
        let mut flags = inside.byte()?;
        let mut at = 0u64;
        while !inside.is_done() {
            match inside.peek()? {
                0x00 => {
                    inside.byte()?;
                    at = at.saturating_add(inside.length()? as u64);
                }
                0x01 => {
                    inside.byte()?;
                    flags = flags & !0xf | inside.byte()? & 0xf;
                    inside.byte()?;
                }
                0x02 => {
                    inside.byte()?;
                    match inside.peek()? {
                        0x11 => drop(self.operand(&mut inside, frame)?),
                        _ => drop(inside.path()?),
                    }
                }
                0x03 => drop(inside.integer(4)?),
                _ => {
                    let name = inside.segment_name()?;
                    let bits = inside.length()? as u64;
                    let path = Path {
                        segments: alloc::vec![name],
                        ..Path::default()
                    };
                    let field = Field::new(source, at, bits, flags);
                    self.create(frame, &path, Object::Field(field))?;
                    at = at.saturating_add(bits);
                }
            }
        }
        Ok(())
    }

    fn slice(
        &mut self,
        reader: &mut Reader,
        frame: &Frame,
        source: Value,
        first_bit: u64,
        bits: u64,
    ) -> Result<(), Error> {
        let path = reader.path()?;
        let source = match source.is_reference() {
            true => self.follow(&source)?,
            false => source,
        };
        let Value::Buffer(bytes) = source else {
            return Err(Error::WrongType);
        };
        let end = first_bit.checked_add(bits).ok_or(Error::OutOfRange)?;
        if end > bytes.borrow().len() as u64 * 8 {
            return Err(Error::OutOfRange);
        }
        self.create(frame, &path, Object::Slice { bytes, first_bit, bits })
            .map(drop)
    }

    fn reference(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Option<Value>, Error> {
        if starts_name(reader.peek()?) {
            let path = reader.path()?;
            return Ok(self.names.find(frame.scope, &path).map(Value::Node));
        }
        Ok(Some(match self.target(reader, frame)? {
            Target::Variable(variable) | Target::Argument(variable) => Value::Variable(variable),
            Target::Node(node) => Value::Node(node),
            Target::Item(place) => place,
            Target::Discard => Value::Nothing,
        }))
    }

    fn target(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Target, Error> {
        let opcode = reader.peek()?;
        if opcode == 0 {
            reader.byte()?;
            return Ok(Target::Discard);
        }
        if opcode == EXTENDED && reader.peek_second() == Some(0x31) {
            reader.integer(2)?;
            return Ok(Target::Discard);
        }
        if starts_name(opcode) {
            let path = reader.path()?;
            let node = self.names.find(frame.scope, &path).ok_or(Error::NotFound)?;
            return Ok(Target::Node(node));
        }
        match opcode {
            LOCAL_FIRST..=LOCAL_LAST => {
                reader.byte()?;
                Ok(Target::Variable(
                    frame.locals[usize::from(opcode - LOCAL_FIRST)].clone(),
                ))
            }
            ARGUMENT_FIRST..=ARGUMENT_LAST => {
                reader.byte()?;
                Ok(Target::Argument(
                    frame.arguments[usize::from(opcode - ARGUMENT_FIRST)].clone(),
                ))
            }
            0x83 => {
                reader.byte()?;
                self.operand(reader, frame).map(Target::Item)
            }
            _ => self.operand(reader, frame).map(Target::Item),
        }
    }

    fn result(&mut self, reader: &mut Reader, frame: &Frame, value: Value) -> Result<Value, Error> {
        let target = self.target(reader, frame)?;
        self.store(&target, value.clone(), false)?;
        Ok(value)
    }

    fn arithmetic(&mut self, opcode: u8, reader: &mut Reader, frame: &Frame) -> Result<Value, Error> {
        let left = self.integer(reader, frame)?;
        let right = self.integer(reader, frame)?;
        let shift = |by: u64| u32::try_from(by).unwrap_or(u32::MAX);
        let value = match opcode {
            0x72 => left.wrapping_add(right),
            0x74 => left.wrapping_sub(right),
            0x77 => left.wrapping_mul(right),
            0x79 => left.checked_shl(shift(right)).unwrap_or(0),
            0x7a => left.checked_shr(shift(right)).unwrap_or(0),
            0x7b => left & right,
            0x7c => !(left & right),
            0x7d => left | right,
            0x7e => !(left | right),
            0x7f => left ^ right,
            _ => left.checked_rem(right).ok_or(Error::OutOfRange)?,
        };
        let value = Value::Integer(self.fit(value));
        self.result(reader, frame, value)
    }

    fn compare(&mut self, opcode: u8, reader: &mut Reader, frame: &Frame) -> Result<Value, Error> {
        let left = self.operand(reader, frame)?;
        let right = self.operand(reader, frame)?;
        let width = self.width();
        let order = match &left {
            Value::Integer(left) => left.cmp(&self.fit(convert::integer(&right)?)),
            Value::Text(left) => left.as_str().cmp(&convert::text(&right, width, false)?),
            Value::Buffer(left) => left.borrow().as_slice().cmp(&convert::bytes(&right, width)?),
            _ => return Err(Error::WrongType),
        };
        Ok(self.truth(match opcode {
            0x93 => order.is_eq(),
            0x94 => order.is_gt(),
            _ => order.is_lt(),
        }))
    }

    fn operation(&mut self, opcode: u8, reader: &mut Reader, frame: &Frame) -> Result<Value, Error> {
        let width = self.width();
        match opcode {
            0x70 | 0x9d => {
                let value = self.operand(reader, frame)?;
                let target = self.target(reader, frame)?;
                self.store(&target, value.clone(), opcode == 0x9d)?;
                Ok(value)
            }
            0x71 => self.reference(reader, frame)?.ok_or(Error::NotFound),
            0x72 | 0x74 | 0x77 | 0x79..=0x7f | 0x85 => self.arithmetic(opcode, reader, frame),
            0x73 => {
                let left = self.operand(reader, frame)?;
                let right = self.operand(reader, frame)?;
                let joined = join(&left, &right, width)?;
                self.result(reader, frame, joined)
            }
            0x75 | 0x76 => {
                let target = self.target(reader, frame)?;
                let old = match &target {
                    Target::Variable(variable) | Target::Argument(variable) => variable.borrow().clone(),
                    Target::Node(node) => self.read_node(*node)?,
                    Target::Item(place) => self.follow(place)?,
                    Target::Discard => return Err(Error::WrongType),
                };
                let old = convert::integer(&old)?;
                let new = if opcode == 0x75 {
                    old.wrapping_add(1)
                } else {
                    old.wrapping_sub(1)
                };
                let new = Value::Integer(self.fit(new));
                self.store(&target, new.clone(), false)?;
                Ok(new)
            }
            0x78 => {
                let left = self.integer(reader, frame)?;
                let right = self.integer(reader, frame)?;
                let rest = left.checked_rem(right).ok_or(Error::OutOfRange)?;
                self.result(reader, frame, Value::Integer(rest))?;
                self.result(reader, frame, Value::Integer(left / right))
            }
            0x80..=0x82 => {
                let value = self.integer(reader, frame)?;
                let answer = match (opcode, value) {
                    (0x80, _) => self.fit(!value),
                    (_, 0) => 0,
                    (0x81, _) => u64::from(u64::BITS - value.leading_zeros()),
                    _ => u64::from(value.trailing_zeros()) + 1,
                };
                self.result(reader, frame, Value::Integer(answer))
            }
            0x83 => {
                let place = self.operand(reader, frame)?;
                self.follow(&place)
            }
            0x84 => {
                let mut left = convert::bytes(&self.operand(reader, frame)?, width)?;
                let right = convert::bytes(&self.operand(reader, frame)?, width)?;
                left.truncate(left.len().saturating_sub(2));
                left.extend(right);
                self.result(reader, frame, Value::buffer(left))
            }
            0x86 => {
                let device = self.target(reader, frame)?;
                let code = self.integer(reader, frame)?;
                if let Target::Node(node) = device {
                    self.notices.push((node, code));
                }
                Ok(Value::Nothing)
            }
            0x87 => {
                let object = self.thing(reader, frame)?;
                let size = match &object {
                    Value::Text(text) => text.len(),
                    Value::Buffer(bytes) => bytes.borrow().len(),
                    Value::Package(items) => items.borrow().len(),
                    _ => return Err(Error::WrongType),
                };
                Ok(Value::Integer(size as u64))
            }
            0x88 => {
                let object = self.operand(reader, frame)?;
                let index = usize::try_from(self.integer(reader, frame)?).map_err(|_| Error::OutOfRange)?;
                let object = match object.is_reference() {
                    true => self.follow(&object)?,
                    false => object,
                };
                let place = match object {
                    Value::Package(items) if index < items.borrow().len() => Value::Item(items, index),
                    Value::Buffer(bytes) if index < bytes.borrow().len() => Value::Byte(bytes, index),
                    Value::Text(text) if index < text.len() => {
                        Value::Byte(Rc::new(RefCell::new(text.into_bytes())), index)
                    }
                    Value::Package(_) | Value::Buffer(_) | Value::Text(_) => return Err(Error::OutOfRange),
                    _ => return Err(Error::WrongType),
                };
                self.result(reader, frame, place)
            }
            0x89 => self.search(reader, frame),
            0x8a..=0x8d | 0x8f => {
                let source = self.operand(reader, frame)?;
                let index = self.integer(reader, frame)?;
                let bits = match opcode {
                    0x8a => 32,
                    0x8b => 16,
                    0x8c => 8,
                    0x8d => 1,
                    _ => 64,
                };
                let first_bit = if opcode == 0x8d { index } else { index.saturating_mul(8) };
                self.slice(reader, frame, source, first_bit, bits)?;
                Ok(Value::Nothing)
            }
            0x8e => self.kind(reader, frame),
            0x90 | 0x91 => {
                let left = self.integer(reader, frame)? != 0;
                let right = self.integer(reader, frame)? != 0;
                Ok(self.truth(if opcode == 0x90 { left && right } else { left || right }))
            }
            0x92 => {
                let is_true = self.integer(reader, frame)? != 0;
                Ok(self.truth(!is_true))
            }
            0x93..=0x95 => self.compare(opcode, reader, frame),
            0x96..=0x99 => {
                let value = self.operand(reader, frame)?;
                let converted = match (opcode, &value) {
                    (0x96, _) => Value::buffer(convert::bytes(&value, width)?),
                    (0x97, _) => Value::Text(convert::text(&value, width, true)?),
                    (0x98, _) => Value::Text(convert::text(&value, width, false)?),
                    (_, Value::Text(text)) => Value::Integer(self.fit(convert::from_any_base(text))),
                    _ => Value::Integer(self.fit(convert::integer(&value)?)),
                };
                self.result(reader, frame, converted)
            }
            0x9c => {
                let bytes = convert::bytes(&self.operand(reader, frame)?, width)?;
                let most = self.integer(reader, frame)?;
                let letters = bytes.iter().take(usize::try_from(most).unwrap_or(usize::MAX));
                let letters: Vec<u8> = letters.copied().take_while(|&byte| byte != 0).collect();
                let text = String::from_utf8_lossy(&letters).into_owned();
                self.result(reader, frame, Value::Text(text))
            }
            0x9e => {
                let source = self.operand(reader, frame)?;
                let first = usize::try_from(self.integer(reader, frame)?).unwrap_or(usize::MAX);
                let count = usize::try_from(self.integer(reader, frame)?).unwrap_or(usize::MAX);
                let part = match &source {
                    Value::Text(text) => Value::Text(text.chars().skip(first).take(count).collect()),
                    other => {
                        let bytes = convert::bytes(other, width)?;
                        Value::buffer(bytes.into_iter().skip(first).take(count).collect())
                    }
                };
                self.result(reader, frame, part)
            }
            _ => Err(Error::UnknownOpcode(opcode)),
        }
    }

    fn thing(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Value, Error> {
        let found = self.reference(reader, frame)?.ok_or(Error::NotFound)?;
        let value = self.follow(&found)?;
        match value {
            Value::Item(..) | Value::Variable(_) => self.follow(&value),
            other => Ok(other),
        }
    }

    fn kind(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Value, Error> {
        let found = self.reference(reader, frame)?.ok_or(Error::NotFound)?;
        let node = match &found {
            Value::Node(node) => Some(*node),
            other => match self.follow(other) {
                Ok(Value::Node(node)) => Some(node),
                _ => None,
            },
        };
        let special = node.and_then(|node| match self.names.object(node) {
            Object::Field(_) => Some(5),
            Object::Device => Some(6),
            Object::Event(_) => Some(7),
            Object::Method { .. } | Object::KnowsSystems => Some(8),
            Object::Mutex => Some(9),
            Object::Region(_) => Some(10),
            Object::Slice { .. } => Some(14),
            _ => None,
        });
        let kind = match special {
            Some(kind) => kind,
            None => match self.follow(&found)? {
                Value::Integer(_) => 1,
                Value::Text(_) => 2,
                Value::Buffer(_) => 3,
                Value::Package(_) => 4,
                _ => 0,
            },
        };
        Ok(Value::Integer(kind))
    }

    fn search(&mut self, reader: &mut Reader, frame: &Frame) -> Result<Value, Error> {
        let items = self.operand(reader, frame)?.items().ok_or(Error::WrongType)?;
        let mut tests = [(0u8, 0u64); 2];
        for test in &mut tests {
            *test = (reader.byte()?, self.integer(reader, frame)?);
        }
        let start = usize::try_from(self.integer(reader, frame)?).unwrap_or(usize::MAX);
        let passes = |item: u64, (operator, wanted): (u8, u64)| match operator {
            0 => true,
            1 => item == wanted,
            2 => item <= wanted,
            3 => item < wanted,
            4 => item >= wanted,
            _ => item > wanted,
        };
        let found =
            items.iter().enumerate().skip(start).find(|(_, item)| {
                convert::integer(item).is_ok_and(|item| tests.iter().all(|&test| passes(item, test)))
            });
        Ok(Value::Integer(found.map_or(self.fit(u64::MAX), |(at, _)| at as u64)))
    }
}

fn join(left: &Value, right: &Value, width: usize) -> Result<Value, Error> {
    Ok(match left {
        Value::Text(text) => Value::Text(text.clone() + &convert::text(right, width, false)?),
        _ => {
            let mut bytes = convert::bytes(left, width)?;
            bytes.extend(convert::bytes(right, width)?);
            if bytes.len() as u64 > LARGEST_OBJECT {
                return Err(Error::TooLarge);
            }
            Value::buffer(bytes)
        }
    })
}

fn from_bcd(value: u64) -> u64 {
    (0..16).rev().fold(0u64, |all, digit| {
        all.wrapping_mul(10).wrapping_add(value >> (4 * digit) & 0xf)
    })
}

fn to_bcd(mut value: u64) -> u64 {
    let mut digits = 0;
    for place in 0..16 {
        digits |= (value % 10) << (4 * place);
        value /= 10;
    }
    digits
}
