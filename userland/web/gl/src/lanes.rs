use crate::ir::{Expr, Kind, Known, Module, Op, Pass, Role, Statement, Ty};
use crate::link::Linked;

pub const LANES: usize = 16;
pub const ROW: usize = 8;
pub const EVERY: u16 = u16::MAX;

const MAX_CELLS: usize = 1 << 16;
const MAX_STEPS: usize = 1 << 17;
const MAX_CALLS: usize = 64;
const MAX_TURNS: u32 = 1 << 16;

pub type Lane = [f32; LANES];
type Cell = u32;
type Made<T> = Result<T, String>;

#[derive(Clone, Copy, Debug)]
enum One {
    Copy,
    Negate,
    Not,
    Truth,
    Whole,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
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
    Across,
    Along,
}

#[derive(Clone, Copy, Debug)]
enum Two {
    Add,
    Sub,
    Mul,
    Div,
    WholeDiv,
    Less,
    AtMost,
    Same,
    Differs,
    And,
    Or,
    Min,
    Max,
    Pow,
    Atan2,
    Mod,
}

#[derive(Debug)]
enum Do {
    One(One, Cell, Cell),
    Two(Two, Cell, Cell, Cell),
    Pick(Cell, Cell, Cell, Cell),
    Blend(Cell, Cell, Cell, Cell),
    Set(Cell, Cell),
    Load {
        out: Cell,
        from: Vec<Cell>,
        index: Cell,
    },
    Store {
        into: Vec<Cell>,
        index: Cell,
        value: Cell,
    },
    Sample {
        out: Cell,
        unit: usize,
        place: [Cell; 2],
        depth: Option<Cell>,
    },
    If(Cell, Vec<Self>, Vec<Self>),
    Loop {
        test: Vec<Self>,
        is_met: Cell,
        body: Vec<Self>,
        step: Vec<Self>,
        tests_last: bool,
    },
    Call(Vec<Self>),
    Break,
    Continue,
    Return,
    Discard,
}

#[derive(Debug, Default)]
pub struct Lanes {
    steps: Vec<Do>,
    fixed: Vec<(Cell, f32)>,
    uniforms: Vec<(Cell, u32)>,
    pub inputs: Vec<Vec<Cell>>,
    pub varyings: Vec<Cell>,
    pub output: [Cell; 4],
    pub place: Option<[Cell; 4]>,
    pub facing: Option<Cell>,
    cells: usize,
}

pub trait Textures {
    fn sample(&self, unit: usize, place: [&Lane; 2], depth: Option<&Lane>) -> [Lane; 4];
}

struct Compiler<'a> {
    module: &'a Module,
    linked: &'a Linked,
    homes: Vec<Cell>,
    cells: usize,
    count: usize,
    out: Vec<Do>,
    fixed: Vec<(Cell, f32)>,
    results: Vec<Vec<Cell>>,
}

impl Compiler<'_> {
    fn take(&mut self, count: usize) -> Made<Cell> {
        let first = self.cells;
        self.cells += count;
        match self.cells <= MAX_CELLS {
            true => Ok(first as Cell),
            false => Err("the shader is too large".into()),
        }
    }

    fn push(&mut self, step: Do) -> Made<()> {
        self.count += 1;
        self.out.push(step);
        match self.count <= MAX_STEPS {
            true => Ok(()),
            false => Err("the shader is too large".into()),
        }
    }

    fn number(&mut self, value: f32) -> Made<Cell> {
        let same = |f: &&(Cell, f32)| f.1.to_bits() == value.to_bits();
        if let Some(known) = self.fixed.iter().find(same) {
            return Ok(known.0);
        }
        let cell = self.take(1)?;
        self.fixed.push((cell, value));
        Ok(cell)
    }

    fn one(&mut self, op: One, a: Cell) -> Made<Cell> {
        let out = self.take(1)?;
        self.push(Do::One(op, out, a))?;
        Ok(out)
    }

    fn two(&mut self, op: Two, a: Cell, b: Cell) -> Made<Cell> {
        let out = self.take(1)?;
        self.push(Do::Two(op, out, a, b))?;
        Ok(out)
    }

    fn pick(&mut self, test: Cell, yes: Cell, no: Cell) -> Made<Cell> {
        let out = self.take(1)?;
        self.push(Do::Pick(out, test, yes, no))?;
        Ok(out)
    }

    fn mix(&mut self, a: Cell, b: Cell, t: Cell) -> Made<Cell> {
        let out = self.take(1)?;
        self.push(Do::Blend(out, a, b, t))?;
        Ok(out)
    }

    fn inside(&mut self, run: impl FnOnce(&mut Self) -> Made<()>) -> Made<Vec<Do>> {
        let outer = std::mem::take(&mut self.out);
        let result = run(self);
        let inner = std::mem::replace(&mut self.out, outer);
        result.map(|()| inner)
    }

    fn set(&mut self, into: &[Cell], from: &[Cell]) -> Made<()> {
        let is_mixed = into.iter().any(|c| from.contains(c));
        let from = match is_mixed {
            true => from.iter().map(|c| self.one(One::Copy, *c)).collect::<Made<Vec<_>>>()?,
            false => from.to_vec(),
        };
        into.iter().zip(from).try_for_each(|(a, b)| self.push(Do::Set(*a, b)))
    }

    fn home(&self, id: usize) -> Vec<Cell> {
        let first = self.homes[id];
        (first..first + self.module.vars[id].ty.width() as Cell).collect()
    }

    fn sum(&mut self, all: &[Cell]) -> Made<Cell> {
        let mut total = all[0];
        for cell in &all[1..] {
            total = self.two(Two::Add, total, *cell)?;
        }
        Ok(total)
    }

    fn dot(&mut self, a: &[Cell], b: &[Cell]) -> Made<Cell> {
        let parts: Made<Vec<Cell>> = a.iter().zip(b).map(|(a, b)| self.two(Two::Mul, *a, *b)).collect();
        self.sum(&parts?)
    }

    fn scaled(&mut self, all: &[Cell], by: Cell) -> Made<Vec<Cell>> {
        all.iter().map(|c| self.two(Two::Mul, *c, by)).collect()
    }

    fn pairs(&mut self, op: Two, a: &[Cell], b: &[Cell]) -> Made<Vec<Cell>> {
        let count = a.len().max(b.len());
        let at = |list: &[Cell], i: usize| list[if list.len() == 1 { 0 } else { i }];
        (0..count).map(|i| self.two(op, at(a, i), at(b, i))).collect()
    }

    fn known(&mut self, own: Known, args: &[Expr]) -> Made<Vec<Cell>> {
        if matches!(own, Known::Sample | Known::SampleLevel) {
            let unit = self.unit(&args[0])?;
            let place = self.value(&args[1])?;
            let out = self.take(4)?;
            self.push(Do::Sample {
                out,
                unit,
                place: [place[0], place[1]],
                depth: place.get(2).copied(),
            })?;
            return Ok((out..out + 4).collect());
        }
        let v: Made<Vec<Vec<Cell>>> = args.iter().map(|a| self.value(a)).collect();
        let v = v?;
        let simple = match own {
            Known::Sin => Some(One::Sin),
            Known::Cos => Some(One::Cos),
            Known::Tan => Some(One::Tan),
            Known::Asin => Some(One::Asin),
            Known::Acos => Some(One::Acos),
            Known::Atan => Some(One::Atan),
            Known::Exp => Some(One::Exp),
            Known::Log => Some(One::Log),
            Known::Exp2 => Some(One::Exp2),
            Known::Log2 => Some(One::Log2),
            Known::Sqrt => Some(One::Sqrt),
            Known::InverseSqrt => Some(One::InverseSqrt),
            Known::Abs => Some(One::Abs),
            Known::Sign => Some(One::Sign),
            Known::Floor => Some(One::Floor),
            Known::Ceil => Some(One::Ceil),
            Known::Fract => Some(One::Fract),
            Known::Not => Some(One::Not),
            Known::AcrossChange => Some(One::Across),
            Known::AlongChange => Some(One::Along),
            _ => None,
        };
        if let Some(op) = simple {
            return v[0].iter().map(|c| self.one(op, *c)).collect();
        }
        let double = match own {
            Known::Atan2 => Some(Two::Atan2),
            Known::Pow => Some(Two::Pow),
            Known::Mod => Some(Two::Mod),
            Known::Min => Some(Two::Min),
            Known::Max => Some(Two::Max),
            Known::Multiply => Some(Two::Mul),
            Known::Less => Some(Two::Less),
            Known::AtMost => Some(Two::AtMost),
            Known::Equal => Some(Two::Same),
            Known::Unequal => Some(Two::Differs),
            _ => None,
        };
        if let Some(op) = double {
            return self.pairs(op, &v[0], &v[1]);
        }
        Ok(match own {
            Known::More => self.pairs(Two::Less, &v[1], &v[0])?,
            Known::AtLeast => self.pairs(Two::AtMost, &v[1], &v[0])?,
            Known::Step => self.pairs(Two::AtMost, &v[0], &v[1])?,
            Known::Radians => {
                let by = self.number(std::f32::consts::PI / 180.0)?;
                self.scaled(&v[0], by)?
            }
            Known::Degrees => {
                let by = self.number(180.0 / std::f32::consts::PI)?;
                self.scaled(&v[0], by)?
            }
            Known::Clamp => {
                let least = self.pairs(Two::Max, &v[0], &v[1])?;
                self.pairs(Two::Min, &least, &v[2])?
            }
            Known::Mix => {
                let count = v.iter().map(Vec::len).max().unwrap_or(1);
                let at = |list: &[Cell], i: usize| list[if list.len() == 1 { 0 } else { i }];
                (0..count)
                    .map(|i| self.mix(at(&v[0], i), at(&v[1], i), at(&v[2], i)))
                    .collect::<Made<_>>()?
            }
            Known::Smoothstep => {
                let over = self.pairs(Two::Sub, &v[2], &v[0])?;
                let span = self.pairs(Two::Sub, &v[1], &v[0])?;
                let part = self.pairs(Two::Div, &over, &span)?;
                let (zero, one) = (self.number(0.0)?, self.number(1.0)?);
                let (two, three) = (self.number(2.0)?, self.number(3.0)?);
                let mut out = Vec::new();
                for cell in part {
                    let least = self.two(Two::Max, cell, zero)?;
                    let t = self.two(Two::Min, least, one)?;
                    let square = self.two(Two::Mul, t, t)?;
                    let twice = self.two(Two::Mul, two, t)?;
                    let rest = self.two(Two::Sub, three, twice)?;
                    out.push(self.two(Two::Mul, square, rest)?);
                }
                out
            }
            Known::Dot => vec![self.dot(&v[0], &v[1])?],
            Known::Length => {
                let square = self.dot(&v[0], &v[0])?;
                vec![self.one(One::Sqrt, square)?]
            }
            Known::Distance => {
                let change = self.pairs(Two::Sub, &v[0], &v[1])?;
                let square = self.dot(&change, &change)?;
                vec![self.one(One::Sqrt, square)?]
            }
            Known::Normalize => {
                let square = self.dot(&v[0], &v[0])?;
                let by = self.one(One::InverseSqrt, square)?;
                self.scaled(&v[0], by)?
            }
            Known::Cross => {
                let (a, b) = (&v[0], &v[1]);
                let mut out = Vec::new();
                for (i, j) in [(1, 2), (2, 0), (0, 1)] {
                    let left = self.two(Two::Mul, a[i], b[j])?;
                    let right = self.two(Two::Mul, a[j], b[i])?;
                    out.push(self.two(Two::Sub, left, right)?);
                }
                out
            }
            Known::Reflect => {
                let dot = self.dot(&v[1], &v[0])?;
                let twice = self.two(Two::Add, dot, dot)?;
                let back = self.scaled(&v[1], twice)?;
                self.pairs(Two::Sub, &v[0], &back)?
            }
            Known::FaceForward => {
                let dot = self.dot(&v[2], &v[1])?;
                let zero = self.number(0.0)?;
                let is_front = self.two(Two::Less, dot, zero)?;
                let mut out = Vec::new();
                for cell in &v[0] {
                    let back = self.one(One::Negate, *cell)?;
                    out.push(self.pick(is_front, *cell, back)?);
                }
                out
            }
            Known::Refract => {
                let (zero, one, eta) = (self.number(0.0)?, self.number(1.0)?, v[2][0]);
                let dot = self.dot(&v[1], &v[0])?;
                let square = self.two(Two::Mul, dot, dot)?;
                let rest = self.two(Two::Sub, one, square)?;
                let bent = self.two(Two::Mul, eta, eta)?;
                let bent = self.two(Two::Mul, bent, rest)?;
                let k = self.two(Two::Sub, one, bent)?;
                let is_lost = self.two(Two::Less, k, zero)?;
                let least = self.two(Two::Max, k, zero)?;
                let root = self.one(One::Sqrt, least)?;
                let along = self.two(Two::Mul, eta, dot)?;
                let by = self.two(Two::Add, along, root)?;
                let mut out = Vec::new();
                for (i, n) in v[0].iter().zip(&v[1]) {
                    let (a, b) = (self.two(Two::Mul, eta, *i)?, self.two(Two::Mul, by, *n)?);
                    let sum = self.two(Two::Sub, a, b)?;
                    out.push(self.pick(is_lost, zero, sum)?);
                }
                out
            }
            Known::Any | Known::All => {
                let op = if own == Known::Any { Two::Or } else { Two::And };
                let mut total = v[0][0];
                for cell in &v[0][1..] {
                    total = self.two(op, total, *cell)?;
                }
                vec![total]
            }
            Known::Change => {
                let mut out = Vec::new();
                for cell in &v[0] {
                    let (a, b) = (self.one(One::Across, *cell)?, self.one(One::Along, *cell)?);
                    let (a, b) = (self.one(One::Abs, a)?, self.one(One::Abs, b)?);
                    out.push(self.two(Two::Add, a, b)?);
                }
                out
            }
            _ => return Err(format!("{own:?} is not supported")),
        })
    }

    fn unit(&self, own: &Expr) -> Made<usize> {
        let id = own.root().ok_or("a texture is not known")?;
        let first = self.linked.sampler_of(&self.module.vars[id].name);
        match &own.kind {
            Kind::Index(_, index) => match index.kind {
                Kind::Number(value) => Ok(first + value as usize),
                _ => Err("a texture is chosen by a value that is not constant".into()),
            },
            _ => Ok(first),
        }
    }

    fn part(&mut self, all: &[Cell], own: &Expr, index: &Expr) -> Made<(Vec<Cell>, Option<Cell>)> {
        let width = own.ty.width();
        if let Kind::Number(at) = index.kind {
            let first = (at as usize * width).min(all.len() - width);
            return Ok((all[first..first + width].to_vec(), None));
        }
        let at = self.value(index)?[0];
        Ok((all.to_vec(), Some(at)))
    }

    fn assign(&mut self, target: &Expr, value: &[Cell]) -> Made<()> {
        let mut steps = Vec::new();
        let mut at = target;
        while let Kind::Field(inner, _) | Kind::Index(inner, _) | Kind::Swizzle(inner, _) = &at.kind {
            steps.push(at);
            at = inner;
        }
        let id = at.root().ok_or("this value cannot be assigned")?;
        let mut cells = self.home(id);
        let mut inner_ty = at.ty.clone();
        while let Some(step) = steps.pop() {
            match &step.kind {
                Kind::Field(_, index) => cells = Self::field(&cells, &inner_ty, *index),
                Kind::Swizzle(_, parts) => cells = parts.iter().map(|p| cells[*p as usize]).collect(),
                Kind::Index(_, index) => match self.part(&cells, step, index)? {
                    (part, None) => cells = part,
                    (all, Some(index)) => {
                        return self.store(&all, index, step, &steps, value);
                    }
                },
                _ => {}
            }
            inner_ty = step.ty.clone();
        }
        self.set(&cells, value)
    }

    fn store(&mut self, all: &[Cell], index: Cell, own: &Expr, rest: &[&Expr], value: &[Cell]) -> Made<()> {
        let width = own.ty.width();
        let places: Vec<usize> = match rest {
            [] => (0..width).collect(),
            [
                Expr {
                    kind: Kind::Swizzle(_, parts),
                    ..
                },
            ] => parts.iter().map(|p| *p as usize).collect(),
            _ => return Err("a nested assignment by index is not supported".into()),
        };
        for (place, value) in places.into_iter().zip(value) {
            let into = all.iter().skip(place).step_by(width).copied().collect();
            self.push(Do::Store {
                into,
                index,
                value: *value,
            })?;
        }
        Ok(())
    }

    fn field(cells: &[Cell], ty: &Ty, index: usize) -> Vec<Cell> {
        let Ty::Struct(made) = ty else {
            return cells.to_vec();
        };
        let before: usize = made.fields[..index].iter().map(|f| f.1.width()).sum();
        cells[before..before + made.fields[index].1.width()].to_vec()
    }

    fn call(&mut self, index: usize, args: &[Expr]) -> Made<Vec<Cell>> {
        let function = &self.module.functions[index];
        let body = function.body.as_ref().ok_or("a function has no body")?;
        if self.results.len() >= MAX_CALLS {
            return Err("the functions are nested too deep".into());
        }
        let values: Made<Vec<Vec<Cell>>> = args.iter().map(|a| self.value(a)).collect();
        for ((id, _), value) in function.params.iter().zip(values?) {
            let home = self.home(*id);
            self.set(&home, &value)?;
        }
        let width = function.result.width();
        let first = self.take(width)?;
        let result: Vec<Cell> = (first..first + width as Cell).collect();
        self.results.push(result.clone());
        let steps = self.inside(|own| own.statements(body))?;
        self.results.pop();
        self.push(Do::Call(steps))?;
        for ((id, pass), arg) in function.params.iter().zip(args) {
            if *pass != Pass::In {
                let home = self.home(*id);
                self.assign(arg, &home)?;
            }
        }
        Ok(result)
    }

    fn cast(&mut self, cell: Cell, from: &Ty, into: &Ty) -> Made<Cell> {
        match (from.scalar(), into.scalar()) {
            (Ty::Float, Ty::Int) => self.one(One::Whole, cell),
            (Ty::Float | Ty::Int, Ty::Bool) => self.one(One::Truth, cell),
            _ => Ok(cell),
        }
    }

    fn build(&mut self, args: &[Expr], ty: &Ty) -> Made<Vec<Cell>> {
        let mut cells = Vec::new();
        for arg in args {
            let value = self.value(arg)?;
            if matches!(ty, Ty::Struct(_) | Ty::Array(..)) {
                cells.extend(value);
                continue;
            }
            for cell in value {
                cells.push(self.cast(cell, &arg.ty, ty)?);
            }
        }
        if let (Ty::Matrix(n), [only]) = (ty, args) {
            let n = *n as usize;
            let (zero, one) = (self.number(0.0)?, self.number(1.0)?);
            let same = |c: usize, r: usize, yes: Cell| if c == r { yes } else { zero };
            let old = match only.ty {
                Ty::Matrix(m) => m as usize,
                _ => 0,
            };
            let cell = |c: usize, r: usize| match old {
                0 => same(c, r, cells[0]),
                m if c < m && r < m => cells[c * m + r],
                _ => same(c, r, one),
            };
            return Ok((0..n * n).map(|i| cell(i / n, i % n)).collect());
        }
        if cells.len() == 1 {
            return Ok(vec![cells[0]; ty.width()]);
        }
        cells.truncate(ty.width());
        Ok(cells)
    }

    fn binary(&mut self, op: Op, a: &Expr, b: &Expr) -> Made<Vec<Cell>> {
        let (x, y) = (self.value(a)?, self.value(b)?);
        if op == Op::Mul {
            match (&a.ty, &b.ty) {
                (Ty::Matrix(n), Ty::Vector(_) | Ty::Matrix(_)) => {
                    let n = *n as usize;
                    let mut out = Vec::new();
                    for column in y.chunks(n) {
                        for r in 0..n {
                            let row: Vec<Cell> = (0..n).map(|c| x[c * n + r]).collect();
                            out.push(self.dot(&row, column)?);
                        }
                    }
                    return Ok(out);
                }
                (Ty::Vector(n), Ty::Matrix(_)) => {
                    return y.chunks(*n as usize).map(|column| self.dot(&x, column)).collect();
                }
                _ => {}
            }
        }
        let is_whole = a.ty.scalar() == Ty::Int && b.ty.scalar() == Ty::Int;
        let simple = match op {
            Op::Add => Two::Add,
            Op::Sub => Two::Sub,
            Op::Mul => Two::Mul,
            Op::Div if is_whole => Two::WholeDiv,
            Op::Div => Two::Div,
            Op::Less => Two::Less,
            Op::AtMost => Two::AtMost,
            Op::More => return Ok(vec![self.two(Two::Less, y[0], x[0])?]),
            Op::AtLeast => return Ok(vec![self.two(Two::AtMost, y[0], x[0])?]),
            Op::And => Two::And,
            Op::Or => Two::Or,
            Op::Xor => Two::Differs,
            Op::Same | Op::Differs => {
                let (each, join) = match op {
                    Op::Same => (Two::Same, Two::And),
                    _ => (Two::Differs, Two::Or),
                };
                let all = self.pairs(each, &x, &y)?;
                let mut total = all[0];
                for cell in &all[1..] {
                    total = self.two(join, total, *cell)?;
                }
                return Ok(vec![total]);
            }
        };
        self.pairs(simple, &x, &y)
    }

    fn value(&mut self, own: &Expr) -> Made<Vec<Cell>> {
        Ok(match &own.kind {
            Kind::Number(value) => vec![self.number(*value)?],
            Kind::Var(id) => self.home(*id),
            Kind::Field(inner, index) => {
                let cells = self.value(inner)?;
                Self::field(&cells, &inner.ty, *index)
            }
            Kind::Index(inner, index) => {
                let cells = self.value(inner)?;
                match self.part(&cells, own, index)? {
                    (part, None) => part,
                    (all, Some(index)) => {
                        let width = own.ty.width();
                        let first = self.take(width)?;
                        for i in 0..width {
                            let from = all.iter().skip(i).step_by(width).copied().collect();
                            self.push(Do::Load {
                                out: first + i as Cell,
                                from,
                                index,
                            })?;
                        }
                        (first..first + width as Cell).collect()
                    }
                }
            }
            Kind::Swizzle(inner, parts) => {
                let cells = self.value(inner)?;
                parts.iter().map(|p| cells[*p as usize]).collect()
            }
            Kind::Negate(inner) => {
                let cells = self.value(inner)?;
                cells.iter().map(|c| self.one(One::Negate, *c)).collect::<Made<_>>()?
            }
            Kind::Not(inner) => {
                let cell = self.value(inner)?[0];
                vec![self.one(One::Not, cell)?]
            }
            Kind::Binary(op, a, b) => self.binary(*op, a, b)?,
            Kind::Select(test, yes, no) => {
                let test = self.value(test)?[0];
                let (yes, no) = (self.value(yes)?, self.value(no)?);
                let pairs = yes.iter().zip(&no);
                pairs.map(|(a, b)| self.pick(test, *a, *b)).collect::<Made<_>>()?
            }
            Kind::Known(known, args) => self.known(*known, args)?,
            Kind::Call(index, args) => self.call(*index, args)?,
            Kind::Build(args) => self.build(args, &own.ty)?,
            Kind::Assign(target, value) => {
                let value = self.value(value)?;
                self.assign(target, &value)?;
                value
            }
            Kind::Step(target, by, is_first) => {
                let old = self.value(target)?;
                let old: Vec<Cell> = old.iter().map(|c| self.one(One::Copy, *c)).collect::<Made<_>>()?;
                let by = self.number(*by)?;
                let new = self.pairs(Two::Add, &old, &[by])?;
                self.assign(target, &new)?;
                if *is_first { new } else { old }
            }
            Kind::Both(a, b) => {
                self.value(a)?;
                self.value(b)?
            }
        })
    }

    fn statements(&mut self, all: &[Statement]) -> Made<()> {
        all.iter().try_for_each(|s| self.statement(s))
    }

    fn statement(&mut self, own: &Statement) -> Made<()> {
        match own {
            Statement::Expr(value) => self.value(value).map(|_| ()),
            Statement::Declare(id, value) => {
                let home = self.home(*id);
                let value = match value {
                    Some(value) => self.value(value)?,
                    None => vec![self.number(0.0)?; home.len()],
                };
                self.set(&home, &value)
            }
            Statement::If(test, then, other) => {
                let test = self.value(test)?[0];
                let then = self.inside(|own| own.statements(then))?;
                let other = self.inside(|own| own.statements(other))?;
                self.push(Do::If(test, then, other))
            }
            Statement::Loop {
                test,
                step,
                body,
                tests_last,
            } => {
                let mut is_met = self.number(1.0)?;
                let test = self.inside(|own| {
                    if let Some(test) = test {
                        is_met = own.value(test)?[0];
                    }
                    Ok(())
                })?;
                let body = self.inside(|own| own.statements(body))?;
                let step = self.inside(|own| step.as_ref().map_or(Ok(()), |s| own.value(s).map(|_| ())))?;
                self.push(Do::Loop {
                    test,
                    is_met,
                    body,
                    step,
                    tests_last: *tests_last,
                })
            }
            Statement::Block(all) => self.statements(all),
            Statement::Return(value) => {
                if let Some(value) = value {
                    let value = self.value(value)?;
                    let result = self.results.last().cloned().unwrap_or_default();
                    self.set(&result, &value)?;
                }
                self.push(Do::Return)
            }
            Statement::Break => self.push(Do::Break),
            Statement::Continue => self.push(Do::Continue),
            Statement::Discard => self.push(Do::Discard),
        }
    }
}

fn slotted(ty: &Ty, slot: u32, out: &mut Vec<u32>) {
    match ty {
        Ty::Struct(made) => {
            let mut at = slot;
            for (_, field) in &made.fields {
                slotted(field, at, out);
                at += field.slots();
            }
        }
        Ty::Array(inner, count) => (0..*count).for_each(|i| slotted(inner, slot + i * inner.slots(), out)),
        Ty::Matrix(n) => {
            let n = u32::from(*n);
            out.extend((0..n * n).map(|i| (slot + i / n) * 4 + i % n));
        }
        ty => out.extend((0..ty.width() as u32).map(|i| slot * 4 + i)),
    }
}

const fn is_own(role: Role) -> bool {
    !matches!(role, Role::Attribute | Role::Uniform | Role::Varying)
}

pub fn compile(linked: &Linked, is_vertex: bool) -> Result<Lanes, String> {
    let module = if is_vertex { &linked.vertex } else { &linked.fragment };
    let mut own = Compiler {
        module,
        linked,
        homes: Vec::new(),
        cells: 0,
        count: 0,
        out: Vec::new(),
        fixed: Vec::new(),
        results: Vec::new(),
    };
    for var in &module.vars {
        let first = own.take(var.ty.width())?;
        own.homes.push(first);
    }
    for (id, value) in module.globals.iter().filter(|g| is_own(module.vars[g.0].role)) {
        own.statement(&Statement::Declare(*id, value.clone()))?;
    }
    own.call(module.main, &[])?;
    let by_role = |role: Role| module.vars.iter().position(|v| v.role == role);
    let four = |role: Role| {
        let home = own.home(by_role(role)?);
        home.try_into().ok()
    };
    let mut uniforms = Vec::new();
    for (id, var) in module.vars.iter().enumerate() {
        if var.role == Role::Uniform && !var.ty.has_sampler() {
            let mut slots = Vec::new();
            slotted(&var.ty, linked.slot_of(&var.name), &mut slots);
            uniforms.extend(own.home(id).into_iter().zip(slots));
        }
    }
    let named = |name: &str| {
        let id = module.vars.iter().position(|v| v.name == name && v.role != Role::Local);
        id.map_or_else(Vec::new, |id| own.home(id))
    };
    let mut varyings = Vec::new();
    for varying in &linked.varyings {
        let cells = named(&varying.name);
        varyings.extend((0..varying.ty.width()).map(|i| cells.get(i).copied().unwrap_or(Cell::MAX)));
    }
    Ok(Lanes {
        inputs: linked.inputs.iter().map(|i| named(&i.name)).collect(),
        varyings,
        output: four(if is_vertex { Role::Position } else { Role::Output }).unwrap_or_default(),
        place: four(Role::Place),
        facing: by_role(Role::Facing).map(|id| own.homes[id]),
        uniforms,
        fixed: own.fixed,
        cells: own.cells,
        steps: own.out,
    })
}

pub struct Machine {
    pub cells: Vec<Lane>,
    broken: u16,
    skipped: u16,
    returned: u16,
    pub killed: u16,
    turns: u32,
}

fn bits(lane: &Lane) -> u16 {
    lane.iter()
        .enumerate()
        .fold(0, |all, (i, v)| all | u16::from(*v != 0.0) << i)
}

fn each(a: &Lane, run: impl Fn(f32) -> f32) -> Lane {
    std::array::from_fn(|i| run(a[i]))
}

fn both(a: &Lane, b: &Lane, run: impl Fn(f32, f32) -> f32) -> Lane {
    std::array::from_fn(|i| run(a[i], b[i]))
}

fn single(op: One, a: &Lane) -> Lane {
    match op {
        One::Copy => *a,
        One::Negate => each(a, |x| -x),
        One::Not => each(a, |x| f32::from(u8::from(x == 0.0))),
        One::Truth => each(a, |x| f32::from(u8::from(x != 0.0))),
        One::Whole => each(a, f32::trunc),
        One::Sin => each(a, f32::sin),
        One::Cos => each(a, f32::cos),
        One::Tan => each(a, f32::tan),
        One::Asin => each(a, f32::asin),
        One::Acos => each(a, f32::acos),
        One::Atan => each(a, f32::atan),
        One::Exp => each(a, f32::exp),
        One::Log => each(a, f32::ln),
        One::Exp2 => each(a, f32::exp2),
        One::Log2 => each(a, f32::log2),
        One::Sqrt => each(a, f32::sqrt),
        One::InverseSqrt => each(a, |x| 1.0 / x.sqrt()),
        One::Abs => each(a, f32::abs),
        One::Sign => each(a, |x| f32::from(i8::from(x > 0.0) - i8::from(x < 0.0))),
        One::Floor => each(a, f32::floor),
        One::Ceil => each(a, f32::ceil),
        One::Fract => each(a, |x| x - x.floor()),
        One::Across => std::array::from_fn(|i| a[i | 1] - a[i & !1]),
        One::Along => std::array::from_fn(|i| a[i % ROW] - a[i % ROW + ROW]),
    }
}

fn double(op: Two, a: &Lane, b: &Lane) -> Lane {
    let truth = |v: bool| f32::from(u8::from(v));
    match op {
        Two::Add => both(a, b, |x, y| x + y),
        Two::Sub => both(a, b, |x, y| x - y),
        Two::Mul => both(a, b, |x, y| x * y),
        Two::Div => both(a, b, |x, y| x / y),
        Two::WholeDiv => both(a, b, |x, y| if y == 0.0 { 0.0 } else { (x / y).trunc() }),
        Two::Less => both(a, b, |x, y| truth(x < y)),
        Two::AtMost => both(a, b, |x, y| truth(x <= y)),
        Two::Same => both(a, b, |x, y| truth(x == y)),
        Two::Differs => both(a, b, |x, y| truth(x != y)),
        Two::And => both(a, b, |x, y| x * y),
        Two::Or => both(a, b, |x, y| truth(x + y != 0.0)),
        Two::Min => both(a, b, |x, y| if y < x { y } else { x }),
        Two::Max => both(a, b, |x, y| if y > x { y } else { x }),
        Two::Pow => both(a, b, f32::powf),
        Two::Atan2 => both(a, b, f32::atan2),
        Two::Mod => both(a, b, |x, y| x - y * (x / y).floor()),
    }
}

impl Machine {
    pub fn new(program: &Lanes, uniforms: &[f32]) -> Self {
        let mut cells = vec![[0.0; LANES]; program.cells];
        for (cell, value) in &program.fixed {
            cells[*cell as usize] = [*value; LANES];
        }
        for (cell, at) in &program.uniforms {
            cells[*cell as usize] = [uniforms.get(*at as usize).copied().unwrap_or(0.0); LANES];
        }
        Self {
            cells,
            broken: 0,
            skipped: 0,
            returned: 0,
            killed: 0,
            turns: 0,
        }
    }

    pub fn start(&mut self, program: &Lanes, live: u16, textures: &impl Textures) {
        (self.killed, self.turns) = (0, 0);
        self.run(&program.steps, live, textures);
    }

    fn at(&self, cell: Cell) -> &Lane {
        &self.cells[cell as usize]
    }

    fn set(&mut self, into: Cell, value: &Lane, live: u16) {
        let target = &mut self.cells[into as usize];
        if live == EVERY {
            *target = *value;
            return;
        }
        for (i, (old, new)) in target.iter_mut().zip(value).enumerate() {
            if live >> i & 1 == 1 {
                *old = *new;
            }
        }
    }

    fn run(&mut self, steps: &[Do], mut live: u16, textures: &impl Textures) -> u16 {
        for step in steps {
            if live == 0 {
                return 0;
            }
            match step {
                Do::One(op, out, a) => self.cells[*out as usize] = single(*op, self.at(*a)),
                Do::Two(op, out, a, b) => self.cells[*out as usize] = double(*op, self.at(*a), self.at(*b)),
                Do::Pick(out, test, yes, no) => {
                    let (test, yes, no) = (self.at(*test), self.at(*yes), self.at(*no));
                    self.cells[*out as usize] = std::array::from_fn(|i| if test[i] != 0.0 { yes[i] } else { no[i] });
                }
                Do::Blend(out, a, b, t) => {
                    let (a, b, t) = (self.at(*a), self.at(*b), self.at(*t));
                    self.cells[*out as usize] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t[i]);
                }
                Do::Set(into, from) => {
                    let value = *self.at(*from);
                    self.set(*into, &value, live);
                }
                Do::Load { out, from, index } => {
                    let index = *self.at(*index);
                    self.cells[*out as usize] = std::array::from_fn(|i| {
                        let at = (index[i].max(0.0) as usize).min(from.len() - 1);
                        self.at(from[at])[i]
                    });
                }
                Do::Store { into, index, value } => {
                    let (index, value) = (*self.at(*index), *self.at(*value));
                    for i in (0..LANES).filter(|i| live >> i & 1 == 1) {
                        let at = (index[i].max(0.0) as usize).min(into.len() - 1);
                        self.cells[into[at] as usize][i] = value[i];
                    }
                }
                Do::Sample {
                    out,
                    unit,
                    place,
                    depth,
                } => {
                    let depth = depth.map(|d| self.at(d));
                    let color = textures.sample(*unit, place.map(|p| self.at(p)), depth);
                    let first = *out as usize;
                    self.cells[first..first + 4].copy_from_slice(&color);
                }
                Do::If(test, then, other) => {
                    let test = bits(self.at(*test));
                    let yes = self.run(then, live & test, textures);
                    live = yes | self.run(other, live & !test, textures);
                }
                Do::Loop {
                    test,
                    is_met,
                    body,
                    step,
                    tests_last,
                } => {
                    let outer = (self.broken, self.skipped);
                    let (mut inside, mut out) = (live, 0);
                    let mut is_first = true;
                    while inside != 0 {
                        if !(*tests_last && is_first) {
                            self.run(test, inside, textures);
                            let met = bits(self.at(*is_met));
                            out |= inside & !met;
                            inside &= met;
                        }
                        is_first = false;
                        self.turns += 1;
                        if self.turns > MAX_TURNS {
                            self.killed = EVERY;
                            return 0;
                        }
                        (self.broken, self.skipped) = (0, 0);
                        inside = self.run(body, inside, textures) | self.skipped;
                        out |= self.broken;
                        self.run(step, inside, textures);
                    }
                    (self.broken, self.skipped) = outer;
                    live = out;
                }
                Do::Call(steps) => {
                    let outer = std::mem::replace(&mut self.returned, 0);
                    let through = self.run(steps, live, textures);
                    live = through | self.returned;
                    self.returned = outer;
                }
                Do::Break => {
                    self.broken |= live;
                    return 0;
                }
                Do::Continue => {
                    self.skipped |= live;
                    return 0;
                }
                Do::Return => {
                    self.returned |= live;
                    return 0;
                }
                Do::Discard => {
                    self.killed |= live;
                    return 0;
                }
            }
        }
        live
    }
}
