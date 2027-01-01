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
    wanted: usize,
    text: &[u8],
    options: Options,
) -> Result<Option<Vec<Option<Match>>>, Error> {
    let cx = Context { program, text, options };
    let tracked = wanted.clamp(1, groups.max(1));
    let (slots, reported) = match program.backrefs {
        true => (backtrack(&cx, groups)?, groups),
        false => (pike(&cx, tracked), tracked),
    };
    Ok(slots.map(|s| {
        (0..reported)
            .map(|g| match (s[2 * g], s[2 * g + 1]) {
                (Some(start), Some(end)) if start <= end => Some(Match { start, end }),
                _ => None,
            })
            .collect()
    }))
}

const UNSET: usize = usize::MAX;

struct Threads {
    pcs: Vec<usize>,
    slots: Vec<usize>,
    seen: Vec<usize>,
}

impl Threads {
    fn new(size: usize) -> Self {
        Self {
            pcs: Vec::new(),
            slots: Vec::new(),
            seen: vec![usize::MAX; size],
        }
    }

    fn clear(&mut self) {
        self.pcs.clear();
        self.slots.clear();
    }
}

enum Job {
    Explore(usize),
    Restore(usize, usize),
}

struct Adder {
    jobs: Vec<Job>,
    scratch: Vec<usize>,
}

impl Adder {
    fn add(&mut self, cx: &Context, threads: &mut Threads, step: usize, pc: usize, at: usize) {
        self.jobs.push(Job::Explore(pc));
        while let Some(job) = self.jobs.pop() {
            let pc = match job {
                Job::Restore(slot, old) => {
                    self.scratch[slot] = old;
                    continue;
                }
                Job::Explore(pc) => pc,
            };
            if threads.seen[pc] == step {
                continue;
            }
            threads.seen[pc] = step;
            match cx.program.insts[pc] {
                Inst::Jump(to) => self.jobs.push(Job::Explore(to)),
                Inst::Split(a, b) => {
                    self.jobs.push(Job::Explore(b));
                    self.jobs.push(Job::Explore(a));
                }
                Inst::Save(n) => {
                    if n < self.scratch.len() {
                        self.jobs.push(Job::Restore(n, self.scratch[n]));
                        self.scratch[n] = at;
                    }
                    self.jobs.push(Job::Explore(pc + 1));
                }
                Inst::Bol if cx.at_bol(at) => self.jobs.push(Job::Explore(pc + 1)),
                Inst::Eol if cx.at_eol(at) => self.jobs.push(Job::Explore(pc + 1)),
                Inst::Bol | Inst::Eol => {}
                _ => {
                    threads.pcs.push(pc);
                    threads.slots.extend_from_slice(&self.scratch);
                }
            }
        }
    }
}

fn better(candidate: &[usize], best: &[usize]) -> bool {
    candidate[0] < best[0] || (candidate[0] == best[0] && candidate[1] > best[1])
}

fn pike(cx: &Context, tracked: usize) -> Option<Slots> {
    let size = cx.program.insts.len();
    let stride = 2 * tracked;
    let (mut current, mut next) = (Threads::new(size), Threads::new(size));
    let mut adder = Adder {
        jobs: Vec::new(),
        scratch: vec![UNSET; stride],
    };
    let mut best = vec![UNSET; stride];
    let mut matched = false;
    let mut at = 0;
    let mut step = 0;
    loop {
        if !matched {
            if current.pcs.is_empty()
                && let Some(first) = &cx.program.first
            {
                at += cx.text[at..].iter().position(|&b| first[usize::from(b)])?;
            }
            adder.scratch.fill(UNSET);
            adder.add(cx, &mut current, step, 0, at);
        }
        let here = cx.char_at(at);
        if current.pcs.is_empty() && (matched || here.is_none()) {
            break;
        }
        step += 1;
        next.clear();
        for (i, &pc) in current.pcs.iter().enumerate() {
            let slots = &current.slots[i * stride..(i + 1) * stride];
            if matched && slots[0] > best[0] {
                continue;
            }
            match (&cx.program.insts[pc], here) {
                (Inst::Match, _) => {
                    if !matched || better(slots, &best) {
                        best.copy_from_slice(slots);
                        matched = true;
                    }
                }
                (inst, Some((c, len))) if cx.consumes(inst, c) => {
                    adder.scratch.copy_from_slice(slots);
                    adder.add(cx, &mut next, step, pc + 1, at + len);
                }
                _ => {}
            }
        }
        let Some((_, len)) = here else {
            break;
        };
        at += len;
        core::mem::swap(&mut current, &mut next);
    }
    matched.then(|| best.iter().map(|&at| (at != UNSET).then_some(at)).collect())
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
    let mut longest: Option<(usize, Slots)> = None;
    let mut stack = vec![(0usize, start, vec![None; 2 * groups])];
    while let Some((mut pc, mut at, mut slots)) = stack.pop() {
        loop {
            *steps += 1;
            if *steps > STEP_LIMIT {
                return longest.map(|(_, slots)| Some(slots)).ok_or(Error::TooManySteps);
            }
            match cx.program.insts[pc] {
                Inst::Match => {
                    if at == cx.text.len() {
                        return Ok(Some(slots));
                    }
                    if longest.as_ref().is_none_or(|&(end, _)| at > end) {
                        longest = Some((at, slots));
                    }
                    break;
                }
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
    Ok(longest.map(|(_, slots)| slots))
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
