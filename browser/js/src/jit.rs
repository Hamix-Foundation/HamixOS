use std::rc::Rc;
use std::sync::OnceLock;

use crate::ast::Binary;
use crate::code::{Op, Proto};
use crate::value::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Shl,
    Shr,
    UShr,
    BitAnd,
    BitOr,
    BitXor,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Operator {
    pub const ALL: [Self; 17] = [
        Self::Add,
        Self::Sub,
        Self::Mul,
        Self::Div,
        Self::Rem,
        Self::Shl,
        Self::Shr,
        Self::UShr,
        Self::BitAnd,
        Self::BitOr,
        Self::BitXor,
        Self::Eq,
        Self::Ne,
        Self::Lt,
        Self::Le,
        Self::Gt,
        Self::Ge,
    ];

    pub const fn compares(self) -> bool {
        matches!(self, Self::Eq | Self::Ne | Self::Lt | Self::Le | Self::Gt | Self::Ge)
    }

    fn of(binary: Binary) -> Option<Self> {
        Some(match binary {
            Binary::Add => Self::Add,
            Binary::Sub => Self::Sub,
            Binary::Mul => Self::Mul,
            Binary::Div => Self::Div,
            Binary::Rem => Self::Rem,
            Binary::Shl => Self::Shl,
            Binary::Shr => Self::Shr,
            Binary::UShr => Self::UShr,
            Binary::BitAnd => Self::BitAnd,
            Binary::BitOr => Self::BitOr,
            Binary::BitXor => Self::BitXor,
            Binary::Eq | Binary::StrictEq => Self::Eq,
            Binary::Ne | Binary::StrictNe => Self::Ne,
            Binary::Lt => Self::Lt,
            Binary::Le => Self::Le,
            Binary::Gt => Self::Gt,
            Binary::Ge => Self::Ge,
            Binary::Exp | Binary::In | Binary::InstanceOf => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Instruction {
    Load(u32),
    Store(u32),
    Take(u32),
    Number(f64),
    Undefined,
    Null,
    Bool(bool),
    Drop,
    Duplicate,
    Calculate(Operator),
    CalculateWith(Operator, f64),
    Step(u32, f64),
    Increment(f64),
    Negate,
    Not,
    Jump(u32),
    JumpIf(bool, u32),
    JumpUnless(Operator, u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unit {
    pub start: u32,
    pub code: Vec<Instruction>,
    pub ends: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exit {
    pub pc: u32,
    pub depth: u32,
}

pub trait Code {
    fn depth(&self) -> usize;
    fn run(&self, frame: &mut [Value], operands: usize, budget: &mut u32) -> Exit;
}

pub trait Compiler: Send + Sync {
    fn compile(&self, unit: &Unit) -> Option<Box<dyn Code>>;
}

static COMPILER: OnceLock<Box<dyn Compiler>> = OnceLock::new();

pub fn install(compiler: Box<dyn Compiler>) -> bool {
    COMPILER.set(compiler).is_ok()
}

const HOT: u32 = 1000;
const PATIENCE: u32 = 32;
const LONGEST: usize = 2000;
const WATCHED: usize = 16;

enum State {
    Cold(u32),
    Ready(Rc<dyn Code>, u32),
    Refused,
}

pub(crate) struct Loop {
    start: u32,
    state: State,
}

fn unit(proto: &Proto, start: u32, end: u32) -> Option<Unit> {
    let ops = proto.code.get(start as usize..end as usize)?;
    if ops.len() > LONGEST {
        return None;
    }
    let mut unit = Unit {
        start,
        code: Vec::with_capacity(ops.len()),
        ends: Vec::with_capacity(ops.len()),
    };
    for op in ops {
        translate(proto, *op, &mut unit.code)?;
        unit.ends.push(unit.code.len() as u32);
    }
    Some(unit)
}

fn translate(proto: &Proto, op: Op, out: &mut Vec<Instruction>) -> Option<()> {
    use Instruction as I;
    let last = match op {
        Op::GetLocal(slot) => I::Load(slot),
        Op::GetLocals(first, second) => {
            out.push(I::Load(first.into()));
            I::Load(second.into())
        }
        Op::Combine(operator, first, second, to) => {
            out.extend([I::Load(first.into()), I::Load(second.into())]);
            out.push(I::Calculate(Operator::of(operator)?));
            I::Take(to.into())
        }
        Op::JumpUnlessInt(operator, slot, by, target) => {
            out.extend([I::Load(slot.into()), I::Number(by.into())]);
            I::JumpUnless(Operator::of(operator)?, target)
        }
        Op::JumpUnlessLocals(operator, first, second, target) => {
            out.extend([I::Load(first.into()), I::Load(second.into())]);
            I::JumpUnless(Operator::of(operator)?, target)
        }
        Op::SetLocal(slot) => I::Store(slot),
        Op::PopLocal(slot) => I::Take(slot),
        Op::Int(value) => I::Number(value.into()),
        Op::Const(index) => match proto.constants.get(index as usize)? {
            Value::Number(n) => I::Number(*n),
            _ => return None,
        },
        Op::Undefined => I::Undefined,
        Op::Null => I::Null,
        Op::True => I::Bool(true),
        Op::False => I::Bool(false),
        Op::Pop => I::Drop,
        Op::Dup => I::Duplicate,
        Op::Binary(operator) => I::Calculate(Operator::of(operator)?),
        Op::BinaryInt(operator, by) => I::CalculateWith(Operator::of(operator)?, by.into()),
        Op::StepLocal(slot, by) => I::Step(slot.into(), by.into()),
        Op::Increment(by) => I::Increment(by.into()),
        Op::ToNumber | Op::ToNumeric => I::Increment(0.0),
        Op::Negate => I::Negate,
        Op::Not => I::Not,
        Op::Jump(target) => I::Jump(target),
        Op::JumpIfFalse(target) => I::JumpIf(false, target),
        Op::JumpIfTrue(target) => I::JumpIf(true, target),
        Op::JumpUnless(operator, target) => I::JumpUnless(Operator::of(operator)?, target),
        _ => return None,
    };
    out.push(last);
    Some(())
}

pub(crate) fn enter(
    proto: &Proto,
    start: u32,
    end: u32,
    stack: &mut Vec<Value>,
    base: usize,
    budget: &mut u32,
) -> Option<u32> {
    let compiler = COMPILER.get()?;
    let code = {
        let mut loops = proto.loops.borrow_mut();
        let at = match loops.iter().position(|l| l.start == start) {
            Some(at) => at,
            None if loops.len() < WATCHED => {
                loops.push(Loop {
                    start,
                    state: State::Cold(0),
                });
                loops.len() - 1
            }
            None => return None,
        };
        let state = &mut loops[at].state;
        match state {
            State::Refused => return None,
            State::Cold(count) => {
                *count += 1;
                if *count < HOT {
                    return None;
                }
                let compiled = unit(proto, start, end).and_then(|unit| compiler.compile(&unit));
                let Some(code) = compiled else {
                    *state = State::Refused;
                    return None;
                };
                let code: Rc<dyn Code> = code.into();
                *state = State::Ready(code.clone(), 0);
                code
            }
            State::Ready(code, _) => code.clone(),
        }
    };
    let locals = proto.locals as usize;
    let height = stack.len().checked_sub(base + locals)?;
    let room = stack.len() + code.depth();
    stack.resize(room, Value::Undefined);
    let exit = code.run(&mut stack[base..], locals + height, budget);
    stack.truncate(base + locals + height + exit.depth as usize);
    if (start..end).contains(&exit.pc) && *budget > 1 {
        let mut loops = proto.loops.borrow_mut();
        if let Some(entry) = loops.iter_mut().find(|l| l.start == start)
            && let State::Ready(_, failures) = &mut entry.state
        {
            *failures += 1;
            if *failures > PATIENCE {
                entry.state = State::Refused;
            }
        }
    }
    Some(exit.pc)
}
