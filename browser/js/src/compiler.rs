use std::cell::{Cell, OnceCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::ast::*;
use crate::code::{Capture, MemberKind, Op, Proto, Site, Target, TemplateParts, Visible};
use crate::heap::{Heap, Key as PropKey};
use crate::lexer::SyntaxError;
use crate::value::{Str, Value};

type Result<T> = std::result::Result<T, SyntaxError>;

const GLOBAL_SCOPE: ScopeId = 0;
const MAX_CODE: usize = 1 << 22;

enum Control<'a> {
    Loop {
        labels: Vec<Name>,
        breaks: Vec<usize>,
        continues: Vec<usize>,
    },
    Block {
        labels: Vec<Name>,
        is_switch: bool,
        breaks: Vec<usize>,
    },
    Try,
    Finally(&'a Statement),
    Iterator(u32),
}

struct State<'a> {
    proto: Proto,
    slots: HashMap<(ScopeId, usize), u32>,
    ups: HashMap<(ScopeId, usize), u32>,
    outer_ups: HashMap<u32, u32>,
    name_index: HashMap<PropKey, u32>,
    label: usize,
    controls: Vec<Control<'a>>,
    chains: Vec<Vec<usize>>,
    is_async: bool,
    is_generator: bool,
}

#[derive(Clone, Copy)]
enum Variable {
    Local(u32),
    Cell(u32),
    Up(u32),
    Global,
}

pub struct Compiler<'a> {
    heap: &'a mut Heap,
    scopes: &'a [Scope],
    imports: &'a HashMap<Name, Name>,
    outer: &'a [Visible],
    keeps_declarations: bool,
    states: Vec<State<'a>>,
    scope: ScopeId,
    source: Rc<str>,
}

fn empty_proto(name: &Name, source: &Rc<str>, text: (u32, u32)) -> Proto {
    Proto {
        name: name.clone(),
        code: Vec::new(),
        constants: Vec::new(),
        names: Vec::new(),
        loops: Default::default(),
        caches: OnceCell::new(),
        functions: Vec::new(),
        templates: Vec::new(),
        template_objects: Vec::new(),
        regexes: Vec::new(),
        captures: Vec::new(),
        sites: Vec::new(),
        params: 0,
        length: 0,
        locals: 0,
        keeps_arguments: false,
        is_arrow: false,
        is_async: false,
        is_generator: false,
        is_constructor: false,
        is_class: false,
        is_derived: false,
        source: source.clone(),
        text,
        places: Vec::new(),
    }
}

pub fn compile(script: &Script, source: Rc<str>, heap: &mut Heap, around: Option<&Site>) -> Result<Proto> {
    let mut compiler = Compiler {
        heap,
        scopes: &script.scopes,
        imports: &script.imports,
        outer: around.map_or(&[], |site| &site.visible),
        keeps_declarations: around.is_some_and(|site| site.is_in_function),
        states: Vec::new(),
        scope: GLOBAL_SCOPE,
        source: source.clone(),
    };
    compiler.push_state(empty_proto(&"".into(), &source, (0, 0)));
    for (index, binding) in script.scopes[0].bindings.iter().enumerate() {
        if compiler.outer_for(&binding.name, Some(binding.kind)).is_some() {
            continue;
        }
        let is_lexical = matches!(binding.kind, BindingKind::Let | BindingKind::Const);
        if compiler.keeps_declarations {
            let slot = compiler.local();
            compiler.state().slots.insert((GLOBAL_SCOPE, index), slot);
            if binding.captured {
                compiler.emit(if is_lexical {
                    Op::NewCell(slot)
                } else {
                    Op::BoxLocal(slot)
                });
            }
            continue;
        }
        let name = compiler.name_of(&binding.name);
        compiler.emit(if is_lexical {
            Op::DeclareLexical(name)
        } else {
            Op::DeclareVar(name)
        });
    }
    let result = compiler.local();
    compiler.hoist(&script.body)?;
    for statement in &script.body {
        match statement {
            Statement::Expr(expr, at) => {
                compiler.place(*at);
                compiler.expr(expr)?;
                compiler.emit(Op::PopLocal(result));
            }
            other => compiler.statement(other)?,
        }
    }
    compiler.emit(Op::GetLocal(result));
    compiler.emit(Op::Return);
    compiler.finish()
}

fn fuse(open: &[Op]) -> Option<(usize, Op)> {
    let small = |slot: u32| u16::try_from(slot).ok();
    Some(match *open {
        [.., Op::GetLocal(from), Op::Increment(by), Op::PopLocal(to)] if from == to => {
            (3, Op::StepLocal(small(from)?, by.try_into().ok()?))
        }
        [.., Op::GetLocals(a, b), Op::Binary(operator), Op::PopLocal(to)] => {
            (3, Op::Combine(operator, a, b, small(to)?))
        }
        [.., Op::GetLocal(slot), Op::Int(value), Op::JumpUnless(operator, target)] => {
            (3, Op::JumpUnlessInt(operator, small(slot)?, value, target))
        }
        [.., Op::GetLocals(a, b), Op::JumpUnless(operator, target)] => {
            (2, Op::JumpUnlessLocals(operator, a, b, target))
        }
        [.., Op::SetLocal(slot), Op::Pop] => (2, Op::PopLocal(slot)),
        [.., Op::GetLocal(a), Op::GetLocal(b)] => (2, Op::GetLocals(small(a)?, small(b)?)),
        [.., Op::GetLocal(slot), Op::GetField(name)] => (2, Op::GetLocalField(small(slot)?, name)),
        [.., Op::This, Op::GetField(name)] => (2, Op::GetThisField(name)),
        [.., Op::Int(value), Op::Binary(operator)] => (2, Op::BinaryInt(operator, value.try_into().ok()?)),
        [.., Op::Binary(operator), Op::JumpIfFalse(target)] if operator.compares() => {
            (2, Op::JumpUnless(operator, target))
        }
        _ => return None,
    })
}

impl<'a> Compiler<'a> {
    fn push_state(&mut self, proto: Proto) {
        self.states.push(State {
            is_async: proto.is_async,
            is_generator: proto.is_generator,
            proto,
            slots: HashMap::new(),
            ups: HashMap::new(),
            outer_ups: HashMap::new(),
            name_index: HashMap::new(),
            label: 0,
            controls: Vec::new(),
            chains: Vec::new(),
        });
    }

    fn finish(&mut self) -> Result<Proto> {
        match self.states.pop() {
            Some(mut state) if state.proto.code.len() < MAX_CODE => {
                state.proto.shrink();
                Ok(state.proto)
            }
            _ => Err(SyntaxError {
                message: "The program is too large".into(),
                at: 0,
            }),
        }
    }

    fn state(&mut self) -> &mut State<'a> {
        let last = self.states.len() - 1;
        &mut self.states[last]
    }

    fn emit(&mut self, op: Op) -> usize {
        let state = self.state();
        let code = &mut state.proto.code;
        let before = code.len();
        code.push(op);
        while let Some((count, fused)) = fuse(&code[state.label..]) {
            code.truncate(code.len() - count);
            code.push(fused);
        }
        if code.len() <= before {
            let end = code.len() as Target;
            let places = state.proto.places.iter_mut().rev();
            places.take_while(|p| p.0 >= end).for_each(|p| p.0 = end - 1);
        }
        state.proto.code.len() - 1
    }

    fn here(&mut self) -> Target {
        let state = self.state();
        state.label = state.proto.code.len();
        state.label as Target
    }

    fn effect(&mut self, expr: &'a Expr) -> Result<()> {
        match expr {
            Expr::Update { grows, target, .. } => self.update(*grows, true, target)?,
            expr => self.expr(expr)?,
        }
        self.emit(Op::Pop);
        Ok(())
    }

    fn patch(&mut self, at: usize) {
        let here = self.here();
        self.patch_to(at, here);
    }

    fn patch_to(&mut self, at: usize, to: Target) {
        match &mut self.state().proto.code[at] {
            Op::Jump(t)
            | Op::JumpIfFalse(t)
            | Op::JumpUnless(_, t)
            | Op::JumpUnlessInt(_, _, _, t)
            | Op::JumpUnlessLocals(_, _, _, t)
            | Op::JumpIfTrue(t)
            | Op::JumpIfFalseKeep(t)
            | Op::JumpIfTrueKeep(t)
            | Op::JumpIfPresentKeep(t)
            | Op::JumpIfNullish(t)
            | Op::JumpIfCalleeNullish(t)
            | Op::JumpIfDefined(t)
            | Op::IterNext(_, t)
            | Op::IterResult(t)
            | Op::PushTry(t)
            | Op::PushFinally(t) => *t = to,
            _ => {}
        }
    }

    fn place(&mut self, at: u32) {
        let proto = &mut self.state().proto;
        proto.places.push((proto.code.len() as Target, at));
    }

    fn local(&mut self) -> u32 {
        let proto = &mut self.state().proto;
        proto.locals += 1;
        proto.locals - 1
    }

    fn constant(&mut self, value: Value) -> u32 {
        let constants = &mut self.state().proto.constants;
        constants.push(value);
        constants.len() as u32 - 1
    }

    fn name_key(&mut self, key: PropKey) -> u32 {
        let state = self.state();
        if let Some(known) = state.name_index.get(&key) {
            return *known;
        }
        state.proto.names.push(key);
        let index = state.proto.names.len() as u32 - 1;
        state.name_index.insert(key, index);
        index
    }

    fn name_of(&mut self, name: &str) -> u32 {
        let key = self.heap.named(name);
        self.name_key(key)
    }

    fn cached(&mut self, name: &str, make: impl FnOnce(u32) -> Op) {
        let key = self.heap.named(name);
        let state = self.state();
        state.proto.names.push(key);
        let index = state.proto.names.len() as u32 - 1;
        self.emit(make(index));
    }

    fn error<T>(&self, message: &str) -> Result<T> {
        Err(SyntaxError {
            message: message.into(),
            at: 0,
        })
    }

    fn string(&mut self, units: &[u16]) {
        let index = self.constant(Value::String(Str::from_units(units)));
        self.emit(Op::Const(index));
    }

    fn text(&mut self, text: &str) {
        let index = self.constant(Value::from(text));
        self.emit(Op::Const(index));
    }

    fn number(&mut self, value: f64) {
        let is_int = value.trunc() == value && value.abs() < 1e9 && !(value == 0.0 && value.is_sign_negative());
        if is_int {
            self.emit(Op::Int(value as i32));
        } else {
            let index = self.constant(Value::Number(value));
            self.emit(Op::Const(index));
        }
    }

    fn lookup(&mut self, name: &str) -> (Variable, Option<BindingKind>) {
        let mut scope = Some(self.scope);
        let mut level = self.states.len() - 1;
        while let Some(id) = scope {
            let info = &self.scopes[id as usize];
            if let Some(index) = info.bindings.position(name) {
                let binding = &info.bindings[index];
                let is_own = self.keeps_declarations && self.states[0].slots.contains_key(&(id, index));
                if id == GLOBAL_SCOPE && !is_own {
                    let kind = binding.kind;
                    return match self.outer_for(name, Some(kind)) {
                        Some(found) => self.reach_outer(found),
                        None => (Variable::Global, Some(kind)),
                    };
                }
                let variable = match (level + 1 == self.states.len(), binding.captured) {
                    (true, captured) => match self.state().slots.get(&(id, index)) {
                        Some(slot) if captured => Variable::Cell(*slot),
                        Some(slot) => Variable::Local(*slot),
                        None => Variable::Global,
                    },
                    (false, _) => {
                        let last = self.states.len() - 1;
                        Variable::Up(self.capture(last, level, (id, index)))
                    }
                };
                return (variable, Some(binding.kind));
            }
            if info.is_function && info.parent.is_some() {
                level = level.saturating_sub(1);
            }
            scope = info.parent;
        }
        match self.outer_for(name, None) {
            Some(found) => self.reach_outer(found),
            None => (Variable::Global, None),
        }
    }

    fn outer_for(&self, name: &str, declared: Option<BindingKind>) -> Option<usize> {
        if matches!(declared, Some(BindingKind::Let | BindingKind::Const)) {
            return None;
        }
        self.outer.iter().position(|v| *v.name == *name)
    }

    fn reach_outer(&mut self, found: usize) -> (Variable, Option<BindingKind>) {
        let mut index = found as u32;
        for state in self.states.iter_mut().skip(1) {
            index = *state.outer_ups.entry(index).or_insert_with(|| {
                state.proto.captures.push(Capture { is_local: false, index });
                state.proto.captures.len() as u32 - 1
            });
        }
        (Variable::Up(index), Some(self.outer[found].kind))
    }

    fn visible(&mut self) -> Vec<Visible> {
        let mut names: Vec<Name> = Vec::new();
        let is_listed = |id: &ScopeId| *id != GLOBAL_SCOPE || self.keeps_declarations;
        let mut scope = Some(self.scope).filter(is_listed);
        let scopes = self.scopes;
        while let Some(id) = scope {
            let info = &scopes[id as usize];
            names.extend(info.bindings.iter().map(|b| b.name.clone()));
            scope = info.parent.filter(is_listed);
        }
        names.extend(self.outer.iter().map(|v| v.name.clone()));
        let mut seen = HashSet::new();
        names.retain(|name| !name.starts_with('%') && seen.insert(name.clone()));
        let found = names.into_iter().filter_map(|name| {
            let (variable, kind) = self.lookup(&name);
            let from = match variable {
                Variable::Cell(index) => Capture { is_local: true, index },
                Variable::Up(index) => Capture { is_local: false, index },
                Variable::Local(_) | Variable::Global => return None,
            };
            let kind = kind.filter(|k| *k != BindingKind::Import)?;
            Some(Visible { name, kind, from })
        });
        found.collect()
    }

    fn direct_eval(&mut self, arguments: &'a [Expr], at: u32) -> Result<bool> {
        if arguments.iter().any(|a| matches!(a, Expr::Spread(_))) {
            return Ok(false);
        }
        arguments.iter().try_for_each(|a| self.expr(a))?;
        let visible = self.visible();
        let is_in_function = self.states.len() > 1 || self.keeps_declarations;
        let sites = &mut self.state().proto.sites;
        sites.push(Site {
            visible,
            is_in_function,
        });
        let site = sites.len() as u32 - 1;
        self.place(at);
        self.emit(Op::Eval(arguments.len() as u32, site));
        Ok(true)
    }

    fn capture(&mut self, state: usize, owner: usize, binding: (ScopeId, usize)) -> u32 {
        if let Some(known) = self.states[state].ups.get(&binding) {
            return *known;
        }
        let capture = match state == owner + 1 {
            true => Capture {
                is_local: true,
                index: self.states[owner].slots.get(&binding).copied().unwrap_or(0),
            },
            false => Capture {
                is_local: false,
                index: self.capture(state - 1, owner, binding),
            },
        };
        let state = &mut self.states[state];
        state.proto.captures.push(capture);
        let index = state.proto.captures.len() as u32 - 1;
        state.ups.insert(binding, index);
        index
    }

    fn objects(&self, name: &str) -> Vec<Name> {
        let mut found = Vec::new();
        let mut scope = (!name.starts_with('%')).then_some(self.scope);
        while let Some(id) = scope {
            let info = &self.scopes[id as usize];
            if info.bindings.position(name).is_some() {
                break;
            }
            found.extend(info.object.clone());
            scope = info.parent;
        }
        found
    }

    fn through_objects(
        &mut self,
        objects: &[Name],
        name: &str,
        at: u32,
        found: impl Fn(&mut Self),
        otherwise: impl FnOnce(&mut Self),
    ) {
        let mut ends = Vec::new();
        for object in objects {
            self.text(name);
            self.read(object, at);
            self.emit(Op::Binary(Binary::In));
            let next = self.emit(Op::JumpIfFalse(0));
            self.read(object, at);
            found(self);
            ends.push(self.emit(Op::Jump(0)));
            self.patch(next);
        }
        otherwise(self);
        ends.into_iter().for_each(|end| self.patch(end));
    }

    fn read(&mut self, name: &str, at: u32) {
        let objects = self.objects(name);
        self.through_objects(
            &objects,
            name,
            at,
            |this| this.cached(name, Op::GetField),
            |this| this.read_bound(name, at),
        );
    }

    fn read_bound(&mut self, name: &str, at: u32) {
        if name == "undefined" {
            self.emit(Op::Undefined);
            return;
        }
        self.place(at);
        let (variable, kind) = self.lookup(name);
        match variable {
            Variable::Local(slot) => drop(self.emit(Op::GetLocal(slot))),
            Variable::Cell(slot) => drop(self.emit(Op::GetCell(slot))),
            Variable::Up(index) => drop(self.emit(Op::GetUp(index))),
            Variable::Global => self.cached(name, Op::GetGlobal),
        }
        if kind == Some(BindingKind::Import)
            && let Some(field) = self.imports.get(name)
        {
            self.cached(field, Op::GetField);
        }
    }

    fn write(&mut self, name: &str, initializes: bool) {
        let objects = self.objects(name);
        self.through_objects(
            &objects,
            name,
            0,
            |this| {
                this.emit(Op::Swap);
                this.cached(name, Op::SetField);
            },
            |this| this.write_bound(name, initializes),
        );
    }

    fn write_bound(&mut self, name: &str, initializes: bool) {
        let (variable, kind) = self.lookup(name);
        if !initializes
            && matches!(
                kind,
                Some(BindingKind::Const | BindingKind::SelfName | BindingKind::Import)
            )
        {
            if kind != Some(BindingKind::SelfName) {
                let name = self.name_of(name);
                self.emit(Op::ConstAssign(name));
            }
            return;
        }
        let is_lexical = matches!(kind, Some(BindingKind::Let | BindingKind::Const));
        match variable {
            Variable::Local(slot) => drop(self.emit(Op::SetLocal(slot))),
            Variable::Cell(slot) if initializes => drop(self.emit(Op::InitCell(slot))),
            Variable::Cell(slot) => drop(self.emit(Op::SetCell(slot))),
            Variable::Up(index) => drop(self.emit(Op::SetUp(index))),
            Variable::Global => {
                let name = self.name_of(name);
                self.emit(if initializes && is_lexical {
                    Op::InitLexical(name)
                } else {
                    Op::SetGlobal(name)
                });
            }
        }
    }

    fn enter(&mut self, scope: ScopeId) -> ScopeId {
        let before = std::mem::replace(&mut self.scope, scope);
        let scopes = self.scopes;
        for (index, binding) in scopes[scope as usize].bindings.iter().enumerate() {
            let slot = match self.state().slots.get(&(scope, index)) {
                Some(slot) => *slot,
                None => self.local(),
            };
            self.state().slots.insert((scope, index), slot);
            if binding.captured {
                self.emit(Op::NewCell(slot));
            }
        }
        before
    }

    fn hoist(&mut self, body: &'a [Statement]) -> Result<()> {
        for mut statement in body {
            while let Statement::Labeled(_, inner) = statement {
                statement = inner;
            }
            if let Statement::Function(function) = statement {
                self.function(function)?;
                self.write(&function.name, true);
                self.emit(Op::Pop);
            }
        }
        Ok(())
    }

    fn list(&mut self, body: &'a [Statement]) -> Result<()> {
        self.hoist(body)?;
        body.iter().try_for_each(|s| self.statement(s))
    }

    fn function(&mut self, function: &'a Function) -> Result<()> {
        let mut proto = empty_proto(&function.name, &self.source.clone(), function.text);
        proto.is_arrow = function.kind == FunctionKind::Arrow;
        proto.is_async = function.is_async;
        proto.is_generator = function.is_generator;
        proto.is_class = matches!(
            function.kind,
            FunctionKind::Constructor | FunctionKind::DerivedConstructor
        );
        proto.is_derived = function.kind == FunctionKind::DerivedConstructor;
        let is_plain = function.kind == FunctionKind::Normal && !function.is_async && !function.is_generator;
        proto.is_constructor = is_plain || proto.is_class;
        proto.params = function.params.len() as u32;
        proto.locals = proto.params;
        let optional = |p: &Pattern| matches!(p, Pattern::Default(..) | Pattern::Rest(_));
        proto.length = function
            .params
            .iter()
            .position(optional)
            .unwrap_or(function.params.len()) as u32;
        let info = &self.scopes[function.scope as usize];
        let has_rest = function.params.iter().any(|p| matches!(p, Pattern::Rest(_)));
        proto.keeps_arguments = info.uses_arguments || has_rest;
        self.push_state(proto);
        let before = std::mem::replace(&mut self.scope, function.scope);
        for (position, param) in function.params.iter().enumerate() {
            if let Pattern::Target(Expr::Name(name, _)) = param
                && let Some(index) = info.bindings.position(name)
            {
                self.state().slots.insert((function.scope, index), position as u32);
            }
        }
        for (index, binding) in info.bindings.iter().enumerate() {
            let known = self.state().slots.get(&(function.scope, index)).copied();
            let slot = match known {
                Some(slot) => slot,
                None => self.local(),
            };
            self.state().slots.insert((function.scope, index), slot);
            if binding.captured {
                let is_lexical = matches!(binding.kind, BindingKind::Let | BindingKind::Const);
                self.emit(if is_lexical {
                    Op::NewCell(slot)
                } else {
                    Op::BoxLocal(slot)
                });
            }
        }
        if function.own_name && info.bindings.iter().any(|b| b.kind == BindingKind::SelfName) {
            self.emit(Op::Callee);
            self.write(&function.name, true);
            self.emit(Op::Pop);
        }
        if info.uses_arguments {
            self.emit(Op::Arguments);
            self.write("arguments", true);
            self.emit(Op::Pop);
        }
        for (position, param) in function.params.iter().enumerate() {
            match param {
                Pattern::Target(Expr::Name(..)) => {}
                Pattern::Rest(inner) => {
                    self.emit(Op::RestArguments(position as u32));
                    self.bind(inner, true)?;
                }
                pattern => {
                    self.emit(Op::GetLocal(position as u32));
                    self.bind(pattern, true)?;
                }
            }
        }
        self.list(&function.body)?;
        self.emit(Op::Undefined);
        self.emit(Op::Return);
        self.scope = before;
        let proto = self.finish()?;
        self.closure(proto);
        Ok(())
    }

    fn closure(&mut self, proto: Proto) {
        let functions = &mut self.state().proto.functions;
        functions.push(Rc::new(proto));
        let index = functions.len() as u32 - 1;
        self.emit(Op::Closure(index));
    }

    fn class(&mut self, class: &'a Class) -> Result<()> {
        let before = self.enter(class.scope);
        match &class.parent {
            Some(parent) => self.expr(parent)?,
            None => drop(self.emit(Op::Hole)),
        }
        let is_derived = class.parent.is_some();
        let name: Name = class.name.clone().unwrap_or_else(|| "".into());
        match &class.constructor {
            Some(constructor) => {
                self.function(constructor)?;
                let functions = &mut self.state().proto.functions;
                if let Some(proto) = functions.last_mut().and_then(Rc::get_mut) {
                    proto.name = name;
                    proto.text = class.text;
                }
            }
            None => {
                let mut proto = empty_proto(&name, &self.source.clone(), class.text);
                proto.is_class = true;
                proto.is_constructor = true;
                proto.is_derived = is_derived;
                proto.keeps_arguments = is_derived;
                proto.code = match is_derived {
                    true => vec![Op::SuperForward, Op::Return],
                    false => vec![Op::Undefined, Op::Return],
                };
                self.closure(proto);
            }
        }
        self.emit(Op::MakeClass(is_derived));
        let is_bound = !self.scopes[class.scope as usize].bindings.is_empty();
        if let Some(name) = class.name.as_ref().filter(|_| is_bound) {
            self.emit(Op::Pick(1));
            self.write(name, true);
            self.emit(Op::Pop);
        }
        let mut late = Vec::new();
        for member in &class.members {
            match &member.role {
                MemberRole::Field(_) if member.is_static => {
                    let slot = match &member.key {
                        Key::Computed(_) => {
                            let slot = self.local();
                            self.key(&member.key)?;
                            self.emit(Op::PopLocal(slot));
                            Some(slot)
                        }
                        _ => None,
                    };
                    late.push((member, slot));
                }
                MemberRole::Block(_) => late.push((member, None)),
                MemberRole::Function(role, function) => {
                    self.key(&member.key)?;
                    self.function(function)?;
                    let kind = match role {
                        Role::Getter => MemberKind::Getter,
                        Role::Setter => MemberKind::Setter,
                        _ => MemberKind::Method,
                    };
                    self.emit(Op::ClassMember(kind, member.is_static));
                }
                MemberRole::Field(value) => {
                    self.key(&member.key)?;
                    match value {
                        Some(value) => self.function(value)?,
                        None => drop(self.emit(Op::Undefined)),
                    }
                    self.emit(Op::ClassField(false));
                }
            }
        }
        for (member, slot) in late {
            match &member.role {
                MemberRole::Block(body) => {
                    self.function(body)?;
                    self.emit(Op::ClassBlock);
                }
                MemberRole::Field(value) => {
                    match slot {
                        Some(slot) => drop(self.emit(Op::GetLocal(slot))),
                        None => self.key(&member.key)?,
                    }
                    match value {
                        Some(value) => self.function(value)?,
                        None => drop(self.emit(Op::Undefined)),
                    }
                    self.emit(Op::ClassField(true));
                }
                MemberRole::Function(..) => {}
            }
        }
        self.emit(Op::Pop);
        self.scope = before;
        Ok(())
    }

    fn key(&mut self, key: &'a Key) -> Result<()> {
        match key {
            Key::Name(name) | Key::Private(name) => self.text(name),
            Key::Number(value) => self.number(*value),
            Key::Computed(expr) => {
                self.expr(expr)?;
                self.emit(Op::ToKey);
            }
        }
        Ok(())
    }

    fn bind(&mut self, pattern: &'a Pattern, declares: bool) -> Result<()> {
        match pattern {
            Pattern::Target(Expr::Name(name, at)) => {
                self.place(*at);
                self.write(name, declares);
                self.emit(Op::Pop);
            }
            Pattern::Target(Expr::Member(object, key, at)) => {
                let value = self.local();
                self.emit(Op::PopLocal(value));
                self.expr(object)?;
                self.place(*at);
                match &**key {
                    Key::Name(name) | Key::Private(name) => {
                        self.emit(Op::GetLocal(value));
                        self.cached(name, Op::SetField);
                    }
                    key => {
                        self.key(key)?;
                        self.emit(Op::GetLocal(value));
                        self.emit(Op::SetIndex);
                    }
                }
                self.emit(Op::Pop);
            }
            Pattern::Target(_) => return self.error("Invalid assignment target"),
            Pattern::Default(inner, default) => {
                let skip = self.emit(Op::JumpIfDefined(0));
                self.expr(default)?;
                self.patch(skip);
                self.bind(inner, declares)?;
            }
            Pattern::Rest(inner) => self.bind(inner, declares)?,
            Pattern::Array(items, rest) => {
                let walker = self.local();
                self.local();
                self.emit(Op::Iterate);
                self.emit(Op::PopLocal(walker + 1));
                self.emit(Op::PopLocal(walker));
                for item in items {
                    self.emit(Op::IterTake(walker));
                    match item {
                        Some(item) => self.bind(item, declares)?,
                        None => drop(self.emit(Op::Pop)),
                    }
                }
                match rest {
                    Some(rest) => {
                        self.emit(Op::IterRest(walker));
                        self.bind(rest, declares)?;
                    }
                    None => drop(self.emit(Op::IterClose(walker))),
                }
            }
            Pattern::Object(items, rest) => {
                self.emit(Op::CheckObject);
                let source = self.local();
                self.emit(Op::PopLocal(source));
                let mut keys = Vec::new();
                for (key, inner) in items {
                    if rest.is_some() {
                        let slot = self.local();
                        self.key(key)?;
                        self.emit(Op::PopLocal(slot));
                        keys.push(slot);
                        self.emit(Op::GetLocal(source));
                        self.emit(Op::GetLocal(slot));
                        self.emit(Op::GetIndex);
                    } else {
                        self.emit(Op::GetLocal(source));
                        self.member(key)?;
                    }
                    self.bind(inner, declares)?;
                }
                if let Some(rest) = rest {
                    self.emit(Op::GetLocal(source));
                    for slot in &keys {
                        self.emit(Op::GetLocal(*slot));
                    }
                    self.emit(Op::RestObject(keys.len() as u32));
                    self.bind(rest, declares)?;
                }
            }
        }
        Ok(())
    }

    fn member(&mut self, key: &'a Key) -> Result<()> {
        match key {
            Key::Name(name) | Key::Private(name) => self.cached(name, Op::GetField),
            key => {
                self.key(key)?;
                self.emit(Op::GetIndex);
            }
        }
        Ok(())
    }

    fn labels(&mut self, statement: &'a Statement) -> (Vec<Name>, &'a Statement) {
        let mut labels = Vec::new();
        let mut at = statement;
        while let Statement::Labeled(name, inner) = at {
            labels.push(name.clone());
            at = inner;
        }
        (labels, at)
    }

    fn begin_loop(&mut self, labels: Vec<Name>) {
        self.state().controls.push(Control::Loop {
            labels,
            breaks: Vec::new(),
            continues: Vec::new(),
        });
    }

    fn end_loop(&mut self, continue_at: Target) {
        if let Some(Control::Loop { breaks, continues, .. }) = self.state().controls.pop() {
            continues.into_iter().for_each(|at| self.patch_to(at, continue_at));
            breaks.into_iter().for_each(|at| self.patch(at));
        }
    }

    fn unwind(&mut self, down_to: usize) -> Result<()> {
        let mut parked = Vec::new();
        while self.state().controls.len() > down_to {
            let Some(control) = self.state().controls.pop() else {
                break;
            };
            match &control {
                Control::Try => drop(self.emit(Op::PopTry)),
                Control::Iterator(slot) => drop(self.emit(Op::IterClose(*slot))),
                Control::Finally(body) => {
                    let body = *body;
                    parked.push(control);
                    self.statement(body)?;
                    continue;
                }
                _ => {}
            }
            parked.push(control);
        }
        parked.reverse();
        self.state().controls.extend(parked);
        Ok(())
    }

    fn leave(&mut self, label: Option<&Name>, continues: bool) -> Result<()> {
        let matches = |c: &Control| match c {
            Control::Loop { labels, .. } => label.is_none_or(|l| labels.contains(l)),
            Control::Block { labels, is_switch, .. } => !continues && label.map_or(*is_switch, |l| labels.contains(l)),
            _ => false,
        };
        let Some(at) = self.state().controls.iter().rposition(matches) else {
            return self.error("Illegal break or continue statement");
        };
        self.unwind(at + 1)?;
        let jump = self.emit(Op::Jump(0));
        match &mut self.state().controls[at] {
            Control::Loop { continues: list, .. } if continues => list.push(jump),
            Control::Loop { breaks, .. } | Control::Block { breaks, .. } => breaks.push(jump),
            _ => {}
        }
        Ok(())
    }

    fn statement(&mut self, statement: &'a Statement) -> Result<()> {
        match statement {
            Statement::Empty | Statement::Function(_) => {}
            Statement::With(scope, object, body) => {
                self.expr(object)?;
                let before = self.enter(*scope);
                if let Some(name) = self.scopes[*scope as usize].object.clone() {
                    self.write(&name, true);
                }
                self.emit(Op::Pop);
                self.nested(body)?;
                self.scope = before;
            }
            Statement::Expr(expr, at) => {
                self.place(*at);
                self.effect(expr)?;
            }
            Statement::Declare(kind, list) => self.declare(*kind, list)?,
            Statement::Class(class) => {
                self.class(class)?;
                if let Some(name) = &class.name {
                    self.write(name, true);
                }
                self.emit(Op::Pop);
            }
            Statement::Return(value) => {
                match value {
                    Some(value) => self.expr(value)?,
                    None => drop(self.emit(Op::Undefined)),
                }
                if self.state().is_async && self.state().is_generator {
                    self.emit(Op::Await);
                }
                self.unwind(0)?;
                self.emit(Op::Return);
            }
            Statement::If(test, then, other) => {
                self.expr(test)?;
                let skip = self.emit(Op::JumpIfFalse(0));
                self.nested(then)?;
                match other {
                    Some(other) => {
                        let end = self.emit(Op::Jump(0));
                        self.patch(skip);
                        self.nested(other)?;
                        self.patch(end);
                    }
                    None => self.patch(skip),
                }
            }
            Statement::Block(scope, body) => {
                let before = self.enter(*scope);
                self.list(body)?;
                self.scope = before;
            }
            Statement::Labeled(..) => {
                let (labels, inner) = self.labels(statement);
                match inner {
                    Statement::For { .. }
                    | Statement::ForIn(_)
                    | Statement::ForOf(_)
                    | Statement::While(..)
                    | Statement::DoWhile(..) => self.repeat(inner, labels)?,
                    _ => {
                        self.state().controls.push(Control::Block {
                            labels,
                            is_switch: false,
                            breaks: Vec::new(),
                        });
                        self.statement(inner)?;
                        self.end_block();
                    }
                }
            }
            Statement::Break(label) => self.leave(label.as_ref(), false)?,
            Statement::Continue(label) => self.leave(label.as_ref(), true)?,
            Statement::Throw(value, at) => {
                self.expr(value)?;
                self.place(*at);
                self.emit(Op::Throw);
            }
            Statement::Try { block, catch, finally } => self.guarded(block, catch.as_deref(), finally.as_deref())?,
            Statement::Switch(subject, scope, cases) => self.switch(subject, *scope, cases)?,
            _ => self.repeat(statement, Vec::new())?,
        }
        Ok(())
    }

    fn nested(&mut self, statement: &'a Statement) -> Result<()> {
        self.hoist(std::slice::from_ref(statement))?;
        self.statement(statement)
    }

    fn end_block(&mut self) {
        if let Some(Control::Block { breaks, .. }) = self.state().controls.pop() {
            breaks.into_iter().for_each(|at| self.patch(at));
        }
    }

    fn declare(&mut self, kind: Declaration, list: &'a [(Pattern, Option<Expr>)]) -> Result<()> {
        for (pattern, value) in list {
            match value {
                Some(value) => self.expr(value)?,
                None if kind == Declaration::Var => continue,
                None => drop(self.emit(Op::Undefined)),
            }
            self.bind(pattern, true)?;
        }
        Ok(())
    }

    fn switch(&mut self, subject: &'a Expr, scope: ScopeId, cases: &'a [(Option<Expr>, Vec<Statement>)]) -> Result<()> {
        let slot = self.local();
        self.expr(subject)?;
        self.emit(Op::PopLocal(slot));
        let before = self.enter(scope);
        for (_, body) in cases {
            self.hoist(body)?;
        }
        let mut entries = Vec::new();
        for (test, _) in cases {
            entries.push(match test {
                Some(test) => {
                    self.emit(Op::GetLocal(slot));
                    self.expr(test)?;
                    self.emit(Op::Binary(Binary::StrictEq));
                    Some(self.emit(Op::JumpIfTrue(0)))
                }
                None => None,
            });
        }
        let otherwise = self.emit(Op::Jump(0));
        self.state().controls.push(Control::Block {
            labels: Vec::new(),
            is_switch: true,
            breaks: Vec::new(),
        });
        let mut has_default = false;
        for ((_, body), entry) in cases.iter().zip(entries) {
            match entry {
                Some(entry) => self.patch(entry),
                None => {
                    has_default = true;
                    self.patch(otherwise);
                }
            }
            body.iter().try_for_each(|s| self.statement(s))?;
        }
        if !has_default {
            self.patch(otherwise);
        }
        self.end_block();
        self.scope = before;
        Ok(())
    }

    fn guarded(
        &mut self,
        block: &'a Statement,
        catch: Option<&'a (ScopeId, Option<Pattern>, Statement)>,
        finally: Option<&'a Statement>,
    ) -> Result<()> {
        let outer = match finally {
            Some(finally) => {
                self.state().controls.push(Control::Finally(finally));
                self.state().controls.push(Control::Try);
                Some(self.emit(Op::PushFinally(0)))
            }
            None => None,
        };
        if let Some((scope, pattern, body)) = catch {
            let handler = self.emit(Op::PushTry(0));
            self.state().controls.push(Control::Try);
            self.statement(block)?;
            self.state().controls.pop();
            self.emit(Op::PopTry);
            let end = self.emit(Op::Jump(0));
            self.patch(handler);
            let before = self.enter(*scope);
            match pattern {
                Some(pattern) => self.bind(pattern, true)?,
                None => drop(self.emit(Op::Pop)),
            }
            self.statement(body)?;
            self.scope = before;
            self.patch(end);
        } else {
            self.statement(block)?;
        }
        if let (Some(outer), Some(finally)) = (outer, finally) {
            self.state().controls.pop();
            self.state().controls.pop();
            self.emit(Op::PopTry);
            self.statement(finally)?;
            let end = self.emit(Op::Jump(0));
            self.patch(outer);
            let thrown = self.local();
            self.emit(Op::PopLocal(thrown));
            self.statement(finally)?;
            self.emit(Op::GetLocal(thrown));
            self.emit(Op::Throw);
            self.patch(end);
        }
        Ok(())
    }

    fn repeat(&mut self, statement: &'a Statement, labels: Vec<Name>) -> Result<()> {
        match statement {
            Statement::While(test, body) => {
                let start = self.here();
                self.expr(test)?;
                let end = self.emit(Op::JumpIfFalse(0));
                self.begin_loop(labels);
                self.nested(body)?;
                self.emit(Op::Jump(start));
                self.patch(end);
                self.end_loop(start);
            }
            Statement::DoWhile(body, test) => {
                let start = self.here();
                self.begin_loop(labels);
                self.nested(body)?;
                let again = self.here();
                self.expr(test)?;
                self.emit(Op::JumpIfTrue(start));
                self.end_loop(again);
            }
            Statement::For {
                scope,
                start,
                test,
                step,
                body,
            } => {
                let before = self.enter(*scope);
                match start {
                    ForStart::Nothing => {}
                    ForStart::Expr(expr) => {
                        self.expr(expr)?;
                        self.emit(Op::Pop);
                    }
                    ForStart::Declare(kind, list) => self.declare(*kind, list)?,
                }
                let top = self.here();
                let end = match test {
                    Some(test) => {
                        self.expr(test)?;
                        Some(self.emit(Op::JumpIfFalse(0)))
                    }
                    None => None,
                };
                self.begin_loop(labels);
                self.nested(body)?;
                let again = self.here();
                let scopes = self.scopes;
                for (index, binding) in scopes[*scope as usize].bindings.iter().enumerate() {
                    if binding.captured
                        && let Some(slot) = self.state().slots.get(&(*scope, index)).copied()
                    {
                        self.emit(Op::CopyCell(slot));
                    }
                }
                if let Some(step) = step {
                    self.effect(step)?;
                }
                self.emit(Op::Jump(top));
                end.into_iter().for_each(|at| self.patch(at));
                self.end_loop(again);
                self.scope = before;
            }
            Statement::ForIn(whole) | Statement::ForOf(whole) => {
                self.each(whole, matches!(statement, Statement::ForIn(_)), labels)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn each(&mut self, whole: &'a Loop, is_in: bool, labels: Vec<Name>) -> Result<()> {
        let walker = self.local();
        self.local();
        self.expr(&whole.source)?;
        self.emit(match (is_in, whole.is_await) {
            (true, _) => Op::ForInKeys,
            (_, true) => Op::IterateAsync,
            _ => Op::Iterate,
        });
        self.emit(Op::PopLocal(walker + 1));
        self.emit(Op::PopLocal(walker));
        let is_closing = !is_in && !whole.is_await;
        let guard = is_closing.then(|| self.emit(Op::PushFinally(0)));
        let top = self.here();
        self.begin_loop(labels);
        let end = match whole.is_await {
            true => {
                self.emit(Op::IterCallNext(walker));
                self.emit(Op::Await);
                self.emit(Op::IterResult(0))
            }
            false => self.emit(Op::IterNext(walker, 0)),
        };
        if !is_in {
            let at = self.state().controls.len() - 1;
            self.state().controls.insert(at, Control::Iterator(walker));
            if is_closing {
                self.state().controls.insert(at + 1, Control::Try);
            }
        }
        let before = self.enter(whole.scope);
        self.bind(&whole.target, whole.declaration.is_some())?;
        self.nested(&whole.body)?;
        self.scope = before;
        self.emit(Op::Jump(top));
        if is_in {
            self.patch(end);
            self.end_loop(top);
            return Ok(());
        }
        let Some(Control::Loop { breaks, continues, .. }) = self.state().controls.pop() else {
            return Ok(());
        };
        self.state().controls.pop();
        if is_closing {
            self.state().controls.pop();
        }
        continues.into_iter().for_each(|at| self.patch_to(at, top));
        if let Some(guard) = guard {
            self.patch(guard);
            self.emit(Op::IterAbort(walker));
            self.emit(Op::Throw);
        }
        let mut after = None;
        if !breaks.is_empty() {
            breaks.into_iter().for_each(|at| self.patch(at));
            if is_closing {
                self.emit(Op::PopTry);
            }
            self.emit(Op::IterClose(walker));
            after = is_closing.then(|| self.emit(Op::Jump(0)));
        }
        self.patch(end);
        if is_closing {
            self.emit(Op::PopTry);
        }
        if let Some(after) = after {
            self.patch(after);
        }
        Ok(())
    }

    fn arguments(&mut self, arguments: &'a [Expr]) -> Result<Option<u32>> {
        if arguments.iter().any(|a| matches!(a, Expr::Spread(_))) {
            self.elements(arguments.iter().map(Some))?;
            return Ok(None);
        }
        arguments.iter().try_for_each(|a| self.expr(a))?;
        Ok(Some(arguments.len() as u32))
    }

    fn elements(&mut self, items: impl Iterator<Item = Option<&'a Expr>>) -> Result<()> {
        let mut dense = 0;
        let mut made = false;
        for item in items {
            match item {
                Some(Expr::Spread(inner)) => {
                    if !std::mem::replace(&mut made, true) {
                        self.emit(Op::NewArray(dense));
                    }
                    self.expr(inner)?;
                    self.emit(Op::AppendSpread);
                }
                Some(item) => {
                    self.expr(item)?;
                    if made {
                        self.emit(Op::Append);
                    } else {
                        dense += 1;
                    }
                }
                None => {
                    if !std::mem::replace(&mut made, true) {
                        self.emit(Op::NewArray(dense));
                    }
                    self.emit(Op::AppendHole);
                }
            }
            if dense >= 256 && !made {
                made = true;
                self.emit(Op::NewArray(dense));
            }
        }
        if !made {
            self.emit(Op::NewArray(dense));
        }
        Ok(())
    }

    fn callee(&mut self, callee: &'a Expr) -> Result<()> {
        match callee {
            Expr::Member(object, key, at) => {
                self.expr(object)?;
                self.place(*at);
                self.method(key)?;
            }
            Expr::OptionalMember(object, key, at) => {
                self.expr(object)?;
                self.short_circuit(Op::JumpIfNullish(0));
                self.place(*at);
                self.method(key)?;
            }
            Expr::SuperMember(key) => {
                self.key(key)?;
                self.emit(Op::GetSuper);
                self.emit(Op::This);
            }
            Expr::Chain(inner) if matches!(&**inner, Expr::Member(..) | Expr::OptionalMember(..)) => {
                self.state().chains.push(Vec::new());
                self.callee(inner)?;
                let end = self.emit(Op::Jump(0));
                for at in self.state().chains.pop().unwrap_or_default() {
                    self.patch(at);
                }
                self.emit(Op::Undefined);
                self.patch(end);
            }
            Expr::Name(name, at) if !self.objects(name).is_empty() => {
                let objects = self.objects(name);
                self.through_objects(
                    &objects,
                    name,
                    *at,
                    |this| this.cached(name, Op::GetMethod),
                    |this| {
                        this.read_bound(name, *at);
                        this.emit(Op::Undefined);
                    },
                );
            }
            other => {
                self.expr(other)?;
                self.emit(Op::Undefined);
            }
        }
        Ok(())
    }

    fn method(&mut self, key: &'a Key) -> Result<()> {
        match key {
            Key::Name(name) | Key::Private(name) => self.cached(name, Op::GetMethod),
            key => {
                self.key(key)?;
                self.emit(Op::GetIndexMethod);
            }
        }
        Ok(())
    }

    fn short_circuit(&mut self, op: Op) {
        let at = self.emit(op);
        if let Some(chain) = self.state().chains.last_mut() {
            chain.push(at);
        }
    }

    fn call(&mut self, arguments: &'a [Expr], at: u32) -> Result<()> {
        let count = self.arguments(arguments)?;
        self.place(at);
        self.emit(count.map_or(Op::CallSpread, Op::Call));
        Ok(())
    }

    fn assign(&mut self, operator: AssignOp, target: &'a Pattern, value: &'a Expr) -> Result<()> {
        if operator == AssignOp::Plain {
            return self.assign_plain(target, value);
        }
        let Pattern::Target(target) = target else {
            return self.error("Invalid assignment target");
        };
        let mut skip = None;
        let mut reads = |this: &mut Self| match operator {
            AssignOp::Logical(Logical::And) => skip = Some(this.emit(Op::JumpIfFalseKeep(0))),
            AssignOp::Logical(Logical::Or) => skip = Some(this.emit(Op::JumpIfTrueKeep(0))),
            AssignOp::Logical(Logical::Nullish) => skip = Some(this.emit(Op::JumpIfPresentKeep(0))),
            _ => {}
        };
        let joins = |this: &mut Self| {
            if let AssignOp::Binary(operator) = operator {
                this.emit(Op::Binary(operator));
            }
        };
        match target {
            Expr::Name(name, at) => {
                self.read(name, *at);
                reads(self);
                self.expr(value)?;
                joins(self);
                self.write(name, false);
            }
            Expr::Member(object, key, at) => {
                let (holder, index) = (self.local(), self.local());
                self.expr(object)?;
                self.emit(Op::PopLocal(holder));
                let name = match &**key {
                    Key::Name(name) | Key::Private(name) => Some(name),
                    key => {
                        self.key(key)?;
                        self.emit(Op::PopLocal(index));
                        None
                    }
                };
                self.emit(Op::GetLocal(holder));
                self.place(*at);
                match name {
                    Some(name) => self.cached(name, Op::GetField),
                    None => {
                        self.emit(Op::GetLocal(index));
                        self.emit(Op::GetIndex);
                    }
                }
                reads(self);
                self.expr(value)?;
                joins(self);
                self.store_member(holder, index, name);
            }
            Expr::SuperMember(key) => {
                self.key(key)?;
                self.emit(Op::GetSuper);
                reads(self);
                self.expr(value)?;
                joins(self);
                self.key(key)?;
                self.emit(Op::Swap);
                self.emit(Op::SetSuper);
            }
            _ => return self.error("Invalid assignment target"),
        }
        skip.into_iter().for_each(|at| self.patch(at));
        Ok(())
    }

    fn store_member(&mut self, holder: u32, index: u32, name: Option<&Name>) {
        let value = self.local();
        self.emit(Op::PopLocal(value));
        self.emit(Op::GetLocal(holder));
        match name {
            Some(name) => {
                self.emit(Op::GetLocal(value));
                self.cached(name, Op::SetField);
            }
            None => {
                self.emit(Op::GetLocal(index));
                self.emit(Op::GetLocal(value));
                self.emit(Op::SetIndex);
            }
        }
    }

    fn assign_plain(&mut self, target: &'a Pattern, value: &'a Expr) -> Result<()> {
        match target {
            Pattern::Target(Expr::Name(name, at)) => {
                self.expr(value)?;
                self.place(*at);
                self.write(name, false);
            }
            Pattern::Target(Expr::Member(object, key, at)) => {
                self.expr(object)?;
                match &**key {
                    Key::Name(name) | Key::Private(name) => {
                        self.expr(value)?;
                        self.place(*at);
                        self.cached(name, Op::SetField);
                    }
                    key => {
                        self.key(key)?;
                        self.expr(value)?;
                        self.place(*at);
                        self.emit(Op::SetIndex);
                    }
                }
            }
            Pattern::Target(Expr::SuperMember(key)) => {
                self.key(key)?;
                self.expr(value)?;
                self.emit(Op::SetSuper);
            }
            pattern => {
                self.expr(value)?;
                self.emit(Op::Dup);
                self.bind(pattern, false)?;
            }
        }
        Ok(())
    }

    fn update(&mut self, grows: bool, prefix: bool, target: &'a Expr) -> Result<()> {
        let by = if grows { 1 } else { -1 };
        let old = self.local();
        let step = |this: &mut Self| {
            if !prefix {
                this.emit(Op::ToNumeric);
                this.emit(Op::SetLocal(old));
            }
            this.emit(Op::Increment(by));
        };
        match target {
            Expr::Name(name, at) => {
                self.read(name, *at);
                step(self);
                self.write(name, false);
            }
            Expr::Member(object, key, at) => {
                let (holder, index) = (self.local(), self.local());
                self.expr(object)?;
                self.emit(Op::SetLocal(holder));
                self.place(*at);
                let name = match &**key {
                    Key::Name(name) | Key::Private(name) => {
                        self.cached(name, Op::GetField);
                        Some(name)
                    }
                    key => {
                        self.key(key)?;
                        self.emit(Op::SetLocal(index));
                        self.emit(Op::GetIndex);
                        None
                    }
                };
                step(self);
                self.store_member(holder, index, name);
            }
            _ => return self.error("Invalid operand of an update"),
        }
        if !prefix {
            self.emit(Op::Pop);
            self.emit(Op::GetLocal(old));
        }
        Ok(())
    }

    fn object(&mut self, items: &'a [Property]) -> Result<()> {
        self.emit(Op::NewObject(items.len() as u32));
        for item in items {
            match item {
                Property::Pair(Key::Name(name), value, role @ (Role::Value | Role::Method)) => {
                    self.expr(value)?;
                    if matches!(role, Role::Method) {
                        self.emit(Op::SetHome(1));
                    }
                    let name = self.name_of(name);
                    self.emit(Op::DefineField(name));
                }
                Property::Pair(key, value, role) => {
                    self.key(key)?;
                    self.expr(value)?;
                    if matches!(role, Role::Method) {
                        self.emit(Op::SetHome(2));
                    }
                    self.emit(match role {
                        Role::Getter => Op::DefineAccessor(MemberKind::Getter),
                        Role::Setter => Op::DefineAccessor(MemberKind::Setter),
                        _ => Op::DefineComputed,
                    });
                }
                Property::Shorthand(name, at) => {
                    self.read(name, *at);
                    let name = self.name_of(name);
                    self.emit(Op::DefineField(name));
                }
                Property::Spread(value) => {
                    self.expr(value)?;
                    self.emit(Op::SpreadObject);
                }
                Property::Defaulted(..) => return self.error("Invalid shorthand property initializer"),
            }
        }
        Ok(())
    }

    fn yield_each(&mut self) {
        let walker = self.local();
        self.local();
        self.emit(Op::IterateAsync);
        self.emit(Op::PopLocal(walker + 1));
        self.emit(Op::PopLocal(walker));
        let top = self.here();
        self.emit(Op::IterCallNext(walker));
        self.emit(Op::Await);
        let end = self.emit(Op::IterResult(0));
        self.emit(Op::Yield);
        self.emit(Op::Pop);
        self.emit(Op::Jump(top));
        self.patch(end);
        self.emit(Op::Undefined);
    }

    fn logical(&mut self, operator: Logical, left: &'a Expr, right: &'a Expr) -> Result<()> {
        self.expr(left)?;
        let skip = self.emit(match operator {
            Logical::And => Op::JumpIfFalseKeep(0),
            Logical::Or => Op::JumpIfTrueKeep(0),
            Logical::Nullish => Op::JumpIfPresentKeep(0),
        });
        self.expr(right)?;
        self.patch(skip);
        Ok(())
    }

    fn typeof_bound(&mut self, name: &str, at: u32) {
        if matches!(self.lookup(name).0, Variable::Global) {
            let name = self.name_of(name);
            self.emit(Op::TypeofGlobal(name));
        } else {
            self.read_bound(name, at);
            self.emit(Op::Typeof);
        }
    }

    fn unary(&mut self, operator: Unary, operand: &'a Expr) -> Result<()> {
        match (operator, operand) {
            (Unary::Typeof, Expr::Name(name, at))
                if matches!(self.lookup(name).0, Variable::Global) || !self.objects(name).is_empty() =>
            {
                let objects = self.objects(name);
                self.through_objects(
                    &objects,
                    name,
                    *at,
                    |this| {
                        this.cached(name, Op::GetField);
                        this.emit(Op::Typeof);
                    },
                    |this| this.typeof_bound(name, *at),
                );
                return Ok(());
            }
            (Unary::Delete, Expr::Member(object, key, _)) => {
                self.expr(object)?;
                self.key(key)?;
                self.emit(Op::Delete);
                return Ok(());
            }
            _ => {}
        }
        self.expr(operand)?;
        match operator {
            Unary::Minus => drop(self.emit(Op::Negate)),
            Unary::Plus => drop(self.emit(Op::ToNumber)),
            Unary::Not => drop(self.emit(Op::Not)),
            Unary::BitNot => drop(self.emit(Op::BitNot)),
            Unary::Typeof => drop(self.emit(Op::Typeof)),
            Unary::Void | Unary::Delete => {
                self.emit(Op::Pop);
                self.emit(if operator == Unary::Void {
                    Op::Undefined
                } else {
                    Op::True
                });
            }
        }
        Ok(())
    }

    fn expr(&mut self, expr: &'a Expr) -> Result<()> {
        match expr {
            Expr::Null => drop(self.emit(Op::Null)),
            Expr::Bool(value) => drop(self.emit(if *value { Op::True } else { Op::False })),
            Expr::Number(value) => self.number(*value),
            Expr::Big(value) => {
                let index = self.constant(Value::Big(value.clone()));
                self.emit(Op::Const(index));
            }
            Expr::String(units) => self.string(units),
            Expr::Name(name, at) => self.read(name, *at),
            Expr::This(strict) => drop(self.emit(if *strict { Op::StrictThis } else { Op::This })),
            Expr::NewTarget => drop(self.emit(Op::NewTarget)),
            Expr::Template(parts, values) => {
                for (i, part) in parts.iter().enumerate() {
                    self.string(part);
                    if let Some(value) = values.get(i) {
                        self.expr(value)?;
                    }
                }
                self.emit(Op::Join((parts.len() + values.len()) as u32));
            }
            Expr::Tagged(tag, template, values) => {
                self.callee(tag)?;
                let text = |t: &Rc<[u16]>| Value::String(Str::from_units(t));
                let parts = TemplateParts {
                    cooked: template
                        .cooked
                        .iter()
                        .map(|c| c.as_ref().map_or(Value::Undefined, text))
                        .collect(),
                    raw: template.raw.iter().map(|r| Value::from(&**r)).collect(),
                };
                let proto = &mut self.state().proto;
                proto.templates.push(parts);
                proto.template_objects.push(Cell::new(None));
                let index = proto.templates.len() as u32 - 1;
                self.emit(Op::TemplateObject(index));
                values.iter().try_for_each(|v| self.expr(v))?;
                self.emit(Op::Call(values.len() as u32 + 1));
            }
            Expr::Regex(body, flags) => {
                let regexes = &mut self.state().proto.regexes;
                regexes.push((body.clone(), flags.clone()));
                let index = regexes.len() as u32 - 1;
                self.emit(Op::Regex(index));
            }
            Expr::Array(items) => self.elements(items.iter().map(Option::as_ref))?,
            Expr::Object(items) => self.object(items)?,
            Expr::Function(function) => self.function(function)?,
            Expr::Class(class) => self.class(class)?,
            Expr::Unary(operator, operand) => self.unary(*operator, operand)?,
            Expr::Update { grows, prefix, target } => self.update(*grows, *prefix, target)?,
            Expr::Binary(operator, left, right) => {
                self.expr(left)?;
                self.expr(right)?;
                self.emit(Op::Binary(*operator));
            }
            Expr::Logical(operator, left, right) => self.logical(*operator, left, right)?,
            Expr::Assign(operator, target, value) => self.assign(*operator, target, value)?,
            Expr::Condition(test, then, other) => {
                self.expr(test)?;
                let skip = self.emit(Op::JumpIfFalse(0));
                self.expr(then)?;
                let end = self.emit(Op::Jump(0));
                self.patch(skip);
                self.expr(other)?;
                self.patch(end);
            }
            Expr::Call(callee, arguments, at) => {
                self.callee(callee)?;
                let is_eval = matches!(&**callee, Expr::Name(name, _) if &**name == "eval");
                if !(is_eval && self.direct_eval(arguments, *at)?) {
                    self.call(arguments, *at)?;
                }
            }
            Expr::OptionalCall(callee, arguments, at) => {
                self.callee(callee)?;
                self.short_circuit(Op::JumpIfCalleeNullish(0));
                self.call(arguments, *at)?;
            }
            Expr::New(callee, arguments, at) => {
                self.expr(callee)?;
                let count = self.arguments(arguments)?;
                self.place(*at);
                self.emit(count.map_or(Op::NewSpread, Op::New));
            }
            Expr::Super(arguments) => {
                let count = self.arguments(arguments)?;
                self.emit(count.map_or(Op::SuperSpread, Op::SuperCall));
            }
            Expr::SuperMember(key) => {
                self.key(key)?;
                self.emit(Op::GetSuper);
            }
            Expr::Member(object, key, at) => {
                self.expr(object)?;
                self.place(*at);
                self.member(key)?;
            }
            Expr::OptionalMember(object, key, at) => {
                self.expr(object)?;
                self.short_circuit(Op::JumpIfNullish(0));
                self.place(*at);
                self.member(key)?;
            }
            Expr::Chain(inner) => {
                self.state().chains.push(Vec::new());
                self.expr(inner)?;
                for at in self.state().chains.pop().unwrap_or_default() {
                    self.patch(at);
                }
            }
            Expr::PrivateIn(name, object) => {
                self.expr(object)?;
                let name = self.name_of(name);
                self.emit(Op::PrivateIn(name));
            }
            Expr::Spread(_) => return self.error("Unexpected spread"),
            Expr::Sequence(all) => {
                for (i, item) in all.iter().enumerate() {
                    if i > 0 {
                        self.emit(Op::Pop);
                    }
                    self.expr(item)?;
                }
            }
            Expr::Yield(value, delegates) => {
                match value {
                    Some(value) => self.expr(value)?,
                    None => drop(self.emit(Op::Undefined)),
                }
                let is_async = self.state().is_async;
                if *delegates && is_async {
                    self.yield_each();
                } else if *delegates {
                    self.emit(Op::Iterate);
                    self.emit(Op::Undefined);
                    self.emit(Op::YieldAll);
                } else {
                    if is_async {
                        self.emit(Op::Await);
                    }
                    self.emit(Op::Yield);
                }
            }
            Expr::Await(value) => {
                self.expr(value)?;
                self.emit(Op::Await);
            }
        }
        Ok(())
    }
}
