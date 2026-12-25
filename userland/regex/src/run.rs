use alloc::vec;
use alloc::vec::Vec;

use crate::class::{decode, fold};
use crate::compile::{Inst, Program};
use crate::{Error, Options};

const STEP_LIMIT: usize = 4_000_000;
const NEWLINE: u32 = b'\n' as u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
}

type Slots = Vec<Option<usize>>;

struct Context<'a> {
    program: &'a Program,
    text: &'a [u8],
    options: Options,
}

impl Context<'_> {
    fn char_at(&self, at: usize) -> Option<(u32, usize)> {
        decode(self.text, at)
    }

    fn at_bol(&self, at: usize) -> bool {
        (at == 0 && !self.options.not_bol) || (self.program.newline && at > 0 && self.text[at - 1] == b'\n')
    }

    fn at_eol(&self, at: usize) -> bool {
        (at == self.text.len() && !self.options.not_eol) || (self.program.newline && self.text.get(at) == Some(&b'\n'))
    }

    fn consumes(&self, inst: &Inst, c: u32) -> bool {
        let p = self.program;
        let newline_blocked = p.newline && c == NEWLINE;
        match *inst {
            Inst::Char(want) => want == c || (p.ignore_case && fold(want).iter().any(|f| fold(c).contains(f))),
            Inst::Any => !newline_blocked,
            Inst::Set(i) => {
                let set = &p.sets[i];
                !(newline_blocked && set.negated) && set.contains(c, p.ignore_case)
            }
            _ => false,
        }
    }
}

pub fn find(
    program: &Program,
    groups: usize,
    text: &[u8],
    options: Options,
) -> Result<Option<Vec<Option<Match>>>, Error> {
    let cx = Context { program, text, options };
    let slots = match program.backrefs {
        true => backtrack(&cx, groups)?,
        false => pike(&cx, groups),
    };
    Ok(slots.map(|s| {
        (0..groups)
            .map(|g| match (s[2 * g], s[2 * g + 1]) {
                (Some(start), Some(end)) if start <= end => Some(Match { start, end }),
                _ => None,
            })
            .collect()
    }))
}

struct Threads {
    list: Vec<(usize, Slots)>,
    seen: Vec<usize>,
}

impl Threads {
    fn new(size: usize) -> Self {
        Self {
            list: Vec::new(),
            seen: vec![usize::MAX; size],
        }
    }
}

fn add(cx: &Context, threads: &mut Threads, step: usize, pc: usize, slots: Slots, at: usize) {
    let mut stack = vec![(pc, slots)];
    while let Some((pc, mut slots)) = stack.pop() {
        if threads.seen[pc] == step {
            continue;
        }
        threads.seen[pc] = step;
        match cx.program.insts[pc] {
            Inst::Jump(to) => stack.push((to, slots)),
            Inst::Split(a, b) => {
                stack.push((b, slots.clone()));
                stack.push((a, slots));
            }
            Inst::Save(n) => {
                slots[n] = Some(at);
                stack.push((pc + 1, slots));
            }
            Inst::Bol if cx.at_bol(at) => stack.push((pc + 1, slots)),
            Inst::Eol if cx.at_eol(at) => stack.push((pc + 1, slots)),
            Inst::Bol | Inst::Eol => {}
            _ => threads.list.push((pc, slots)),
        }
    }
}

fn better(candidate: &Slots, best: &Option<Slots>) -> bool {
    match best {
        None => true,
        Some(b) => candidate[0] < b[0] || (candidate[0] == b[0] && candidate[1] > b[1]),
    }
}

fn pike(cx: &Context, groups: usize) -> Option<Slots> {
    let size = cx.program.insts.len();
    let (mut current, mut next) = (Threads::new(size), Threads::new(size));
    let mut best: Option<Slots> = None;
    let mut at = 0;
    let mut step = 0;
    loop {
        if best.is_none() {
            add(cx, &mut current, step, 0, vec![None; 2 * groups], at);
        }
        let here = cx.char_at(at);
        if current.list.is_empty() && (best.is_some() || here.is_none()) {
            break;
        }
        step += 1;
        for (pc, slots) in core::mem::take(&mut current.list) {
            if best.as_ref().is_some_and(|b| slots[0] > b[0]) {
                continue;
            }
            match (&cx.program.insts[pc], here) {
                (Inst::Match, _) => {
                    if better(&slots, &best) {
                        best = Some(slots);
                    }
                }
                (inst, Some((c, len))) if cx.consumes(inst, c) => add(cx, &mut next, step, pc + 1, slots, at + len),
                _ => {}
            }
        }
        let Some((_, len)) = here else {
            break;
        };
        at += len;
        core::mem::swap(&mut current, &mut next);
    }
    best
}

fn backtrack(cx: &Context, groups: usize) -> Result<Option<Slots>, Error> {
    let mut steps = 0;
    let mut start = 0;
    loop {
        if let Some(found) = backtrack_at(cx, groups, start, &mut steps)? {
            return Ok(Some(found));
        }
        match cx.char_at(start) {
            Some((_, len)) => start += len,
            None => return Ok(None),
        }
    }
}

fn backtrack_at(cx: &Context, groups: usize, start: usize, steps: &mut usize) -> Result<Option<Slots>, Error> {
    let mut stack = vec![(0usize, start, vec![None; 2 * groups])];
    while let Some((mut pc, mut at, mut slots)) = stack.pop() {
        loop {
            *steps += 1;
            if *steps > STEP_LIMIT {
                return Err(Error::TooManySteps);
            }
            match cx.program.insts[pc] {
                Inst::Match => return Ok(Some(slots)),
                Inst::Jump(to) => pc = to,
                Inst::Split(a, b) => {
                    stack.push((b, at, slots.clone()));
                    pc = a;
                }
                Inst::Save(n) => {
                    slots[n] = Some(at);
                    pc += 1;
                }
                Inst::Bol if cx.at_bol(at) => pc += 1,
                Inst::Eol if cx.at_eol(at) => pc += 1,
                Inst::Backref(n) => match (slots[2 * n], slots[2 * n + 1]) {
                    (Some(s), Some(e)) if same(cx, s, e, at) => {
                        at += e - s;
                        pc += 1;
                    }
                    _ => break,
                },
                ref inst => match cx.char_at(at) {
                    Some((c, len)) if cx.consumes(inst, c) => {
                        at += len;
                        pc += 1;
                    }
                    _ => break,
                },
            }
        }
    }
    Ok(None)
}

fn same(cx: &Context, start: usize, end: usize, at: usize) -> bool {
    let want = &cx.text[start..end];
    let Some(got) = cx.text.get(at..at + want.len()) else {
        return false;
    };
    match cx.program.ignore_case {
        false => want == got,
        true => want.eq_ignore_ascii_case(got),
    }
}
