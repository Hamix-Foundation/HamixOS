use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum Ty {
    Void,
    Bool,
    Int,
    Float,
    Vector(u8),
    Ints(u8),
    Bools(u8),
    Matrix(u8),
    Sampler,
    Cube,
    Struct(Rc<Struct>),
    Array(Rc<Self>, u32),
}

#[derive(Debug, PartialEq)]
pub struct Struct {
    pub name: String,
    pub number: usize,
    pub fields: Vec<(String, Ty)>,
}

impl Ty {
    pub fn width(&self) -> usize {
        match self {
            Self::Void | Self::Sampler | Self::Cube => 0,
            Self::Bool | Self::Int | Self::Float => 1,
            Self::Vector(n) | Self::Ints(n) | Self::Bools(n) => *n as usize,
            Self::Matrix(n) => *n as usize * *n as usize,
            Self::Struct(s) => s.fields.iter().map(|f| f.1.width()).sum(),
            Self::Array(inner, count) => inner.width() * *count as usize,
        }
    }

    pub fn slots(&self) -> u32 {
        match self {
            Self::Void | Self::Sampler | Self::Cube => 0,
            Self::Matrix(n) => u32::from(*n),
            Self::Struct(s) => s.fields.iter().map(|f| f.1.slots()).sum(),
            Self::Array(inner, count) => inner.slots() * count,
            _ => 1,
        }
    }

    pub fn element(&self) -> Option<Self> {
        Some(match self {
            Self::Vector(_) => Self::Float,
            Self::Ints(_) => Self::Int,
            Self::Bools(_) => Self::Bool,
            Self::Matrix(n) => Self::Vector(*n),
            Self::Array(inner, _) => (**inner).clone(),
            _ => return None,
        })
    }

    pub fn length(&self) -> u32 {
        match self {
            Self::Vector(n) | Self::Ints(n) | Self::Bools(n) | Self::Matrix(n) => u32::from(*n),
            Self::Array(_, count) => *count,
            _ => 1,
        }
    }

    pub fn scalar(&self) -> Self {
        match self {
            Self::Int | Self::Ints(_) => Self::Int,
            Self::Bool | Self::Bools(_) => Self::Bool,
            _ => Self::Float,
        }
    }

    pub fn of(scalar: &Self, count: u8) -> Self {
        match (scalar, count) {
            (scalar, 1) => scalar.clone(),
            (Self::Int, n) => Self::Ints(n),
            (Self::Bool, n) => Self::Bools(n),
            (_, n) => Self::Vector(n),
        }
    }

    pub const fn is_scalar(&self) -> bool {
        matches!(self, Self::Bool | Self::Int | Self::Float)
    }

    pub const fn is_vector(&self) -> bool {
        matches!(self, Self::Vector(_) | Self::Ints(_) | Self::Bools(_))
    }

    pub fn has_sampler(&self) -> bool {
        match self {
            Self::Sampler | Self::Cube => true,
            Self::Struct(s) => s.fields.iter().any(|f| f.1.has_sampler()),
            Self::Array(inner, _) => inner.has_sampler(),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Local,
    Private,
    Uniform,
    Attribute,
    Varying,
    Position,
    PointSize,
    Output,
    Place,
    Facing,
    PointPlace,
}

#[derive(Clone, Debug)]
pub struct Var {
    pub name: String,
    pub ty: Ty,
    pub role: Role,
    pub is_const: bool,
}

pub type VarId = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Less,
    More,
    AtMost,
    AtLeast,
    Same,
    Differs,
    And,
    Or,
    Xor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Known {
    Radians,
    Degrees,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Atan2,
    Pow,
    Exp,
    Log,
    Exp2,
    Log2,
    Sqrt,
    InverseSqrt,
    Abs,
    Sign,
    Floor,
    Ceil,
    Fract,
    Mod,
    Min,
    Max,
    Clamp,
    Mix,
    Step,
    Smoothstep,
    Length,
    Distance,
    Dot,
    Cross,
    Normalize,
    FaceForward,
    Reflect,
    Refract,
    Multiply,
    Less,
    More,
    AtMost,
    AtLeast,
    Equal,
    Unequal,
    Any,
    All,
    Not,
    Sample,
    SampleLevel,
    AcrossChange,
    AlongChange,
    Change,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Number(f32),
    Var(VarId),
    Field(Box<Expr>, usize),
    Index(Box<Expr>, Box<Expr>),
    Swizzle(Box<Expr>, Vec<u8>),
    Negate(Box<Expr>),
    Not(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Select(Box<Expr>, Box<Expr>, Box<Expr>),
    Known(Known, Vec<Expr>),
    Call(usize, Vec<Expr>),
    Build(Vec<Expr>),
    Assign(Box<Expr>, Box<Expr>),
    Step(Box<Expr>, f32, bool),
    Both(Box<Expr>, Box<Expr>),
}

#[derive(Clone, Debug)]
pub struct Expr {
    pub kind: Kind,
    pub ty: Ty,
}

#[derive(Clone, Debug)]
pub enum Statement {
    Expr(Expr),
    Declare(VarId, Option<Expr>),
    If(Expr, Vec<Self>, Vec<Self>),
    Loop {
        test: Option<Expr>,
        step: Option<Expr>,
        body: Vec<Self>,
        tests_last: bool,
    },
    Block(Vec<Self>),
    Return(Option<Expr>),
    Break,
    Continue,
    Discard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    In,
    Out,
    Both,
}

#[derive(Clone, Debug)]
pub struct Function {
    pub name: String,
    pub params: Vec<(VarId, Pass)>,
    pub result: Ty,
    pub body: Option<Vec<Statement>>,
}

#[derive(Debug, Default)]
pub struct Module {
    pub structs: Vec<Rc<Struct>>,
    pub vars: Vec<Var>,
    pub functions: Vec<Function>,
    pub globals: Vec<(VarId, Option<Expr>)>,
    pub main: usize,
}
