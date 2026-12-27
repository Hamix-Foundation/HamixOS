use std::fmt::Write;

use crate::ir::{Expr, Kind, Known, Module, Op, Pass, Role, Statement, Ty};
use crate::link::{Linked, columns};

type Made<T> = Result<T, String>;

const HELPERS: &str = "\
fn mod1(a: f32, b: f32) -> f32 { return a - b * floor(a / b); }
fn mod2(a: vec2f, b: vec2f) -> vec2f { return a - b * floor(a / b); }
fn mod3(a: vec3f, b: vec3f) -> vec3f { return a - b * floor(a / b); }
fn mod4(a: vec4f, b: vec4f) -> vec4f { return a - b * floor(a / b); }
";
const NAMES: [&str; 4] = ["x", "y", "z", "w"];

struct Writer<'a> {
    linked: &'a Linked,
    module: &'a Module,
    prefix: char,
    out: String,
    names: usize,
    function: usize,
}

fn number(value: f32, ty: &Ty) -> String {
    match ty {
        Ty::Bool => (value != 0.0).to_string(),
        Ty::Int => format!("i32({})", value as i32),
        _ if value.is_nan() => "0f".into(),
        _ => {
            let value = value.clamp(-3.4e38, 3.4e38);
            format!("({value:?}f)")
        }
    }
}

const fn sign(op: Op) -> &'static str {
    match op {
        Op::Add => "+",
        Op::Sub => "-",
        Op::Mul => "*",
        Op::Div => "/",
        Op::Less => "<",
        Op::More => ">",
        Op::AtMost => "<=",
        Op::AtLeast => ">=",
        Op::Same => "==",
        Op::Differs | Op::Xor => "!=",
        Op::And => "&&",
        Op::Or => "||",
    }
}

const fn plain_name(own: Known) -> Option<&'static str> {
    Some(match own {
        Known::Radians => "radians",
        Known::Degrees => "degrees",
        Known::Sin => "sin",
        Known::Cos => "cos",
        Known::Tan => "tan",
        Known::Asin => "asin",
        Known::Acos => "acos",
        Known::Atan => "atan",
        Known::Atan2 => "atan2",
        Known::Pow => "pow",
        Known::Exp => "exp",
        Known::Log => "log",
        Known::Exp2 => "exp2",
        Known::Log2 => "log2",
        Known::Sqrt => "sqrt",
        Known::InverseSqrt => "inverseSqrt",
        Known::Abs => "abs",
        Known::Sign => "sign",
        Known::Floor => "floor",
        Known::Ceil => "ceil",
        Known::Fract => "fract",
        Known::Min => "min",
        Known::Max => "max",
        Known::Clamp => "clamp",
        Known::Step => "step",
        Known::Smoothstep => "smoothstep",
        Known::Cross => "cross",
        Known::Any => "any",
        Known::All => "all",
        Known::AcrossChange => "dpdx",
        Known::AlongChange => "-dpdy",
        Known::Change => "fwidth",
        _ => return None,
    })
}

const VERTEX: char = 'a';
const FRAGMENT: char = 'b';

impl Writer<'_> {
    fn ty(&self, ty: &Ty) -> String {
        match ty {
            Ty::Void | Ty::Sampler | Ty::Cube => String::new(),
            Ty::Bool => "bool".into(),
            Ty::Int => "i32".into(),
            Ty::Float => "f32".into(),
            Ty::Vector(n) => format!("vec{n}f"),
            Ty::Ints(n) => format!("vec{n}i"),
            Ty::Bools(n) => format!("vec{n}<bool>"),
            Ty::Matrix(n) => format!("mat{n}x{n}f"),
            Ty::Struct(made) => format!("{}S{}", self.prefix, made.number),
            Ty::Array(inner, count) => format!("array<{}, {count}>", self.ty(inner)),
        }
    }

    fn line(&mut self, text: &str) {
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn fresh(&mut self) -> String {
        self.names += 1;
        format!("t{}", self.names)
    }

    fn keep(&mut self, value: &str) -> String {
        let name = self.fresh();
        self.line(&format!("let {name} = {value};"));
        name
    }

    fn var(&self, id: usize) -> String {
        format!("{}{id}", self.prefix)
    }

    fn slot(&mut self, own: &Expr) -> Made<Option<String>> {
        Ok(match &own.kind {
            Kind::Var(id) if self.module.vars[*id].role == Role::Uniform => {
                Some(self.linked.slot_of(&self.module.vars[*id].name).to_string())
            }
            Kind::Field(inner, index) => {
                let Some(slot) = self.slot(inner)? else {
                    return Ok(None);
                };
                let Ty::Struct(made) = &inner.ty else {
                    return Ok(None);
                };
                let before: u32 = made.fields[..*index].iter().map(|f| f.1.slots()).sum();
                Some(format!("{slot} + {before}"))
            }
            Kind::Index(inner, index) if matches!(inner.ty, Ty::Array(..) | Ty::Matrix(_)) => {
                let Some(slot) = self.slot(inner)? else {
                    return Ok(None);
                };
                let last = inner.ty.length() - 1;
                let index = self.value(index)?;
                Some(format!("{slot} + clamp({index}, 0, {last}) * {}", own.ty.slots()))
            }
            _ => None,
        })
    }

    fn loaded(&self, slot: &str, ty: &Ty) -> Made<String> {
        Ok(match ty {
            Ty::Float => format!("u.d[{slot}].x"),
            Ty::Int => format!("i32(u.d[{slot}].x)"),
            Ty::Bool => format!("(u.d[{slot}].x != 0f)"),
            Ty::Vector(4) => format!("u.d[{slot}]"),
            Ty::Vector(n) => format!("u.d[{slot}].{}", &"xyzw"[..*n as usize]),
            Ty::Ints(n) => format!("vec{n}i(u.d[{slot}].{})", &"xyzw"[..*n as usize]),
            Ty::Bools(n) => format!("(u.d[{slot}].{} != vec{n}f())", &"xyzw"[..*n as usize]),
            Ty::Matrix(n) => {
                let part = &"xyzw"[..*n as usize];
                let columns: Vec<String> = (0..*n).map(|i| format!("u.d[{slot} + {i}].{part}")).collect();
                format!("mat{n}x{n}f({})", columns.join(", "))
            }
            Ty::Struct(made) => {
                let mut at = 0;
                let mut parts = Vec::new();
                for (_, field) in &made.fields {
                    parts.push(self.loaded(&format!("{slot} + {at}"), field)?);
                    at += field.slots();
                }
                format!("{}({})", self.ty(ty), parts.join(", "))
            }
            Ty::Array(inner, count) => {
                let parts: Made<Vec<String>> = (0..*count)
                    .map(|i| self.loaded(&format!("{slot} + {}", i * inner.slots()), inner))
                    .collect();
                format!("{}({})", self.ty(ty), parts?.join(", "))
            }
            Ty::Void | Ty::Sampler | Ty::Cube => return Err("a texture is not a value".into()),
        })
    }

    fn args(&mut self, args: &[Expr], ty: &Ty) -> Made<Vec<String>> {
        args.iter().map(|a| self.spread(a, ty)).collect()
    }

    fn spread(&mut self, own: &Expr, ty: &Ty) -> Made<String> {
        let value = self.value(own)?;
        Ok(match own.ty.is_scalar() && ty.is_vector() {
            true => format!("{}({value})", self.ty(ty)),
            false => value,
        })
    }

    fn known(&mut self, own: Known, args: &[Expr], ty: &Ty) -> Made<String> {
        let first = &args[0];
        let is_flat = first.ty.is_scalar();
        if let Some(name) = plain_name(own) {
            let values = self.args(args, ty)?;
            return Ok(format!("({name}({}))", values.join(", ")));
        }
        if matches!(own, Known::Sample | Known::SampleLevel) {
            let unit = self.unit(first)?;
            let place = self.value(&args[1])?;
            let level = match args.get(2) {
                Some(level) => self.value(level)?,
                None if self.prefix == FRAGMENT => return Ok(format!("textureSample(tx{unit}, sm{unit}, {place})")),
                None => "0f".into(),
            };
            return Ok(format!("textureSampleLevel(tx{unit}, sm{unit}, {place}, {level})"));
        }
        if own == Known::Mod {
            let values = self.args(args, ty)?;
            return Ok(format!("mod{}({})", ty.width(), values.join(", ")));
        }
        if own == Known::Mix {
            let (a, b) = (self.spread(&args[0], ty)?, self.spread(&args[1], ty)?);
            return Ok(format!("mix({a}, {b}, {})", self.spread(&args[2], ty)?));
        }
        let values: Made<Vec<String>> = args.iter().map(|a| self.value(a)).collect();
        let v = values?;
        Ok(match own {
            Known::Length if is_flat => format!("abs({})", v[0]),
            Known::Length => format!("length({})", v[0]),
            Known::Distance if is_flat => format!("abs({} - {})", v[0], v[1]),
            Known::Distance => format!("distance({}, {})", v[0], v[1]),
            Known::Dot if is_flat => format!("({} * {})", v[0], v[1]),
            Known::Dot => format!("dot({}, {})", v[0], v[1]),
            Known::Normalize if is_flat => format!("sign({})", v[0]),
            Known::Normalize => format!("normalize({})", v[0]),
            Known::Reflect if is_flat => format!("({0} - 2f * {1} * {1} * {0})", v[0], v[1]),
            Known::Reflect => format!("reflect({}, {})", v[0], v[1]),
            Known::Refract if !is_flat => format!("refract({}, {}, {})", v[0], v[1], v[2]),
            Known::FaceForward if !is_flat => format!("faceForward({}, {}, {})", v[0], v[1], v[2]),
            Known::Multiply => {
                let (a, b) = (self.keep(&v[0]), self.keep(&v[1]));
                let columns: Vec<String> = (0..ty.length()).map(|i| format!("{a}[{i}] * {b}[{i}]")).collect();
                format!("{}({})", self.ty(ty), columns.join(", "))
            }
            Known::Less => format!("({} < {})", v[0], v[1]),
            Known::More => format!("({} > {})", v[0], v[1]),
            Known::AtMost => format!("({} <= {})", v[0], v[1]),
            Known::AtLeast => format!("({} >= {})", v[0], v[1]),
            Known::Equal => format!("({} == {})", v[0], v[1]),
            Known::Unequal => format!("({} != {})", v[0], v[1]),
            Known::Not => format!("(!{})", v[0]),
            _ => return Err(format!("{own:?} does not take a number")),
        })
    }

    fn unit(&self, own: &Expr) -> Made<usize> {
        let id = own.root().ok_or("a texture is not known")?;
        let first = self.linked.sampler_of(&self.module.vars[id].name);
        match &own.kind {
            Kind::Var(_) => Ok(first),
            Kind::Index(_, index) => match index.kind {
                Kind::Number(value) => Ok(first + value as usize),
                _ => Err("a texture is chosen by a value that is not constant".into()),
            },
            _ => Err("a texture is not known".into()),
        }
    }

    fn place(&mut self, own: &Expr) -> Made<String> {
        Ok(match &own.kind {
            Kind::Var(id) => self.var(*id),
            Kind::Field(inner, index) => format!("{}.f{index}", self.place(inner)?),
            Kind::Index(inner, index) => {
                let place = self.place(inner)?;
                let index = self.value(index)?;
                format!("{place}[clamp({index}, 0, {})]", inner.ty.length() - 1)
            }
            Kind::Swizzle(inner, parts) if parts.len() == 1 => {
                format!("{}.{}", self.place(inner)?, NAMES[parts[0] as usize])
            }
            _ => return Err("this value cannot be assigned".into()),
        })
    }

    fn assign(&mut self, target: &Expr, value: &str) -> Made<()> {
        if let Kind::Swizzle(inner, parts) = &target.kind
            && parts.len() > 1
        {
            let place = self.place(inner)?;
            let value = self.keep(value);
            for (i, part) in parts.iter().enumerate() {
                self.line(&format!("{place}.{} = {value}.{};", NAMES[*part as usize], NAMES[i]));
            }
            return Ok(());
        }
        let place = self.place(target)?;
        self.line(&format!("{place} = {value};"));
        Ok(())
    }

    fn call(&mut self, index: usize, args: &[Expr]) -> Made<String> {
        let function = &self.module.functions[index];
        let mut values = Vec::new();
        let mut back = Vec::new();
        for ((_, pass), arg) in function.params.iter().zip(args) {
            let value = self.value(arg)?;
            if *pass == Pass::In {
                values.push(value);
                continue;
            }
            let name = self.fresh();
            self.line(&format!("var {name} = {value};"));
            values.push(format!("&{name}"));
            back.push((arg, name));
        }
        let text = format!("{}f{index}({})", self.prefix, values.join(", "));
        let result = match function.result {
            Ty::Void => {
                self.line(&format!("{text};"));
                String::new()
            }
            _ => self.keep(&text),
        };
        for (arg, name) in back {
            self.assign(arg, &name)?;
        }
        Ok(result)
    }

    fn build(&mut self, args: &[Expr], ty: &Ty) -> Made<String> {
        let name = self.ty(ty);
        let first = &args[0];
        if let (Ty::Matrix(n), 1) = (ty, args.len()) {
            let value = self.value(first)?;
            let value = self.keep(&value);
            let cell = |c: u8, r: u8| match first.ty {
                Ty::Matrix(m) if c < m && r < m => format!("{value}[{c}][{r}]"),
                Ty::Matrix(_) if c == r => "1f".into(),
                Ty::Matrix(_) => "0f".into(),
                _ if c == r => format!("f32({value})"),
                _ => "0f".into(),
            };
            let cells: Vec<String> = (0..*n)
                .flat_map(|c| (0..*n).map(move |r| (c, r)))
                .map(|(c, r)| cell(c, r))
                .collect();
            return Ok(format!("{name}({})", cells.join(", ")));
        }
        if matches!(ty, Ty::Struct(_) | Ty::Array(..)) {
            let values: Made<Vec<String>> = args.iter().map(|a| self.value(a)).collect();
            return Ok(format!("{name}({})", values?.join(", ")));
        }
        let scalar = ty.scalar();
        let cast = self.ty(&scalar);
        if args.len() == 1 && first.ty.is_scalar() {
            let value = self.value(first)?;
            return Ok(match ty.is_scalar() {
                true => format!("{cast}({value})"),
                false => format!("{name}({cast}({value}))"),
            });
        }
        let mut cells = Vec::new();
        for arg in args {
            let value = self.value(arg)?;
            match &arg.ty {
                ty if ty.is_scalar() => cells.push(format!("{cast}({value})")),
                Ty::Matrix(n) => {
                    let value = self.keep(&value);
                    for c in 0..*n {
                        cells.extend((0..*n).map(|r| format!("{value}[{c}][{r}]")));
                    }
                }
                ty => {
                    let value = self.keep(&value);
                    let count = ty.length() as usize;
                    cells.extend(NAMES[..count].iter().map(|part| format!("{cast}({value}.{part})")));
                }
            }
        }
        cells.truncate(ty.width());
        Ok(match ty.is_scalar() {
            true => cells.remove(0),
            false => format!("{name}({})", cells.join(", ")),
        })
    }

    fn binary(&mut self, op: Op, a: &Expr, b: &Expr) -> Made<String> {
        let (x, y) = (self.value(a)?, self.value(b)?);
        let has_matrix = matches!(a.ty, Ty::Matrix(_)) || matches!(b.ty, Ty::Matrix(_));
        if matches!(a.ty, Ty::Struct(_) | Ty::Array(..)) || has_matrix && matches!(op, Op::Same | Op::Differs) {
            return Err("these values cannot be compared".into());
        }
        if has_matrix && matches!(op, Op::Add | Op::Sub) && a.ty != b.ty {
            return Err("a matrix and a number are not added".into());
        }
        if has_matrix && op == Op::Div {
            return match b.ty.is_scalar() {
                true => Ok(format!("({x} * (1f / {y}))")),
                false => Err("matrices are not divided".into()),
            };
        }
        let text = format!("({x} {} {y})", sign(op));
        Ok(match op {
            Op::Same if a.ty.is_vector() => format!("all{text}"),
            Op::Differs if a.ty.is_vector() => format!("any{text}"),
            _ => text,
        })
    }

    fn value(&mut self, own: &Expr) -> Made<String> {
        if let Some(slot) = self.slot(own)? {
            return self.loaded(&slot, &own.ty);
        }
        Ok(match &own.kind {
            Kind::Number(value) => number(*value, &own.ty),
            Kind::Var(id) => self.var(*id),
            Kind::Field(inner, index) => format!("{}.f{index}", self.value(inner)?),
            Kind::Index(inner, index) => {
                let value = self.value(inner)?;
                let index = self.value(index)?;
                format!("{value}[clamp({index}, 0, {})]", inner.ty.length() - 1)
            }
            Kind::Swizzle(inner, parts) => {
                let value = self.value(inner)?;
                let names: String = parts.iter().map(|p| NAMES[*p as usize]).collect();
                format!("{value}.{names}")
            }
            Kind::Negate(inner) => format!("(-{})", self.value(inner)?),
            Kind::Not(inner) => format!("(!{})", self.value(inner)?),
            Kind::Binary(op, a, b) => self.binary(*op, a, b)?,
            Kind::Select(test, yes, no) => {
                if matches!(own.ty, Ty::Struct(_) | Ty::Array(..) | Ty::Matrix(_)) {
                    let name = self.fresh();
                    let no = self.value(no)?;
                    self.line(&format!("var {name} = {no};"));
                    let (test, yes) = (self.value(test)?, self.value(yes)?);
                    self.line(&format!("if {test} {{ {name} = {yes}; }}"));
                    return Ok(name);
                }
                let (test, yes, no) = (self.value(test)?, self.value(yes)?, self.value(no)?);
                format!("select({no}, {yes}, {test})")
            }
            Kind::Known(known, args) => self.known(*known, args, &own.ty)?,
            Kind::Call(index, args) => self.call(*index, args)?,
            Kind::Build(args) => self.build(args, &own.ty)?,
            Kind::Assign(target, value) => {
                let value = self.value(value)?;
                self.assign(target, &value)?;
                self.value(target)?
            }
            Kind::Step(target, by, is_first) => {
                let old = self.value(target)?;
                let old = self.keep(&old);
                let next = format!("{old} + {}", self.ty(&own.ty.scalar()) + &format!("({by})"));
                self.assign(target, &next)?;
                if *is_first { self.value(target)? } else { old }
            }
            Kind::Both(a, b) => {
                self.value(a)?;
                self.value(b)?
            }
        })
    }

    fn leave(&mut self) {
        let params = &self.module.functions[self.function].params;
        for (id, _) in params.iter().filter(|p| p.1 != Pass::In) {
            let name = self.var(*id);
            self.line(&format!("*p{name} = {name};"));
        }
    }

    fn statements(&mut self, all: &[Statement]) -> Made<()> {
        all.iter().try_for_each(|s| self.statement(s))
    }

    fn statement(&mut self, own: &Statement) -> Made<()> {
        match own {
            Statement::Expr(value) => {
                self.value(value)?;
            }
            Statement::Declare(id, value) => {
                let name = self.var(*id);
                let ty = self.ty(&self.module.vars[*id].ty);
                let text = match value {
                    Some(value) => format!("var {name}: {ty} = {};", self.value(value)?),
                    None => format!("var {name}: {ty};"),
                };
                self.line(&text);
            }
            Statement::If(test, then, other) => {
                let test = self.value(test)?;
                self.line(&format!("if {test} {{"));
                self.statements(then)?;
                if !other.is_empty() {
                    self.line("} else {");
                    self.statements(other)?;
                }
                self.line("}");
            }
            Statement::Loop {
                test,
                step,
                body,
                tests_last,
            } => {
                self.line("loop {");
                if let Some(test) = test.as_ref().filter(|_| !tests_last) {
                    let test = self.value(test)?;
                    self.line(&format!("if !{test} {{ break; }}"));
                }
                self.line("{");
                self.statements(body)?;
                self.line("}");
                if step.is_some() || *tests_last {
                    self.line("continuing {");
                    if let Some(step) = step {
                        self.value(step)?;
                    }
                    if let Some(test) = test.as_ref().filter(|_| *tests_last) {
                        let test = self.value(test)?;
                        self.line(&format!("break if !{test};"));
                    }
                    self.line("}");
                }
                self.line("}");
            }
            Statement::Block(all) => {
                self.line("{");
                self.statements(all)?;
                self.line("}");
            }
            Statement::Return(value) => {
                let value = value.as_ref().map(|v| self.value(v)).transpose()?.unwrap_or_default();
                self.leave();
                self.line(&format!("return {value};"));
            }
            Statement::Break => self.line("break;"),
            Statement::Continue => self.line("continue;"),
            Statement::Discard => self.line("discard;"),
        }
        Ok(())
    }

    fn module(&mut self) -> Made<()> {
        let module = self.module;
        for made in &module.structs {
            let fields: Vec<String> = made
                .fields
                .iter()
                .enumerate()
                .map(|(i, f)| format!("f{i}: {}", self.ty(&f.1)))
                .collect();
            if !made.fields.iter().any(|f| f.1.has_sampler()) {
                self.line(&format!(
                    "struct {}S{} {{ {} }}",
                    self.prefix,
                    made.number,
                    fields.join(", ")
                ));
            }
        }
        for (id, var) in module.vars.iter().enumerate() {
            if !matches!(var.role, Role::Local | Role::Uniform) {
                let text = format!("var<private> {}: {};", self.var(id), self.ty(&var.ty));
                self.line(&text);
            }
        }
        for (index, function) in module.functions.iter().enumerate() {
            let Some(body) = &function.body else {
                continue;
            };
            self.function = index;
            let mut params = Vec::new();
            let mut copies = Vec::new();
            for (id, pass) in &function.params {
                let (name, ty) = (self.var(*id), self.ty(&module.vars[*id].ty));
                match pass {
                    Pass::In => {
                        params.push(format!("p{name}: {ty}"));
                        copies.push(format!("var {name} = p{name};"));
                    }
                    _ => {
                        params.push(format!("p{name}: ptr<function, {ty}>"));
                        copies.push(format!("var {name} = *p{name};"));
                    }
                }
            }
            let result = match &function.result {
                Ty::Void => String::new(),
                ty => format!(" -> {}", self.ty(ty)),
            };
            let head = format!("fn {}f{index}({}){result} {{", self.prefix, params.join(", "));
            self.line(&head);
            copies.iter().for_each(|c| self.line(c));
            self.statements(body)?;
            if !matches!(body.last(), Some(Statement::Return(_))) {
                self.leave();
                if function.result != Ty::Void {
                    let text = format!("return {}();", self.ty(&function.result));
                    self.line(&text);
                }
            }
            self.line("}");
        }
        Ok(())
    }

    fn begin(&mut self) -> Made<()> {
        for (id, value) in &self.module.globals {
            if let Some(value) = value {
                let value = self.value(value)?;
                let text = format!("{} = {value};", self.var(*id));
                self.line(&text);
            }
        }
        Ok(())
    }

    fn named(&self, name: &str) -> Option<String> {
        let id = self
            .module
            .vars
            .iter()
            .position(|v| v.name == name && v.role != Role::Local)?;
        Some(self.var(id))
    }

    fn role(&self, role: Role) -> String {
        let id = self.module.vars.iter().position(|v| v.role == role).unwrap_or(0);
        self.var(id)
    }
}

fn pieces(linked: &Linked) -> Vec<(String, Option<u32>, String)> {
    let mut out = Vec::new();
    for varying in &linked.varyings {
        let (count, width) = columns(&varying.ty);
        let ty = if width == 1 {
            "f32".into()
        } else {
            format!("vec{width}f")
        };
        for column in 0..count {
            let column = matches!(varying.ty, Ty::Matrix(_)).then_some(column);
            out.push((varying.name.clone(), column, ty.clone()));
        }
    }
    out
}

pub fn write(linked: &Linked) -> Result<String, String> {
    let mut out = String::from(HELPERS);
    let mut add = |text: String| {
        let _ = writeln!(out, "{text}");
    };
    add(format!("struct U {{ d: array<vec4f, {}> }}", linked.slots));
    add("@group(0) @binding(0) var<uniform> u: U;".into());
    let cubes = linked.cubes();
    for i in 0..linked.sampler_count {
        let shape = if cubes >> i & 1 == 1 { "cube" } else { "2d" };
        add(format!(
            "@group(0) @binding({}) var tx{i}: texture_{shape}<f32>;",
            1 + 2 * i
        ));
        add(format!("@group(0) @binding({}) var sm{i}: sampler;", 2 + 2 * i));
    }
    let pieces = pieces(linked);
    let mut fields = String::from("@builtin(position) place: vec4f");
    for (i, (_, _, ty)) in pieces.iter().enumerate() {
        let _ = write!(fields, ", @location({i}) x{i}: {ty}");
    }
    add(format!("struct V {{ {fields} }}"));
    let side = |module, prefix| Writer {
        linked,
        module,
        prefix,
        out: String::new(),
        names: 0,
        function: 0,
    };
    let column = |name: String, column: &Option<u32>| match column {
        Some(column) => format!("{name}[{column}]"),
        None => name,
    };
    let mut own = side(&linked.vertex, VERTEX);
    own.module()?;
    let mut params = Vec::new();
    let mut loads = Vec::new();
    for input in &linked.inputs {
        let (count, width) = columns(&input.ty);
        let ty = if width == 1 {
            "f32".into()
        } else {
            format!("vec{width}f")
        };
        for i in 0..count {
            let at = input.location + i;
            params.push(format!("@location({at}) i{at}: {ty}"));
            let which = matches!(input.ty, Ty::Matrix(_)).then_some(i);
            loads.push(format!(
                "{} = i{at};",
                column(own.named(&input.name).unwrap_or_default(), &which)
            ));
        }
    }
    own.line(&format!("@vertex fn vs({}) -> V {{", params.join(", ")));
    loads.iter().for_each(|l| own.line(l));
    own.begin()?;
    let position = own.role(Role::Position);
    own.line(&format!("af{}();\nvar o: V;", linked.vertex.main));
    own.line(&format!(
        "o.place = {position};\no.place.z = (o.place.z + o.place.w) * 0.5;"
    ));
    for (i, (name, which, _)) in pieces.iter().enumerate() {
        if let Some(name) = own.named(name) {
            own.line(&format!("o.x{i} = {};", column(name, which)));
        }
    }
    own.line("return o;\n}");
    add(own.out);
    let mut own = side(&linked.fragment, FRAGMENT);
    own.module()?;
    own.line("@fragment fn fs(v: V, @builtin(front_facing) facing: bool) -> @location(0) vec4f {");
    for (i, (name, which, _)) in pieces.iter().enumerate() {
        if let Some(name) = own.named(name) {
            own.line(&format!("{} = v.x{i};", column(name, which)));
        }
    }
    let (place, front) = (own.role(Role::Place), own.role(Role::Facing));
    own.line(&format!(
        "{place} = vec4f(v.place.x, u.d[0].y - v.place.y, v.place.zw);\n{front} = facing;"
    ));
    own.begin()?;
    let color = own.role(Role::Output);
    own.line(&format!("bf{}();\nreturn {color};\n}}", linked.fragment.main));
    add(own.out);
    Ok(out)
}
