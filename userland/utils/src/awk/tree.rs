use std::rc::Rc;

use super::lexer::Builtin;
use super::pattern::Pattern;
use super::value::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variable {
    Global(usize),
    Local(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Arithmetic {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Power,
}

#[derive(Clone, Copy)]
pub enum Comparison {
    Less,
    AtMost,
    Equal,
    Different,
    AtLeast,
    Greater,
}

pub enum Target {
    Variable(Variable),
    Field(Box<Expr>),
    Element(Variable, Vec<Expr>),
}

pub enum Source {
    Main,
    File(Box<Expr>),
    Command(Box<Expr>),
}

pub enum Expr {
    Constant(Value),
    Pattern(Rc<Pattern>),
    Read(Target),
    Assign(Target, Option<Arithmetic>, Box<Expr>),
    Step {
        target: Target,
        by: f64,
        before: bool,
    },
    Choose(Box<Expr>, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Negate(Box<Expr>),
    Plus(Box<Expr>),
    Arithmetic(Arithmetic, Box<Expr>, Box<Expr>),
    Join(Vec<Expr>),
    Compare(Comparison, Box<Expr>, Box<Expr>),
    Matches {
        text: Box<Expr>,
        pattern: Box<Expr>,
        negated: bool,
    },
    Contains(Vec<Expr>, Variable),
    Call(usize, Vec<Expr>),
    Builtin(Builtin, Vec<Expr>),
    Getline(Source, Option<Target>),
    List(Vec<Expr>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Sink {
    File,
    Append,
    Command,
}

pub struct Output {
    pub values: Vec<Expr>,
    pub sink: Option<(Sink, Expr)>,
}

pub enum Statement {
    Expr(Expr),
    Print(Output),
    Printf(Output),
    Block(Vec<Statement>),
    If(Expr, Box<Statement>, Option<Box<Statement>>),
    While(Expr, Box<Statement>),
    Until(Box<Statement>, Expr),
    For {
        start: Option<Box<Statement>>,
        condition: Option<Expr>,
        step: Option<Box<Statement>>,
        body: Box<Statement>,
    },
    Each(Variable, Variable, Box<Statement>),
    Break,
    Continue,
    Next,
    NextFile,
    Exit(Option<Expr>),
    Return(Option<Expr>),
    Delete(Variable, Option<Vec<Expr>>),
}

pub enum Condition {
    Always,
    When(Expr),
    Between(Expr, Expr),
}

pub struct Rule {
    pub condition: Condition,
    pub action: Option<Statement>,
}

#[derive(Default)]
pub struct Function {
    pub parameters: usize,
    pub arrays: Vec<bool>,
    pub body: Option<Statement>,
}

pub struct Program {
    pub begin: Vec<Statement>,
    pub rules: Vec<Rule>,
    pub end: Vec<Statement>,
    pub functions: Vec<Function>,
    pub globals: Vec<String>,
    pub global_arrays: Vec<bool>,
}
