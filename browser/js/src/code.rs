use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use crate::ast::{Binary, BindingKind};
use crate::heap::Key;
use crate::value::{Obj, Shared, Value};

pub type Target = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberKind {
    Method,
    Getter,
    Setter,
}

#[derive(Clone, Copy, Debug)]
pub enum Op {
    Const(u32),
    Int(i32),
    Undefined,
    Null,
    True,
    False,
    Hole,
    This,
    StrictThis,
    NewTarget,
    Callee,
    Pop,
    Dup,
    Dup2,
    Swap,
    Pick(u32),
    GetLocal(u32),
    GetLocals(u16, u16),
    GetLocalField(u16, u32),
    GetThisField(u32),
    Combine(Binary, u16, u16, u16),
    StepLocal(u16, i16),
    SetLocal(u32),
    PopLocal(u32),
    GetCell(u32),
    SetCell(u32),
    InitCell(u32),
    NewCell(u32),
    BoxLocal(u32),
    CopyCell(u32),
    GetUp(u32),
    SetUp(u32),
    GetGlobal(u32),
    SetGlobal(u32),
    TypeofGlobal(u32),
    DeclareVar(u32),
    DeclareLexical(u32),
    InitLexical(u32),
    ConstAssign(u32),
    GetField(u32),
    GetMethod(u32),
    SetField(u32),
    GetIndex,
    GetIndexMethod,
    SetIndex,
    GetSuper,
    SetSuper,
    Delete,
    SetHome(u32),
    DefineField(u32),
    DefineComputed,
    DefineAccessor(MemberKind),
    SpreadObject,
    NewObject(u32),
    NewArray(u32),
    Append,
    AppendHole,
    AppendSpread,
    RestObject(u32),
    RestArguments(u32),
    Arguments,
    Binary(Binary),
    BinaryInt(Binary, i16),
    Negate,
    ToNumber,
    ToNumeric,
    Not,
    BitNot,
    Typeof,
    Increment(i32),
    Jump(Target),
    JumpIfFalse(Target),
    JumpUnless(Binary, Target),
    JumpUnlessInt(Binary, u16, i32, Target),
    JumpUnlessLocals(Binary, u16, u16, Target),
    JumpIfTrue(Target),
    JumpIfFalseKeep(Target),
    JumpIfTrueKeep(Target),
    JumpIfPresentKeep(Target),
    JumpIfNullish(Target),
    JumpIfCalleeNullish(Target),
    JumpIfDefined(Target),
    Call(u32),
    CallSpread,
    Eval(u32, u32),
    New(u32),
    NewSpread,
    SuperCall(u32),
    SuperSpread,
    SuperForward,
    Closure(u32),
    MakeClass(bool),
    ClassMember(MemberKind, bool),
    ClassField(bool),
    ClassBlock,
    ToKey,
    TemplateObject(u32),
    Regex(u32),
    Join(u32),
    Iterate,
    IterateAsync,
    IterNext(u32, Target),
    IterResult(Target),
    IterCallNext(u32),
    IterTake(u32),
    IterRest(u32),
    IterClose(u32),
    IterAbort(u32),
    ForInKeys,
    PushTry(Target),
    PushFinally(Target),
    PopTry,
    Throw,
    Return,
    Yield,
    YieldAll,
    Await,
    CheckObject,
    PrivateIn(u32),
}

const _: () = assert!(std::mem::size_of::<Op>() <= 12);

#[derive(Clone, Copy, Debug)]
pub struct Capture {
    pub is_local: bool,
    pub index: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Cache {
    pub shape: u32,
    pub holder: u32,
    pub slot: u32,
    pub epoch: u32,
}

pub const NO_SHAPE: u32 = u32::MAX;
const WAYS: usize = 4;

pub struct Ways {
    first: Cell<Cache>,
    others: OnceCell<Box<[Cell<Cache>; WAYS - 1]>>,
}

fn no_cache() -> Cell<Cache> {
    Cell::new(Cache {
        shape: NO_SHAPE,
        ..Cache::default()
    })
}

impl Ways {
    fn new() -> Self {
        Self {
            first: no_cache(),
            others: OnceCell::new(),
        }
    }

    pub fn first(&self) -> &Cell<Cache> {
        &self.first
    }

    fn each(&self) -> impl Iterator<Item = &Cell<Cache>> {
        std::iter::once(&self.first).chain(self.others.get().into_iter().flat_map(|o| o.iter()))
    }

    #[inline]
    pub fn known(&self, shape: u32) -> Option<Cache> {
        let first = self.first.get();
        match first.shape == shape {
            true => Some(first),
            false => self.each().skip(1).map(Cell::get).find(|c| c.shape == shape),
        }
    }

    pub fn keep(&self, entry: Cache) {
        if let Some(way) = self.each().find(|w| w.get().shape == entry.shape) {
            return way.set(entry);
        }
        let older = self.first.replace(entry);
        if older.shape == NO_SHAPE {
            return;
        }
        let others = self
            .others
            .get_or_init(|| Box::new(std::array::from_fn(|_| no_cache())));
        for at in (1..others.len()).rev() {
            others[at].set(others[at - 1].get());
        }
        others[0].set(older);
    }
}
pub const OWN_HOLDER: u32 = u32::MAX;
pub const ABSENT: u32 = u32::MAX - 1;

pub struct TemplateParts {
    pub cooked: Vec<Value>,
    pub raw: Vec<Value>,
}

#[derive(Clone)]
pub struct Visible {
    pub name: Rc<str>,
    pub kind: BindingKind,
    pub from: Capture,
}

pub struct Site {
    pub visible: Vec<Visible>,
    pub is_in_function: bool,
}

pub struct Proto {
    pub name: Rc<str>,
    pub code: Vec<Op>,
    pub constants: Vec<Value>,
    pub names: Vec<Key>,
    pub caches: OnceCell<Box<[Ways]>>,
    pub(crate) loops: RefCell<Vec<crate::jit::Loop>>,
    pub functions: Vec<Rc<Proto>>,
    pub templates: Vec<TemplateParts>,
    pub template_objects: Vec<Cell<Option<Obj>>>,
    pub regexes: Vec<(Rc<str>, Rc<str>)>,
    pub captures: Vec<Capture>,
    pub sites: Vec<Site>,
    pub params: u32,
    pub length: u32,
    pub locals: u32,
    pub keeps_arguments: bool,
    pub is_arrow: bool,
    pub is_async: bool,
    pub is_generator: bool,
    pub is_constructor: bool,
    pub is_class: bool,
    pub is_derived: bool,
    pub source: Rc<str>,
    pub text: (u32, u32),
    pub places: Vec<(u32, u32)>,
}

impl Proto {
    pub fn cache(&self, name: u32) -> Option<&Ways> {
        let caches = self
            .caches
            .get_or_init(|| self.names.iter().map(|_| Ways::new()).collect());
        caches.get(name as usize)
    }

    pub fn shrink(&mut self) {
        self.code.shrink_to_fit();
        self.constants.shrink_to_fit();
        self.names.shrink_to_fit();
        self.functions.shrink_to_fit();
        self.captures.shrink_to_fit();
        self.places.shrink_to_fit();
    }
}

pub struct Closure {
    pub proto: Rc<Proto>,
    pub cells: Rc<[Shared]>,
    pub this: Value,
    pub home: Option<Obj>,
    pub fields: Vec<(Value, Value)>,
    pub is_ready: bool,
}
