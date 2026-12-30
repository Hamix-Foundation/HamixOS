use std::collections::BTreeMap;

use hxweb_js::jit::{Instruction, Operator, Unit};

use crate::assembler::*;

const VALUE: usize = 16;
const PAYLOAD: i32 = 8;
const NULL: u8 = 1;
const UNDEFINED: u8 = 0;
const BOOL: u8 = 2;
const NUMBER: u8 = 3;
const STRING: u8 = 4;
const BIG: u8 = 6;
const HOLE: u8 = 8;
const CELL: u8 = 9;
const ACCESSOR: u8 = 10;
const COUNTED: u32 = 1 << STRING | 1 << BIG | 1 << CELL | 1 << ACCESSOR;
const MAX_SLOT: u32 = 1 << 16;
const MAX_DEPTH: u32 = 256;
pub const MAX_UNIT: usize = 8192;

const LOCALS: u8 = RDI;
const OPERANDS: u8 = RSI;
const BUDGET: u8 = R8;
const CONSTANTS: u8 = R9;

pub struct Machine {
    pub bytes: Vec<u8>,
    pub constants: Vec<f64>,
    pub locals: u32,
    pub depth: u32,
}

fn effect(instruction: Instruction) -> (u32, u32) {
    use Instruction as I;
    match instruction {
        I::Load(_) | I::Number(_) | I::Undefined | I::Null | I::Bool(_) => (0, 1),
        I::Store(_) | I::Increment(_) | I::Negate | I::Not | I::CalculateWith(..) => (1, 1),
        I::Take(_) | I::Drop | I::JumpIf(..) => (1, 0),
        I::Duplicate => (1, 2),
        I::Calculate(_) => (2, 1),
        I::JumpUnless(..) => (2, 0),
        I::Step(..) | I::Jump(_) => (0, 0),
    }
}

struct Builder<'a> {
    unit: &'a Unit,
    asm: Assembler,
    constants: Vec<f64>,
    heads: Vec<Label>,
    bails: BTreeMap<(u32, u32), Label>,
    pcs: Vec<u32>,
    depths: Vec<Option<u32>>,
    locals: u32,
    depth: u32,
}

fn pcs_of(unit: &Unit) -> Option<Vec<u32>> {
    let mut pcs = Vec::with_capacity(unit.code.len());
    let mut from = 0u32;
    for (offset, &end) in unit.ends.iter().enumerate() {
        if end <= from || end as usize > unit.code.len() {
            return None;
        }
        let pc = unit.start.checked_add(u32::try_from(offset).ok()?)?;
        pcs.extend((from..end).map(|_| pc));
        from = end;
    }
    (from as usize == unit.code.len()).then_some(pcs)
}

impl Builder<'_> {
    fn end(&self) -> u32 {
        self.unit.start + self.unit.ends.len() as u32
    }

    fn index_of(&self, pc: u32) -> Option<usize> {
        let offset = pc.checked_sub(self.unit.start)? as usize;
        match offset {
            0 => Some(0),
            _ => self.unit.ends.get(offset - 1).map(|&end| end as usize),
        }
        .filter(|&at| at < self.unit.code.len() && pc < self.end())
    }

    fn follow(&mut self) -> Option<()> {
        let mut pending = vec![(0usize, 0u32)];
        while let Some((mut at, mut depth)) = pending.pop() {
            while at < self.unit.code.len() {
                match self.depths[at] {
                    Some(known) if known == depth => break,
                    Some(_) => return None,
                    None => self.depths[at] = Some(depth),
                }
                let instruction = self.unit.code[at];
                let (takes, gives) = effect(instruction);
                depth = depth
                    .checked_sub(takes)?
                    .checked_add(gives)
                    .filter(|&d| d <= MAX_DEPTH)?;
                self.depth = self.depth.max(depth);
                match instruction {
                    Instruction::Jump(target) => {
                        let Some(to) = self.index_of(target) else {
                            break;
                        };
                        at = to;
                        continue;
                    }
                    Instruction::JumpIf(_, target) | Instruction::JumpUnless(_, target) => {
                        if let Some(to) = self.index_of(target) {
                            pending.push((to, depth));
                        }
                    }
                    _ => {}
                }
                at += 1;
            }
        }
        Some(())
    }

    fn local(&mut self, slot: u32) -> Option<At> {
        if slot >= MAX_SLOT {
            return None;
        }
        self.locals = self.locals.max(slot + 1);
        Some(At {
            base: LOCALS,
            offset: (slot as usize * VALUE) as i32,
        })
    }

    fn operand(depth: u32) -> At {
        At {
            base: OPERANDS,
            offset: (depth as usize * VALUE) as i32,
        }
    }

    fn payload(at: At) -> At {
        At {
            base: at.base,
            offset: at.offset + PAYLOAD,
        }
    }

    fn bail(&mut self, pc: u32, depth: u32) -> Label {
        let asm = &mut self.asm;
        *self.bails.entry((pc, depth)).or_insert_with(|| asm.label())
    }

    fn require(&mut self, at: At, tag: u8, bail: Label) {
        self.asm.compare_byte(at, tag);
        self.asm.jump_if(NOT_EQUAL, bail);
    }

    fn require_plain(&mut self, at: At, bail: Label) {
        self.asm.load_byte(RAX, at);
        self.asm.set_narrow(R10, COUNTED);
        self.asm.bit_test(R10, RAX);
        self.asm.jump_if(CARRY, bail);
    }

    fn copy(&mut self, from: At, to: At, bail: Label) {
        self.require_plain(from, bail);
        self.require_plain(to, bail);
        self.asm.load_double(XMM0, from);
        self.asm.load_double(XMM1, Self::payload(from));
        self.asm.store_double(to, XMM0);
        self.asm.store_double(Self::payload(to), XMM1);
    }

    fn constant(&mut self, to: u8, value: f64) {
        let offset = (self.constants.len() * 8) as i32;
        self.constants.push(value);
        self.asm.load_double(
            to,
            At {
                base: CONSTANTS,
                offset,
            },
        );
    }

    fn give_number(&mut self, to: At, from: u8) {
        self.asm.store_word(to, NUMBER.into());
        self.asm.store_double(Self::payload(to), from);
    }

    fn give_bool(&mut self, to: At) {
        self.asm.widen_byte(RAX);
        self.asm.store_word(to, BOOL.into());
        self.asm.store_register(Self::payload(to), RAX);
    }

    fn integer(&mut self, to: u8, from: u8, bail: Label) {
        self.asm.truncate(to, from);
        self.asm.set_wide(R10, 1 << 63);
        self.asm.integer(0x39, to, R10, true);
        self.asm.jump_if(EQUAL, bail);
    }

    fn whole(&mut self, to: u8, from: u8, bail: Label) {
        self.asm.bits_of(R10, from);
        self.asm.integer(0x85, R10, R10, true);
        self.asm.jump_if(SIGN, bail);
        self.asm.truncate(to, from);
        self.asm.convert(XMM2, to, true);
        self.asm.compare_double(XMM2, from);
        self.asm.jump_if(NOT_EQUAL, bail);
        self.asm.jump_if(PARITY, bail);
    }

    fn compare(&mut self, operator: Operator) {
        let (left, right) = match operator {
            Operator::Lt | Operator::Le => (XMM1, XMM0),
            _ => (XMM0, XMM1),
        };
        self.asm.compare_double(left, right);
        match operator {
            Operator::Lt | Operator::Gt => self.asm.set_if(ABOVE, RAX),
            Operator::Le | Operator::Ge => self.asm.set_if(ABOVE_OR_EQUAL, RAX),
            Operator::Ne => {
                self.asm.set_if(NOT_EQUAL, RAX);
                self.asm.set_if(PARITY, RDX);
                self.asm.integer(0x08, RAX, RDX, false);
            }
            _ => {
                self.asm.set_if(EQUAL, RAX);
                self.asm.set_if(NOT_PARITY, RDX);
                self.asm.integer(0x20, RAX, RDX, false);
            }
        }
    }

    fn arithmetic(&mut self, operator: Operator, bail: Label) -> Option<()> {
        match operator {
            Operator::Add => self.asm.double(0x58, XMM0, XMM1),
            Operator::Sub => self.asm.double(0x5c, XMM0, XMM1),
            Operator::Mul => self.asm.double(0x59, XMM0, XMM1),
            Operator::Div => self.asm.double(0x5e, XMM0, XMM1),
            Operator::Rem => {
                self.whole(RAX, XMM0, bail);
                self.whole(R11, XMM1, bail);
                self.asm.integer(0x85, R11, R11, true);
                self.asm.jump_if(LESS_OR_EQUAL, bail);
                self.asm.divide(R11);
                self.asm.convert(XMM0, RDX, true);
            }
            Operator::Shl | Operator::Shr | Operator::UShr => {
                self.integer(RAX, XMM0, bail);
                self.integer(RCX, XMM1, bail);
                let operation = match operator {
                    Operator::Shl => 4,
                    Operator::Shr => 7,
                    _ => 5,
                };
                self.asm.shift(operation, RAX);
                self.asm.convert(XMM0, RAX, operator == Operator::UShr);
            }
            Operator::BitAnd | Operator::BitOr | Operator::BitXor => {
                self.integer(RAX, XMM0, bail);
                self.integer(RCX, XMM1, bail);
                let opcode = match operator {
                    Operator::BitAnd => 0x21,
                    Operator::BitOr => 0x09,
                    _ => 0x31,
                };
                self.asm.integer(opcode, RAX, RCX, false);
                self.asm.convert(XMM0, RAX, false);
            }
            _ => return None,
        }
        Some(())
    }

    fn apply(&mut self, operator: Operator, to: At, bail: Label) -> Option<()> {
        if operator.compares() {
            self.compare(operator);
            self.give_bool(to);
        } else {
            self.arithmetic(operator, bail)?;
            self.give_number(to, XMM0);
        }
        Some(())
    }

    fn truth(&mut self, at: At, bail: Label) {
        let (number, nothing, done) = (self.asm.label(), self.asm.label(), self.asm.label());
        self.asm.load_byte(RAX, at);
        for tag in [NUMBER, UNDEFINED, NULL, HOLE] {
            self.asm.compare_byte(at, tag);
            self.asm.jump_if(EQUAL, if tag == NUMBER { number } else { nothing });
        }
        self.require(at, BOOL, bail);
        self.asm.load_byte(RAX, Self::payload(at));
        self.asm.jump(done);
        self.asm.bind(number);
        self.asm.load_double(XMM0, Self::payload(at));
        self.asm.zero_double(XMM1);
        self.asm.compare_double(XMM0, XMM1);
        self.asm.set_if(NOT_EQUAL, RAX);
        self.asm.jump(done);
        self.asm.bind(nothing);
        self.asm.set_narrow(RAX, 0);
        self.asm.bind(done);
    }

    fn go(&mut self, pc: u32, target: u32, depth: u32) -> Option<()> {
        let Some(to) = self.index_of(target) else {
            let leave = self.bail(target, depth);
            self.asm.jump(leave);
            return Some(());
        };
        if target <= pc {
            let out = self.bail(target, depth);
            let budget = At {
                base: BUDGET,
                offset: 0,
            };
            self.asm.compare_counter(budget, 1);
            self.asm.jump_if(BELOW_OR_EQUAL, out);
            self.asm.lower_counter(budget);
        }
        let head = *self.heads.get(to)?;
        self.asm.jump(head);
        Some(())
    }

    fn branch(&mut self, when: bool, pc: u32, target: u32, depth: u32) -> Option<()> {
        let stay = self.asm.label();
        self.asm.integer(0x84, RAX, RAX, false);
        self.asm.jump_if(if when { EQUAL } else { NOT_EQUAL }, stay);
        self.go(pc, target, depth)?;
        self.asm.bind(stay);
        Some(())
    }

    fn emit(&mut self, at: usize) -> Option<()> {
        use Instruction as I;
        let Some(depth) = self.depths[at] else {
            return Some(());
        };
        let pc = self.pcs[at];
        let instruction = self.unit.code[at];
        let first = self.pcs[..at].iter().rposition(|p| *p != pc).map_or(0, |last| last + 1);
        let entry = self.depths[first]?;
        let bail = self.bail(pc, entry);
        let top = || depth.checked_sub(1).map(Self::operand);
        match instruction {
            I::Load(slot) => {
                let from = self.local(slot)?;
                self.copy(from, Self::operand(depth), bail);
            }
            I::Store(slot) | I::Take(slot) => {
                let to = self.local(slot)?;
                self.copy(top()?, to, bail);
            }
            I::Duplicate => self.copy(top()?, Self::operand(depth), bail),
            I::Number(value) => {
                let to = Self::operand(depth);
                self.require_plain(to, bail);
                self.constant(XMM0, value);
                self.give_number(to, XMM0);
            }
            I::Undefined | I::Null | I::Bool(_) => {
                let to = Self::operand(depth);
                self.require_plain(to, bail);
                let tag = match instruction {
                    I::Undefined => UNDEFINED,
                    I::Null => NULL,
                    _ => BOOL,
                };
                self.asm.store_word(to, tag.into());
                if let I::Bool(value) = instruction {
                    self.asm.store_word(Self::payload(to), value.into());
                }
            }
            I::Drop => {}
            I::Calculate(operator) => {
                let (a, b) = (Self::operand(depth.checked_sub(2)?), top()?);
                self.require(a, NUMBER, bail);
                self.require(b, NUMBER, bail);
                self.asm.load_double(XMM0, Self::payload(a));
                self.asm.load_double(XMM1, Self::payload(b));
                self.apply(operator, a, bail)?;
            }
            I::CalculateWith(operator, by) => {
                let a = top()?;
                self.require(a, NUMBER, bail);
                self.asm.load_double(XMM0, Self::payload(a));
                self.constant(XMM1, by);
                self.apply(operator, a, bail)?;
            }
            I::Step(slot, by) => {
                let local = self.local(slot)?;
                self.require(local, NUMBER, bail);
                self.asm.load_double(XMM0, Self::payload(local));
                self.constant(XMM1, by);
                self.asm.double(0x58, XMM0, XMM1);
                self.asm.store_double(Self::payload(local), XMM0);
            }
            I::Increment(by) => {
                let a = top()?;
                self.require(a, NUMBER, bail);
                if by != 0.0 {
                    self.asm.load_double(XMM0, Self::payload(a));
                    self.constant(XMM1, by);
                    self.asm.double(0x58, XMM0, XMM1);
                    self.asm.store_double(Self::payload(a), XMM0);
                }
            }
            I::Negate => {
                let a = top()?;
                self.require(a, NUMBER, bail);
                self.asm.flip_sign(Self::payload(a));
            }
            I::Not => {
                let a = top()?;
                self.truth(a, bail);
                self.asm.set_narrow(RDX, 1);
                self.asm.integer(0x30, RAX, RDX, false);
                self.give_bool(a);
            }
            I::Jump(target) => self.go(pc, target, depth)?,
            I::JumpIf(when, target) => {
                let a = top()?;
                self.truth(a, bail);
                self.branch(when, pc, target, depth - 1)?;
            }
            I::JumpUnless(operator, target) => {
                if !operator.compares() {
                    return None;
                }
                let rest = depth.checked_sub(2)?;
                let (a, b) = (Self::operand(rest), top()?);
                self.require(a, NUMBER, bail);
                self.require(b, NUMBER, bail);
                self.asm.load_double(XMM0, Self::payload(a));
                self.asm.load_double(XMM1, Self::payload(b));
                self.compare(operator);
                self.branch(false, pc, target, rest)?;
            }
        }
        Some(())
    }
}

fn splits_safely(unit: &Unit) -> bool {
    use Instruction as I;
    let changes = |i: &Instruction| {
        matches!(
            i,
            I::Store(_) | I::Take(_) | I::Step(..) | I::Jump(_) | I::JumpIf(..) | I::JumpUnless(..)
        )
    };
    let mut from = 0;
    unit.ends.iter().all(|&end| {
        let parts = &unit.code[from..end as usize];
        from = end as usize;
        parts
            .split_last()
            .is_some_and(|(_, before)| !before.iter().any(changes))
    })
}

pub fn compile(unit: &Unit) -> Option<Machine> {
    if unit.code.is_empty() || unit.code.len() > MAX_UNIT || unit.start.checked_add(MAX_UNIT as u32).is_none() {
        return None;
    }
    let pcs = pcs_of(unit)?;
    if !splits_safely(unit) || !matches!(unit.code.last(), Some(Instruction::Jump(_))) {
        return None;
    }
    let mut asm = Assembler::default();
    asm.move_wide(BUDGET, RDX);
    asm.move_wide(CONSTANTS, RCX);
    let heads = (0..unit.code.len()).map(|_| asm.label()).collect();
    let mut builder = Builder {
        unit,
        asm,
        constants: Vec::new(),
        heads,
        bails: BTreeMap::new(),
        pcs,
        depths: vec![None; unit.code.len()],
        locals: 0,
        depth: 0,
    };
    builder.follow()?;
    for at in 0..unit.code.len() {
        builder.asm.bind(builder.heads[at]);
        builder.emit(at)?;
    }
    for ((pc, depth), label) in std::mem::take(&mut builder.bails) {
        builder.asm.bind(label);
        builder.asm.set_wide(RAX, u64::from(depth) << 32 | u64::from(pc));
        builder.asm.leave();
    }
    Some(Machine {
        bytes: builder.asm.finish()?,
        constants: builder.constants,
        locals: builder.locals,
        depth: builder.depth,
    })
}
