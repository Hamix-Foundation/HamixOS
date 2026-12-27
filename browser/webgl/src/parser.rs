use std::collections::HashMap;
use std::rc::Rc;

use crate::ir::{Expr, Function, Kind, Known, Module, Op, Pass, Role, Statement, Struct, Ty, Var, VarId};
use crate::lexer::{Token, tokens};

const MAX_DEPTH: usize = 200;
const MAX_ELEMENTS: u32 = 4096;

type Parsed<T> = Result<T, String>;

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
    module: Module,
    scopes: Vec<HashMap<String, VarId>>,
    structs: HashMap<String, Rc<Struct>>,
    result: Ty,
    is_vertex: bool,
}

#[derive(Default)]
struct Qualifiers {
    role: Option<Role>,
    is_const: bool,
}

fn named_type(name: &str) -> Option<Ty> {
    Some(match name {
        "void" => Ty::Void,
        "bool" => Ty::Bool,
        "int" => Ty::Int,
        "float" => Ty::Float,
        "vec2" => Ty::Vector(2),
        "vec3" => Ty::Vector(3),
        "vec4" => Ty::Vector(4),
        "ivec2" => Ty::Ints(2),
        "ivec3" => Ty::Ints(3),
        "ivec4" => Ty::Ints(4),
        "bvec2" => Ty::Bools(2),
        "bvec3" => Ty::Bools(3),
        "bvec4" => Ty::Bools(4),
        "mat2" => Ty::Matrix(2),
        "mat3" => Ty::Matrix(3),
        "mat4" => Ty::Matrix(4),
        "sampler2D" => Ty::Sampler,
        "samplerCube" => Ty::Cube,
        _ => return None,
    })
}

fn known(name: &str, count: usize) -> Option<Known> {
    Some(match name {
        "radians" => Known::Radians,
        "degrees" => Known::Degrees,
        "sin" => Known::Sin,
        "cos" => Known::Cos,
        "tan" => Known::Tan,
        "asin" => Known::Asin,
        "acos" => Known::Acos,
        "atan" if count == 2 => Known::Atan2,
        "atan" => Known::Atan,
        "pow" => Known::Pow,
        "exp" => Known::Exp,
        "log" => Known::Log,
        "exp2" => Known::Exp2,
        "log2" => Known::Log2,
        "sqrt" => Known::Sqrt,
        "inversesqrt" => Known::InverseSqrt,
        "abs" => Known::Abs,
        "sign" => Known::Sign,
        "floor" => Known::Floor,
        "ceil" => Known::Ceil,
        "fract" => Known::Fract,
        "mod" => Known::Mod,
        "min" => Known::Min,
        "max" => Known::Max,
        "clamp" => Known::Clamp,
        "mix" => Known::Mix,
        "step" => Known::Step,
        "smoothstep" => Known::Smoothstep,
        "length" => Known::Length,
        "distance" => Known::Distance,
        "dot" => Known::Dot,
        "cross" => Known::Cross,
        "normalize" => Known::Normalize,
        "faceforward" => Known::FaceForward,
        "reflect" => Known::Reflect,
        "refract" => Known::Refract,
        "matrixCompMult" => Known::Multiply,
        "lessThan" => Known::Less,
        "greaterThan" => Known::More,
        "lessThanEqual" => Known::AtMost,
        "greaterThanEqual" => Known::AtLeast,
        "equal" => Known::Equal,
        "notEqual" => Known::Unequal,
        "any" => Known::Any,
        "all" => Known::All,
        "not" => Known::Not,
        "texture2D" | "textureCube" => Known::Sample,
        "texture2DLodEXT" | "texture2DLod" | "textureCubeLodEXT" | "textureCubeLod" => Known::SampleLevel,
        "dFdx" => Known::AcrossChange,
        "dFdy" => Known::AlongChange,
        "fwidth" => Known::Change,
        _ => return None,
    })
}

const fn arity(own: Known) -> (usize, usize) {
    match own {
        Known::Atan2
        | Known::Pow
        | Known::Mod
        | Known::Min
        | Known::Max
        | Known::Step
        | Known::Distance
        | Known::Dot
        | Known::Cross
        | Known::Reflect
        | Known::Multiply
        | Known::Less
        | Known::More
        | Known::AtMost
        | Known::AtLeast
        | Known::Equal
        | Known::Unequal => (2, 2),
        Known::Clamp | Known::Mix | Known::Smoothstep | Known::FaceForward | Known::Refract => (3, 3),
        Known::Sample => (2, 3),
        Known::SampleLevel => (3, 3),
        _ => (1, 1),
    }
}

fn wide<'a>(args: impl Iterator<Item = &'a Expr>) -> Ty {
    let mut best = Ty::Float;
    for arg in args {
        if arg.ty.width() > best.width() {
            best = arg.ty.clone();
        }
    }
    best
}

impl Expr {
    pub const fn new(kind: Kind, ty: Ty) -> Self {
        Self { kind, ty }
    }

    fn constant(&self) -> Option<i64> {
        Some(match &self.kind {
            Kind::Number(value) => *value as i64,
            Kind::Negate(inner) => -inner.constant()?,
            Kind::Binary(op, a, b) => {
                let (a, b) = (a.constant()?, b.constant()?);
                match op {
                    Op::Add => a + b,
                    Op::Sub => a - b,
                    Op::Mul => a.checked_mul(b)?,
                    Op::Div => a.checked_div(b)?,
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    fn is_place(&self) -> bool {
        match &self.kind {
            Kind::Var(_) => true,
            Kind::Field(inner, _) | Kind::Index(inner, _) | Kind::Swizzle(inner, _) => inner.is_place(),
            _ => false,
        }
    }

    pub fn root(&self) -> Option<VarId> {
        match &self.kind {
            Kind::Var(id) => Some(*id),
            Kind::Field(inner, _) | Kind::Index(inner, _) | Kind::Swizzle(inner, _) => inner.root(),
            _ => None,
        }
    }
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn is(&self, sign: &str) -> bool {
        matches!(self.peek(), Some(Token::Sign(s)) if *s == sign)
    }

    fn eat(&mut self, sign: &str) -> bool {
        let is_met = self.is(sign);
        self.at += usize::from(is_met);
        is_met
    }

    fn need(&mut self, sign: &str) -> Parsed<()> {
        match self.eat(sign) {
            true => Ok(()),
            false => Err(format!("'{sign}' is expected before {:?}", self.peek())),
        }
    }

    fn is_word(&self, word: &str) -> bool {
        matches!(self.peek(), Some(Token::Word(w)) if w == word)
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let is_met = self.is_word(word);
        self.at += usize::from(is_met);
        is_met
    }

    fn name(&mut self) -> Parsed<String> {
        match self.tokens.get(self.at) {
            Some(Token::Word(word)) => {
                self.at += 1;
                Ok(word.clone())
            }
            other => Err(format!("a name is expected before {other:?}")),
        }
    }

    fn deeper<T>(&mut self, run: impl FnOnce(&mut Self) -> Parsed<T>) -> Parsed<T> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("the shader is nested too deep".into());
        }
        let result = run(self);
        self.depth -= 1;
        result
    }

    fn add_var(&mut self, name: String, ty: Ty, role: Role, is_const: bool) -> VarId {
        let id = self.module.vars.len();
        self.module.vars.push(Var {
            name: name.clone(),
            ty,
            role,
            is_const,
        });
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, id);
        }
        id
    }

    fn find(&self, name: &str) -> Option<VarId> {
        self.scopes.iter().rev().find_map(|s| s.get(name)).copied()
    }

    fn type_at(&self) -> Option<Ty> {
        match self.peek() {
            Some(Token::Word(word)) => match named_type(word) {
                Some(ty) => Some(ty),
                None if self.find(word).is_some() => None,
                None => self.structs.get(word).cloned().map(Ty::Struct),
            },
            _ => None,
        }
    }

    fn skip_precision(&mut self) {
        while self.eat_word("highp") || self.eat_word("mediump") || self.eat_word("lowp") {}
    }

    fn qualifiers(&mut self) -> Qualifiers {
        let mut own = Qualifiers::default();
        loop {
            self.skip_precision();
            if self.eat_word("const") {
                own.is_const = true;
            } else if self.eat_word("uniform") {
                own.role = Some(Role::Uniform);
            } else if self.eat_word("attribute") {
                own.role = Some(Role::Attribute);
            } else if self.eat_word("varying") {
                own.role = Some(Role::Varying);
            } else if !self.eat_word("invariant") {
                return own;
            }
        }
    }

    fn ty(&mut self) -> Parsed<Ty> {
        self.skip_precision();
        if self.eat_word("struct") {
            return self.structure();
        }
        let ty = self
            .type_at()
            .ok_or_else(|| format!("a type is expected before {:?}", self.peek()))?;
        self.at += 1;
        self.dimension(ty)
    }

    fn dimension(&mut self, ty: Ty) -> Parsed<Ty> {
        if !self.eat("[") {
            return Ok(ty);
        }
        let count = self.expression()?;
        self.need("]")?;
        let count = self.whole(&count).ok_or("the size of an array is not constant")?;
        let count = u32::try_from(count).ok().filter(|c| (1..=MAX_ELEMENTS).contains(c));
        let count = count.ok_or("the size of an array is not valid")?;
        Ok(Ty::Array(Rc::new(ty), count))
    }

    fn whole(&self, value: &Expr) -> Option<i64> {
        if let Kind::Var(id) = value.kind {
            let known = self.module.globals.iter().find(|g| g.0 == id)?;
            return self.whole(known.1.as_ref().filter(|_| self.module.vars[id].is_const)?);
        }
        if let Kind::Binary(op, a, b) = &value.kind {
            let number = |v: i64| Box::new(Expr::new(Kind::Number(v as f32), Ty::Int));
            let (a, b) = (number(self.whole(a)?), number(self.whole(b)?));
            return Expr::new(Kind::Binary(*op, a, b), Ty::Int).constant();
        }
        value.constant()
    }

    fn structure(&mut self) -> Parsed<Ty> {
        let name = match self.is("{") {
            true => String::new(),
            false => self.name()?,
        };
        self.need("{")?;
        let mut fields = Vec::new();
        while !self.eat("}") {
            let ty = self.ty()?;
            loop {
                let field = self.name()?;
                let own = self.dimension(ty.clone())?;
                fields.push((field, own));
                if !self.eat(",") {
                    break;
                }
            }
            self.need(";")?;
        }
        let made = Rc::new(Struct {
            name: name.clone(),
            number: self.module.structs.len(),
            fields,
        });
        self.module.structs.push(made.clone());
        self.structs.insert(name, made.clone());
        Ok(Ty::Struct(made))
    }

    fn outer(&mut self) -> Parsed<()> {
        if self.eat(";") {
            return Ok(());
        }
        if self.eat_word("precision") {
            self.skip_precision();
            self.name()?;
            return self.need(";");
        }
        let own = self.qualifiers();
        if self.type_at().is_none() && !self.is_word("struct") {
            self.name()?;
            return self.need(";");
        }
        let ty = self.ty()?;
        if self.eat(";") {
            return Ok(());
        }
        let name = self.name()?;
        if self.eat("(") {
            return self.function(name, ty);
        }
        self.declared(name, &ty, &own, &mut None)
    }

    fn declared(
        &mut self,
        mut name: String,
        ty: &Ty,
        own: &Qualifiers,
        block: &mut Option<&mut Vec<Statement>>,
    ) -> Parsed<()> {
        loop {
            let full = self.dimension(ty.clone())?;
            if full == Ty::Void || (full.has_sampler() && own.role != Some(Role::Uniform)) {
                return Err(format!("the type of '{name}' is not valid"));
            }
            let value = match self.eat("=") {
                true => {
                    let value = self.assignment()?;
                    Some(Self::fit(value, &full)?)
                }
                false => None,
            };
            let role = match (own.role, &block) {
                (Some(role), _) => role,
                (None, Some(_)) => Role::Local,
                (None, None) => Role::Private,
            };
            let known = self.scopes.last().and_then(|s| s.get(&name)).copied();
            let known = known.filter(|k| {
                matches!(
                    self.module.vars[*k].role,
                    Role::Uniform | Role::Varying | Role::Attribute
                )
            });
            let id = known.unwrap_or_else(|| self.add_var(name, full, role, own.is_const));
            match block {
                Some(block) => block.push(Statement::Declare(id, value)),
                None if known.is_none() => self.module.globals.push((id, value)),
                None => {}
            }
            if !self.eat(",") {
                return self.need(";");
            }
            name = self.name()?;
        }
    }

    fn fit(value: Expr, ty: &Ty) -> Parsed<Expr> {
        if value.ty == *ty {
            return Ok(value);
        }
        if let (Kind::Number(_), Ty::Float, Ty::Int) = (&value.kind, ty, &value.ty) {
            return Ok(Expr::new(value.kind, Ty::Float));
        }
        Err(format!("{:?} is not {ty:?}", value.ty))
    }

    fn function(&mut self, name: String, result: Ty) -> Parsed<()> {
        self.scopes.push(HashMap::new());
        let mut params = Vec::new();
        while !self.eat(")") {
            self.eat(",");
            if self.is_word("void") && self.tokens.get(self.at + 1) == Some(&Token::Sign(")")) {
                self.at += 1;
                continue;
            }
            self.qualifiers();
            let pass = if self.eat_word("inout") {
                Pass::Both
            } else if self.eat_word("out") {
                Pass::Out
            } else {
                self.eat_word("in");
                Pass::In
            };
            let ty = self.ty()?;
            let own = match self.peek() {
                Some(Token::Word(_)) => self.name()?,
                _ => String::new(),
            };
            let ty = self.dimension(ty)?;
            let id = self.add_var(own, ty, Role::Local, false);
            params.push((id, pass));
        }
        let types = |own: &Self, params: &[(VarId, Pass)]| -> Vec<Ty> {
            params.iter().map(|p| own.module.vars[p.0].ty.clone()).collect()
        };
        let own_types = types(self, &params);
        let known = self.module.functions.iter();
        let known = known
            .enumerate()
            .find(|(_, f)| f.name == name && types(self, &f.params) == own_types);
        let index = known.map_or(self.module.functions.len(), |k| k.0);
        let function = Function {
            name,
            params,
            result: result.clone(),
            body: None,
        };
        if self.eat(";") {
            if index == self.module.functions.len() {
                self.module.functions.push(function);
            }
            self.scopes.pop();
            return Ok(());
        }
        match self.module.functions.get_mut(index) {
            Some(old) if old.body.is_none() => old.params = function.params,
            Some(_) => return Err(format!("'{}' is defined twice", function.name)),
            None => self.module.functions.push(function),
        }
        self.need("{")?;
        self.result = result;
        let body = self.block()?;
        self.module.functions[index].body = Some(body);
        self.scopes.pop();
        Ok(())
    }

    fn block(&mut self) -> Parsed<Vec<Statement>> {
        self.scopes.push(HashMap::new());
        let mut out = Vec::new();
        while !self.eat("}") {
            if self.peek().is_none() {
                return Err("the shader ends too early".into());
            }
            self.deeper(|p| p.statement(&mut out))?;
        }
        self.scopes.pop();
        Ok(out)
    }

    fn branch(&mut self) -> Parsed<Vec<Statement>> {
        self.scopes.push(HashMap::new());
        let mut out = Vec::new();
        self.deeper(|p| p.statement(&mut out))?;
        self.scopes.pop();
        Ok(out)
    }

    fn condition(&mut self) -> Parsed<Expr> {
        let test = self.expression()?;
        Self::fit(test, &Ty::Bool)
    }

    fn starts_declaration(&self) -> bool {
        let is_qualified = ["const", "highp", "mediump", "lowp", "struct"]
            .iter()
            .any(|w| self.is_word(w));
        let next = self.tokens.get(self.at + 1);
        is_qualified || self.type_at().is_some() && matches!(next, Some(Token::Word(_) | Token::Sign("[")))
    }

    fn declaration(&mut self, out: &mut Vec<Statement>) -> Parsed<()> {
        let own = self.qualifiers();
        let ty = self.ty()?;
        if self.eat(";") {
            return Ok(());
        }
        let name = self.name()?;
        self.declared(name, &ty, &own, &mut Some(out))
    }

    fn statement(&mut self, out: &mut Vec<Statement>) -> Parsed<()> {
        if self.eat(";") {
            return Ok(());
        }
        if self.eat("{") {
            let block = self.block()?;
            out.push(Statement::Block(block));
            return Ok(());
        }
        if self.starts_declaration() {
            return self.declaration(out);
        }
        if self.eat_word("if") {
            self.need("(")?;
            let test = self.condition()?;
            self.need(")")?;
            let then = self.branch()?;
            let other = match self.eat_word("else") {
                true => self.branch()?,
                false => Vec::new(),
            };
            out.push(Statement::If(test, then, other));
            return Ok(());
        }
        if self.eat_word("for") {
            return self.counted(out);
        }
        if self.eat_word("while") {
            self.need("(")?;
            let test = Some(self.condition()?);
            self.need(")")?;
            let body = self.branch()?;
            out.push(Statement::Loop {
                test,
                step: None,
                body,
                tests_last: false,
            });
            return Ok(());
        }
        if self.eat_word("do") {
            let body = self.branch()?;
            if !self.eat_word("while") {
                return Err("'while' is expected".into());
            }
            self.need("(")?;
            let test = Some(self.condition()?);
            self.need(")")?;
            out.push(Statement::Loop {
                test,
                step: None,
                body,
                tests_last: true,
            });
            return self.need(";");
        }
        let simple = if self.eat_word("return") {
            let value = match self.is(";") {
                true => None,
                false => {
                    let value = self.expression()?;
                    Some(Self::fit(value, &self.result.clone())?)
                }
            };
            Statement::Return(value)
        } else if self.eat_word("break") {
            Statement::Break
        } else if self.eat_word("continue") {
            Statement::Continue
        } else if self.eat_word("discard") {
            Statement::Discard
        } else {
            Statement::Expr(self.expression()?)
        };
        out.push(simple);
        self.need(";")
    }

    fn counted(&mut self, out: &mut Vec<Statement>) -> Parsed<()> {
        self.need("(")?;
        self.scopes.push(HashMap::new());
        let mut all = Vec::new();
        if self.starts_declaration() {
            self.declaration(&mut all)?;
        } else if !self.eat(";") {
            let first = self.expression()?;
            all.push(Statement::Expr(first));
            self.need(";")?;
        }
        let test = match self.is(";") {
            true => None,
            false => Some(self.condition()?),
        };
        self.need(";")?;
        let step = match self.is(")") {
            true => None,
            false => Some(self.expression()?),
        };
        self.need(")")?;
        let body = self.branch()?;
        self.scopes.pop();
        all.push(Statement::Loop {
            test,
            step,
            body,
            tests_last: false,
        });
        out.push(Statement::Block(all));
        Ok(())
    }

    fn expression(&mut self) -> Parsed<Expr> {
        let mut left = self.assignment()?;
        while self.eat(",") {
            let right = self.assignment()?;
            let ty = right.ty.clone();
            left = Expr::new(Kind::Both(Box::new(left), Box::new(right)), ty);
        }
        Ok(left)
    }

    fn check_place(&self, place: &Expr) -> Parsed<()> {
        let root = place.root().map(|r| &self.module.vars[r]);
        let is_open = root.is_some_and(|v| {
            !v.is_const
                && match v.role {
                    Role::Local | Role::Private | Role::Position | Role::PointSize | Role::Output => true,
                    Role::Varying => self.is_vertex,
                    _ => false,
                }
        });
        match place.is_place() && is_open {
            true => Ok(()),
            false => Err("this value cannot be assigned".into()),
        }
    }

    fn assignment(&mut self) -> Parsed<Expr> {
        self.deeper(Self::assigned)
    }

    fn assigned(&mut self) -> Parsed<Expr> {
        let left = self.choice()?;
        let op = match self.peek() {
            Some(Token::Sign("=")) => None,
            Some(Token::Sign("+=")) => Some(Op::Add),
            Some(Token::Sign("-=")) => Some(Op::Sub),
            Some(Token::Sign("*=")) => Some(Op::Mul),
            Some(Token::Sign("/=")) => Some(Op::Div),
            _ => return Ok(left),
        };
        self.at += 1;
        self.check_place(&left)?;
        let right = self.assignment()?;
        let value = match op {
            Some(op) => Self::binary(op, left.clone(), right)?,
            None => right,
        };
        let ty = left.ty.clone();
        let value = Self::fit(value, &ty)?;
        Ok(Expr::new(Kind::Assign(Box::new(left), Box::new(value)), ty))
    }

    fn choice(&mut self) -> Parsed<Expr> {
        let test = self.binaries(0)?;
        if !self.eat("?") {
            return Ok(test);
        }
        let test = Self::fit(test, &Ty::Bool)?;
        let yes = self.assignment()?;
        self.need(":")?;
        let no = self.assignment()?;
        let no = Self::fit(no, &yes.ty)?;
        let ty = yes.ty.clone();
        Ok(Expr::new(Kind::Select(Box::new(test), Box::new(yes), Box::new(no)), ty))
    }

    fn binaries(&mut self, least: u8) -> Parsed<Expr> {
        let mut left = self.unary()?;
        loop {
            let Some(Token::Sign(sign)) = self.peek() else {
                return Ok(left);
            };
            let (op, rank) = match *sign {
                "||" => (Op::Or, 1),
                "^^" => (Op::Xor, 2),
                "&&" => (Op::And, 3),
                "==" => (Op::Same, 4),
                "!=" => (Op::Differs, 4),
                "<" => (Op::Less, 5),
                ">" => (Op::More, 5),
                "<=" => (Op::AtMost, 5),
                ">=" => (Op::AtLeast, 5),
                "+" => (Op::Add, 6),
                "-" => (Op::Sub, 6),
                "*" => (Op::Mul, 7),
                "/" => (Op::Div, 7),
                _ => return Ok(left),
            };
            if rank < least {
                return Ok(left);
            }
            self.at += 1;
            let right = self.deeper(|p| p.binaries(rank + 1))?;
            left = Self::binary(op, left, right)?;
        }
    }

    fn binary(op: Op, a: Expr, b: Expr) -> Parsed<Expr> {
        let (a, b) = match (&a.ty.scalar(), &b.ty.scalar()) {
            (Ty::Float, Ty::Int) => (a, Self::loosened(b)),
            (Ty::Int, Ty::Float) => (Self::loosened(a), b),
            _ => (a, b),
        };
        let ty = match op {
            Op::And | Op::Or | Op::Xor => (a.ty == Ty::Bool && b.ty == Ty::Bool).then_some(Ty::Bool),
            Op::Less | Op::More | Op::AtMost | Op::AtLeast => {
                (a.ty == b.ty && matches!(a.ty, Ty::Int | Ty::Float)).then_some(Ty::Bool)
            }
            Op::Same | Op::Differs => (a.ty == b.ty).then_some(Ty::Bool),
            Op::Add | Op::Sub | Op::Mul | Op::Div => match (&a.ty, &b.ty) {
                (Ty::Bool | Ty::Bools(_) | Ty::Struct(_) | Ty::Array(..) | Ty::Sampler | Ty::Cube | Ty::Void, _) => {
                    None
                }
                (x, y) if x == y => Some(x.clone()),
                (x, y) if y.is_scalar() && x.scalar() == *y => Some(x.clone()),
                (x, y) if x.is_scalar() && y.scalar() == *x => Some(y.clone()),
                (Ty::Matrix(n), Ty::Vector(m)) | (Ty::Vector(m), Ty::Matrix(n)) if n == m && op == Op::Mul => {
                    Some(Ty::Vector(*n))
                }
                _ => None,
            },
        };
        let ty = ty.ok_or_else(|| format!("{op:?} does not take {:?} and {:?}", a.ty, b.ty))?;
        Ok(Expr::new(Kind::Binary(op, Box::new(a), Box::new(b)), ty))
    }

    fn loosened(value: Expr) -> Expr {
        match value.kind {
            Kind::Number(_) => Expr::new(value.kind, Ty::Float),
            _ => value,
        }
    }

    fn unary(&mut self) -> Parsed<Expr> {
        for (sign, step) in [("++", 1.0), ("--", -1.0)] {
            if self.eat(sign) {
                let place = self.deeper(Self::unary)?;
                self.check_place(&place)?;
                let ty = place.ty.clone();
                return Ok(Expr::new(Kind::Step(Box::new(place), step, true), ty));
            }
        }
        if self.eat("-") {
            let inner = self.deeper(Self::unary)?;
            let ty = inner.ty.clone();
            if let Kind::Number(value) = inner.kind {
                return Ok(Expr::new(Kind::Number(-value), ty));
            }
            return Ok(Expr::new(Kind::Negate(Box::new(inner)), ty));
        }
        if self.eat("+") {
            return self.deeper(Self::unary);
        }
        if self.eat("!") {
            let inner = self.deeper(Self::unary)?;
            let inner = Self::fit(inner, &Ty::Bool)?;
            return Ok(Expr::new(Kind::Not(Box::new(inner)), Ty::Bool));
        }
        let unit = self.unit()?;
        self.suffixes(unit)
    }

    fn suffixes(&mut self, mut own: Expr) -> Parsed<Expr> {
        loop {
            if self.eat("[") {
                let index = self.expression()?;
                self.need("]")?;
                let index = Self::fit(index, &Ty::Int)?;
                let ty = own.ty.element().ok_or("this value has no elements")?;
                let is_inside = self
                    .whole(&index)
                    .is_none_or(|i| i >= 0 && i < i64::from(own.ty.length()));
                if !is_inside {
                    return Err("an index is out of range".into());
                }
                own = Expr::new(Kind::Index(Box::new(own), Box::new(index)), ty);
            } else if self.eat(".") {
                let field = self.name()?;
                own = Self::member(own, &field)?;
            } else if self.is("++") || self.is("--") {
                let step = if self.is("++") { 1.0 } else { -1.0 };
                self.at += 1;
                self.check_place(&own)?;
                let ty = own.ty.clone();
                own = Expr::new(Kind::Step(Box::new(own), step, false), ty);
            } else {
                return Ok(own);
            }
        }
    }

    fn member(own: Expr, field: &str) -> Parsed<Expr> {
        if let Ty::Struct(made) = &own.ty {
            let index = made.fields.iter().position(|f| f.0 == field);
            let index = index.ok_or_else(|| format!("there is no field '{field}'"))?;
            let ty = made.fields[index].1.clone();
            return Ok(Expr::new(Kind::Field(Box::new(own), index), ty));
        }
        let wrong = || format!("there is no component '{field}'");
        if !own.ty.is_vector() || !(1..=4).contains(&field.len()) {
            return Err(wrong());
        }
        let sets = ["xyzw", "rgba", "stpq"];
        let set = sets
            .iter()
            .find(|s| field.chars().all(|c| s.contains(c)))
            .ok_or_else(wrong)?;
        let places: Vec<u8> = field.chars().filter_map(|c| set.find(c)).map(|i| i as u8).collect();
        if places.iter().any(|p| u32::from(*p) >= own.ty.length()) {
            return Err(wrong());
        }
        let ty = Ty::of(&own.ty.scalar(), places.len() as u8);
        Ok(Expr::new(Kind::Swizzle(Box::new(own), places), ty))
    }

    fn arguments(&mut self) -> Parsed<Vec<Expr>> {
        self.need("(")?;
        let mut out = Vec::new();
        if self.is_word("void") {
            self.at += 1;
        }
        while !self.eat(")") {
            if !out.is_empty() {
                self.need(",")?;
            }
            out.push(self.assignment()?);
        }
        Ok(out)
    }

    fn unit(&mut self) -> Parsed<Expr> {
        let token = self.peek().cloned().ok_or("the shader ends too early")?;
        match token {
            Token::Whole(value) => {
                self.at += 1;
                Ok(Expr::new(Kind::Number(value as f32), Ty::Int))
            }
            Token::Real(value) => {
                self.at += 1;
                Ok(Expr::new(Kind::Number(value), Ty::Float))
            }
            Token::Sign("(") => {
                self.at += 1;
                let inner = self.expression()?;
                self.need(")")?;
                Ok(inner)
            }
            Token::Word(word) => {
                if word == "true" || word == "false" {
                    self.at += 1;
                    return Ok(Expr::new(Kind::Number(f32::from(u8::from(word == "true"))), Ty::Bool));
                }
                if let Some(ty) = self.type_at() {
                    self.at += 1;
                    let ty = self.dimension(ty)?;
                    let args = self.arguments()?;
                    return Self::build(ty, args);
                }
                self.at += 1;
                match self.is("(") {
                    true => {
                        let args = self.arguments()?;
                        self.call(&word, args)
                    }
                    false => {
                        let id = self.find(&word).ok_or_else(|| format!("'{word}' is not known"))?;
                        Ok(Expr::new(Kind::Var(id), self.module.vars[id].ty.clone()))
                    }
                }
            }
            other @ Token::Sign(_) => Err(format!("{other:?} is not expected")),
        }
    }

    fn build(ty: Ty, args: Vec<Expr>) -> Parsed<Expr> {
        let given: usize = args.iter().map(|a| a.ty.width()).sum();
        let is_flat = args
            .iter()
            .all(|a| a.ty.is_scalar() || a.ty.is_vector() || matches!(a.ty, Ty::Matrix(_)));
        let is_valid = match &ty {
            Ty::Struct(made) => {
                made.fields.len() == args.len() && made.fields.iter().zip(&args).all(|(f, a)| f.1 == a.ty)
            }
            Ty::Array(inner, count) => args.len() == *count as usize && args.iter().all(|a| a.ty == **inner),
            Ty::Void | Ty::Sampler | Ty::Cube => false,
            Ty::Matrix(_) if args.len() == 1 => args[0].ty.is_scalar() || matches!(args[0].ty, Ty::Matrix(_)),
            _ if args.len() == 1 && args[0].ty.is_scalar() => true,
            _ => is_flat && given >= ty.width() && !args.is_empty(),
        };
        match is_valid {
            true => Ok(Expr::new(Kind::Build(args), ty)),
            false => Err(format!("{ty:?} cannot be built from these values")),
        }
    }

    fn call(&mut self, name: &str, mut args: Vec<Expr>) -> Parsed<Expr> {
        let is_match = |f: &Function| {
            f.name == name
                && f.params.len() == args.len()
                && f.params
                    .iter()
                    .zip(&args)
                    .all(|(p, a)| self.module.vars[p.0].ty == a.ty)
        };
        if let Some(index) = self.module.functions.iter().position(is_match) {
            let function = &self.module.functions[index];
            for (param, arg) in function.params.iter().zip(&args) {
                if param.1 != Pass::In {
                    self.check_place(arg)?;
                }
            }
            return Ok(Expr::new(Kind::Call(index, args), function.result.clone()));
        }
        let own = known(name, args.len()).ok_or_else(|| format!("'{name}' does not take these values"))?;
        let (least, most) = arity(own);
        if !(least..=most).contains(&args.len()) {
            return Err(format!("'{name}' takes {least} values"));
        }
        if matches!(own, Known::Sample | Known::SampleLevel) {
            let is_placed = matches!(
                (&args[0].ty, &args[1].ty),
                (Ty::Sampler, Ty::Vector(2)) | (Ty::Cube, Ty::Vector(3))
            );
            let is_valid = is_placed && args.get(2).is_none_or(|a| a.ty == Ty::Float);
            if own == Known::Sample {
                args.truncate(2);
            }
            return match is_valid {
                true => Ok(Expr::new(Kind::Known(own, args), Ty::Vector(4))),
                false => Err("a texture is read with wrong values".into()),
            };
        }
        let is_flag = matches!(own, Known::Any | Known::All | Known::Not);
        let compares = matches!(
            own,
            Known::Less | Known::More | Known::AtMost | Known::AtLeast | Known::Equal | Known::Unequal
        );
        if !is_flag && !compares {
            args = args.into_iter().map(Self::loosened).collect();
        }
        let all = wide(args.iter());
        let is_numeric =
            |a: &Expr| (a.ty == all || a.ty == Ty::Float) && matches!(a.ty, Ty::Float | Ty::Vector(_) | Ty::Matrix(_));
        let is_valid = match own {
            Known::Any | Known::All | Known::Not => matches!(args[0].ty, Ty::Bools(_)),
            _ if compares => args[0].ty == args[1].ty && args[0].ty.is_vector(),
            Known::Multiply => args.iter().all(|a| a.ty == all),
            Known::Cross => args.iter().all(|a| a.ty == Ty::Vector(3)),
            Known::Dot | Known::Distance | Known::Reflect | Known::FaceForward | Known::Pow | Known::Atan2 => {
                args.iter().all(|a| a.ty == all && !matches!(a.ty, Ty::Matrix(_)))
            }
            _ => args.iter().all(is_numeric) && !matches!(all, Ty::Matrix(_)),
        };
        if !is_valid {
            return Err(format!("'{name}' does not take these values"));
        }
        let ty = match own {
            Known::Any | Known::All => Ty::Bool,
            Known::Length | Known::Distance | Known::Dot => Ty::Float,
            _ if compares => Ty::Bools(args[0].ty.length() as u8),
            Known::Not => args[0].ty.clone(),
            _ => all,
        };
        Ok(Expr::new(Kind::Known(own, args), ty))
    }
}

pub fn parse(source: &str, is_vertex: bool) -> Result<Module, String> {
    let mut parser = Parser {
        tokens: tokens(source)?,
        at: 0,
        depth: 0,
        module: Module::default(),
        scopes: vec![HashMap::new()],
        structs: HashMap::new(),
        result: Ty::Void,
        is_vertex,
    };
    let own: &[(&str, Ty, Role)] = match is_vertex {
        true => &[
            ("gl_Position", Ty::Vector(4), Role::Position),
            ("gl_PointSize", Ty::Float, Role::PointSize),
        ],
        false => &[
            ("gl_FragColor", Ty::Vector(4), Role::Output),
            ("gl_FragCoord", Ty::Vector(4), Role::Place),
            ("gl_FrontFacing", Ty::Bool, Role::Facing),
            ("gl_PointCoord", Ty::Vector(2), Role::PointPlace),
        ],
    };
    for (name, ty, role) in own {
        parser.add_var((*name).into(), ty.clone(), *role, false);
    }
    parser.scopes.push(HashMap::new());
    while parser.peek().is_some() {
        parser.outer()?;
    }
    let is_main = |f: &Function| f.name == "main" && f.params.is_empty() && f.body.is_some();
    let main = parser
        .module
        .functions
        .iter()
        .position(is_main)
        .ok_or("there is no 'main'")?;
    parser.module.main = main;
    Ok(parser.module)
}
