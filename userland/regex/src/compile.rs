use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::class::{Set, fold};
use crate::parse::Node;
use crate::{Error, Syntax};

const PROGRAM_LIMIT: usize = 100_000;

#[derive(Clone, Debug)]
pub enum Inst {
    Char(u32),
    Any,
    Set(usize),
    Bol,
    Eol,
    Split(usize, usize),
    Jump(usize),
    Save(usize),
    Backref(usize),
    Match,
}

#[derive(Clone, Debug)]
pub struct Program {
    pub insts: Vec<Inst>,
    pub sets: Vec<Set>,
    pub ignore_case: bool,
    pub newline: bool,
    pub backrefs: bool,
    pub first: Option<Box<[bool; 256]>>,
}

struct Compiler {
    program: Program,
}

pub fn compile(tree: &Node, syntax: Syntax) -> Result<Program, Error> {
    let mut c = Compiler {
        program: Program {
            insts: Vec::new(),
            sets: Vec::new(),
            ignore_case: syntax.ignore_case,
            newline: syntax.newline,
            backrefs: false,
            first: None,
        },
    };
    c.push(Inst::Save(0))?;
    c.node(tree)?;
    c.push(Inst::Save(1))?;
    c.push(Inst::Match)?;
    c.program.first = first_bytes(&c.program).map(Box::new);
    Ok(c.program)
}

fn first_bytes(program: &Program) -> Option<[bool; 256]> {
    let mut bytes = [false; 256];
    let mut seen = alloc::vec![false; program.insts.len()];
    let mut pending = alloc::vec![0];
    while let Some(pc) = pending.pop() {
        if core::mem::replace(&mut seen[pc], true) {
            continue;
        }
        match program.insts[pc] {
            Inst::Jump(to) => pending.push(to),
            Inst::Split(a, b) => pending.extend([a, b]),
            Inst::Save(_) | Inst::Bol | Inst::Eol => pending.push(pc + 1),
            Inst::Char(c) => mark_char(&mut bytes, c, program.ignore_case)?,
            Inst::Set(i) => mark_set(&mut bytes, &program.sets[i], program.ignore_case)?,
            Inst::Any | Inst::Backref(_) | Inst::Match => return None,
        }
    }
    Some(bytes)
}

fn mark_char(bytes: &mut [bool; 256], c: u32, ignore_case: bool) -> Option<()> {
    let folded = if ignore_case { fold(c) } else { [c, c] };
    for form in folded.into_iter().chain([c]) {
        let mut encoded = [0; 4];
        let lead = char::from_u32(form)?.encode_utf8(&mut encoded).as_bytes()[0];
        bytes[usize::from(lead)] = true;
    }
    Some(())
}

fn mark_set(bytes: &mut [bool; 256], set: &Set, ignore_case: bool) -> Option<()> {
    if set.negated || !set.named.is_empty() || ignore_case || set.ranges.iter().any(|&(_, high)| high >= 0x80) {
        return None;
    }
    for &(low, high) in &set.ranges {
        (low..=high).for_each(|c| bytes[c as usize] = true);
    }
    Some(())
}

impl Compiler {
    fn push(&mut self, inst: Inst) -> Result<usize, Error> {
        if self.program.insts.len() >= PROGRAM_LIMIT {
            return Err(Error::TooComplex);
        }
        self.program.insts.push(inst);
        Ok(self.program.insts.len() - 1)
    }

    fn here(&self) -> usize {
        self.program.insts.len()
    }

    fn patch(&mut self, at: usize, inst: Inst) {
        self.program.insts[at] = inst;
    }

    fn node(&mut self, node: &Node) -> Result<(), Error> {
        match node {
            Node::Empty => Ok(()),
            Node::Char(c) => self.push(Inst::Char(*c)).map(drop),
            Node::Any => self.push(Inst::Any).map(drop),
            Node::Set(set) => {
                self.program.sets.push(set.clone());
                self.push(Inst::Set(self.program.sets.len() - 1)).map(drop)
            }
            Node::Bol => self.push(Inst::Bol).map(drop),
            Node::Eol => self.push(Inst::Eol).map(drop),
            Node::Backref(n) => {
                self.program.backrefs = true;
                self.push(Inst::Backref(*n)).map(drop)
            }
            Node::Group(inner, index) => {
                self.push(Inst::Save(2 * index))?;
                self.node(inner)?;
                self.push(Inst::Save(2 * index + 1)).map(drop)
            }
            Node::Concat(items) => items.iter().try_for_each(|n| self.node(n)),
            Node::Alt(branches) => self.alternation(branches),
            Node::Repeat(inner, min, max) => self.repeat(inner, *min, *max),
        }
    }

    fn alternation(&mut self, branches: &[Node]) -> Result<(), Error> {
        let mut exits = Vec::new();
        for (i, branch) in branches.iter().enumerate() {
            match i + 1 == branches.len() {
                true => self.node(branch)?,
                false => {
                    let split = self.push(Inst::Split(0, 0))?;
                    self.node(branch)?;
                    exits.push(self.push(Inst::Jump(0))?);
                    let next = self.here();
                    self.patch(split, Inst::Split(split + 1, next));
                }
            }
        }
        let end = self.here();
        exits.into_iter().for_each(|e| self.patch(e, Inst::Jump(end)));
        Ok(())
    }

    fn repeat(&mut self, inner: &Node, min: u32, max: Option<u32>) -> Result<(), Error> {
        for _ in 0..min {
            self.node(inner)?;
        }
        match max {
            None => {
                let split = self.push(Inst::Split(0, 0))?;
                self.node(inner)?;
                self.push(Inst::Jump(split))?;
                let end = self.here();
                self.patch(split, Inst::Split(split + 1, end));
            }
            Some(max) => {
                let mut splits = Vec::new();
                for _ in min..max {
                    splits.push(self.push(Inst::Split(0, 0))?);
                    self.node(inner)?;
                }
                let end = self.here();
                splits.into_iter().for_each(|s| self.patch(s, Inst::Split(s + 1, end)));
            }
        }
        Ok(())
    }
}
