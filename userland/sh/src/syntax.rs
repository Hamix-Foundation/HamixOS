use std::sync::{Arc, OnceLock};

#[derive(Debug, Clone)]
pub enum Part {
    Literal(String),
    Quoted(String),
    Double(Vec<Part>),
    Param(Box<Param>),
    Command(Arc<Command>),
    Arith(Word),
    Tilde(String),
}

pub type Word = Vec<Part>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamOp {
    Plain,
    Length,
    Default,
    Assign,
    Error,
    Alternative,
    SmallestSuffix,
    LargestSuffix,
    SmallestPrefix,
    LargestPrefix,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub op: ParamOp,
    pub colon: bool,
    pub word: Word,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirOp {
    Input,
    Output,
    Clobber,
    Append,
    ReadWrite,
    DupInput,
    DupOutput,
    Here,
}

#[derive(Debug, Clone)]
pub struct HereDoc {
    pub body: Word,
}

#[derive(Debug, Clone)]
pub struct Redir {
    pub fd: Option<i32>,
    pub op: RedirOp,
    pub target: Word,
    pub here: Option<Arc<OnceLock<HereDoc>>>,
}

impl Redir {
    pub fn target_fd(&self) -> i32 {
        self.fd.unwrap_or(match self.op {
            RedirOp::Input | RedirOp::ReadWrite | RedirOp::DupInput | RedirOp::Here => 0,
            _ => 1,
        })
    }
}

#[derive(Debug, Clone)]
pub struct Assign {
    pub name: String,
    pub value: Word,
}

#[derive(Debug, Clone)]
pub struct Simple {
    pub assigns: Vec<Assign>,
    pub words: Vec<Word>,
    pub redirs: Vec<Redir>,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub command: Command,
    pub background: bool,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Arm {
    pub patterns: Vec<Word>,
    pub body: Option<Command>,
}

#[derive(Debug, Clone)]
pub enum Command {
    Simple(Simple),
    Pipeline {
        negate: bool,
        stages: Vec<Command>,
    },
    And(Box<Command>, Box<Command>),
    Or(Box<Command>, Box<Command>),
    List(Vec<Item>),
    Group(Box<Command>),
    Subshell(Box<Command>),
    If {
        branches: Vec<(Command, Command)>,
        otherwise: Option<Box<Command>>,
    },
    Loop {
        until: bool,
        condition: Box<Command>,
        body: Box<Command>,
    },
    For {
        name: String,
        items: Option<Vec<Word>>,
        body: Box<Command>,
    },
    Case {
        subject: Word,
        arms: Vec<Arm>,
    },
    Function {
        name: String,
        body: Arc<Command>,
    },
    Redirected(Box<Command>, Vec<Redir>),
}

pub fn literal_text(word: &Word) -> Option<&str> {
    match word.as_slice() {
        [Part::Literal(text)] => Some(text),
        _ => None,
    }
}

pub fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}
