use std::collections::HashMap;
use std::rc::Rc;

use crate::big::Big;

pub type Name = Rc<str>;
pub type ScopeId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unary {
    Minus,
    Plus,
    Not,
    BitNot,
    Typeof,
    Void,
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Exp,
    Shl,
    Shr,
    UShr,
    BitAnd,
    BitOr,
    BitXor,
    Eq,
    Ne,
    StrictEq,
    StrictNe,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    InstanceOf,
}

impl Binary {
    pub const fn compares(self) -> bool {
        matches!(
            self,
            Self::Eq | Self::Ne | Self::StrictEq | Self::StrictNe | Self::Lt | Self::Le | Self::Gt | Self::Ge
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Logical {
    And,
    Or,
    Nullish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignOp {
    Plain,
    Binary(Binary),
    Logical(Logical),
}

#[derive(Clone, Debug)]
pub enum Key {
    Name(Name),
    Number(f64),
    Computed(Box<Expr>),
    Private(Name),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Value,
    Method,
    Getter,
    Setter,
}

#[derive(Clone, Debug)]
pub enum Property {
    Pair(Key, Expr, Role),
    Shorthand(Name, u32),
    Defaulted(Name, u32, Expr),
    Spread(Expr),
}

#[derive(Clone, Debug)]
pub struct Member {
    pub key: Key,
    pub is_static: bool,
    pub role: MemberRole,
}

#[derive(Clone, Debug)]
pub enum MemberRole {
    Function(Role, Box<Function>),
    Field(Option<Box<Function>>),
    Block(Box<Function>),
}

#[derive(Clone, Debug)]
pub struct Class {
    pub name: Option<Name>,
    pub scope: ScopeId,
    pub parent: Option<Box<Expr>>,
    pub constructor: Option<Box<Function>>,
    pub members: Vec<Member>,
    pub text: (u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FunctionKind {
    Normal,
    Arrow,
    Method,
    Constructor,
    DerivedConstructor,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: Name,
    pub kind: FunctionKind,
    pub is_async: bool,
    pub is_generator: bool,
    pub params: Vec<Pattern>,
    pub body: Vec<Statement>,
    pub scope: ScopeId,
    pub own_name: bool,
    pub text: (u32, u32),
}

#[derive(Clone, Debug)]
pub struct Template {
    pub cooked: Vec<Option<Rc<[u16]>>>,
    pub raw: Vec<Name>,
}

#[derive(Clone, Debug)]
pub enum Expr {
    Null,
    Bool(bool),
    Number(f64),
    Big(Rc<Big>),
    String(Rc<[u16]>),
    Template(Vec<Rc<[u16]>>, Vec<Expr>),
    Tagged(Box<Expr>, Template, Vec<Expr>),
    Regex(Name, Name),
    Name(Name, u32),
    This(bool),
    NewTarget,
    Array(Vec<Option<Expr>>),
    Object(Vec<Property>),
    Function(Box<Function>),
    Class(Box<Class>),
    Unary(Unary, Box<Expr>),
    Update {
        grows: bool,
        prefix: bool,
        target: Box<Expr>,
    },
    Binary(Binary, Box<Expr>, Box<Expr>),
    Logical(Logical, Box<Expr>, Box<Expr>),
    Assign(AssignOp, Box<Pattern>, Box<Expr>),
    Condition(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>, u32),
    New(Box<Expr>, Vec<Expr>, u32),
    Super(Vec<Expr>),
    SuperMember(Box<Key>),
    Member(Box<Expr>, Box<Key>, u32),
    OptionalMember(Box<Expr>, Box<Key>, u32),
    OptionalCall(Box<Expr>, Vec<Expr>, u32),
    Chain(Box<Expr>),
    PrivateIn(Name, Box<Expr>),
    Spread(Box<Expr>),
    Sequence(Vec<Expr>),
    Yield(Option<Box<Expr>>, bool),
    Await(Box<Expr>),
}

#[derive(Clone, Debug)]
pub enum Pattern {
    Target(Expr),
    Array(Vec<Option<Pattern>>, Option<Box<Pattern>>),
    Object(Vec<(Key, Pattern)>, Option<Box<Pattern>>),
    Default(Box<Pattern>, Box<Expr>),
    Rest(Box<Pattern>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Declaration {
    Var,
    Let,
    Const,
}

#[derive(Clone, Debug)]
pub enum ForStart {
    Nothing,
    Expr(Expr),
    Declare(Declaration, Vec<(Pattern, Option<Expr>)>),
}

#[derive(Clone, Debug)]
pub struct Loop {
    pub scope: ScopeId,
    pub declaration: Option<Declaration>,
    pub target: Pattern,
    pub source: Expr,
    pub body: Statement,
    pub is_await: bool,
}

#[derive(Clone, Debug)]
pub enum Statement {
    Empty,
    With(ScopeId, Expr, Box<Statement>),
    Expr(Expr, u32),
    Declare(Declaration, Vec<(Pattern, Option<Expr>)>),
    Function(Box<Function>),
    Class(Box<Class>),
    Return(Option<Expr>),
    If(Expr, Box<Statement>, Option<Box<Statement>>),
    For {
        scope: ScopeId,
        start: ForStart,
        test: Option<Expr>,
        step: Option<Expr>,
        body: Box<Statement>,
    },
    ForIn(Box<Loop>),
    ForOf(Box<Loop>),
    While(Expr, Box<Statement>),
    DoWhile(Box<Statement>, Expr),
    Break(Option<Name>),
    Continue(Option<Name>),
    Throw(Expr, u32),
    Try {
        block: Box<Statement>,
        catch: Option<Box<(ScopeId, Option<Pattern>, Statement)>>,
        finally: Option<Box<Statement>>,
    },
    Switch(Expr, ScopeId, Vec<(Option<Expr>, Vec<Statement>)>),
    Labeled(Name, Box<Statement>),
    Block(ScopeId, Vec<Statement>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingKind {
    Var,
    Let,
    Const,
    Function,
    Param,
    SelfName,
    Import,
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub name: Name,
    pub kind: BindingKind,
    pub captured: bool,
}

const MAX_SCANNED: usize = 12;

#[derive(Clone, Debug, Default)]
pub struct Bindings {
    list: Vec<Binding>,
    index: HashMap<Name, usize>,
}

impl Bindings {
    pub fn capture_all(&mut self) {
        self.list.iter_mut().for_each(|b| b.captured = true);
    }

    pub fn position(&self, name: &str) -> Option<usize> {
        match self.list.len() <= MAX_SCANNED {
            true => self.list.iter().position(|b| *b.name == *name),
            false => self.index.get(name).copied(),
        }
    }

    pub fn find(&mut self, name: &str) -> Option<&mut Binding> {
        let at = self.position(name)?;
        self.list.get_mut(at)
    }

    pub fn push(&mut self, binding: Binding) {
        let count = self.list.len();
        if count == MAX_SCANNED {
            self.index = self
                .list
                .iter()
                .enumerate()
                .map(|(at, b)| (b.name.clone(), at))
                .collect();
        }
        if count >= MAX_SCANNED {
            self.index.insert(binding.name.clone(), count);
        }
        self.list.push(binding);
    }
}

impl std::ops::Deref for Bindings {
    type Target = [Binding];

    fn deref(&self) -> &[Binding] {
        &self.list
    }
}

#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub parent: Option<ScopeId>,
    pub is_function: bool,
    pub is_arrow: bool,
    pub bindings: Bindings,
    pub uses: Vec<Name>,
    pub uses_arguments: bool,
    pub calls_eval: bool,
    pub object: Option<Name>,
}

#[derive(Default)]
pub struct Script {
    pub body: Vec<Statement>,
    pub scopes: Vec<Scope>,
    pub imports: HashMap<Name, Name>,
}
