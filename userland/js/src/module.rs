use std::rc::Rc;

use crate::ast::*;
use crate::lexer::Token;
use crate::parser::{Parser, Result, name_function};

const DEFINE: &str = "%define";
const START: &str = "%start";
const META: &str = "%meta";
pub const IMPORT: &str = "%import";
const DEFAULT: &str = "%default";
const DEFAULT_EXPORT: &str = "default";

#[derive(Default)]
pub struct Module {
    pub requests: Vec<Name>,
    pub sources: Vec<usize>,
    pub stars: Vec<usize>,
    pub fixed: Vec<Name>,
    params: Vec<Name>,
    exports: Vec<(Name, Name)>,
}

fn call(name: &str, arguments: Vec<Expr>, at: u32) -> Expr {
    Expr::Call(Box::new(Expr::Name(name.into(), at)), arguments, at)
}

fn pattern_names(pattern: &Pattern, out: &mut Vec<Name>) {
    match pattern {
        Pattern::Target(Expr::Name(name, _)) => out.push(name.clone()),
        Pattern::Target(_) => {}
        Pattern::Array(items, rest) => {
            let all = items.iter().flatten().chain(rest.as_deref());
            all.for_each(|p| pattern_names(p, out));
        }
        Pattern::Object(items, rest) => {
            let all = items.iter().map(|(_, p)| p).chain(rest.as_deref());
            all.for_each(|p| pattern_names(p, out));
        }
        Pattern::Default(inner, _) | Pattern::Rest(inner) => pattern_names(inner, out),
    }
}

impl Module {
    fn request(&mut self, name: &Name) -> usize {
        let known = self.requests.iter().position(|r| r == name);
        known.unwrap_or_else(|| {
            self.requests.push(name.clone());
            self.requests.len() - 1
        })
    }
}

pub fn parse_module(text: &str) -> Result<(Script, Module)> {
    let mut parser = Parser::new(text)?;
    let mut module = Module::default();
    parser.enter_function(None, true, false, false);
    parser.strict = true;
    let scope = parser.scope;
    for name in [DEFINE, START, META, IMPORT] {
        parser.declare(&name.into(), BindingKind::Param)?;
        module.params.push(name.into());
    }
    let mut items = Vec::new();
    while parser.token != Token::End {
        items.push(parser.module_item(&mut module)?);
    }
    let mut body = vec![parser.definitions(&module)];
    parser.uses(&START.into());
    let start = Expr::Name(START.into(), 0);
    body.push(Statement::Expr(Expr::Await(Box::new(start)), 0));
    body.extend(items);
    parser.scope = 0;
    parser.resolve();
    let function = Function {
        name: "".into(),
        kind: FunctionKind::Normal,
        is_async: true,
        is_generator: false,
        params: module
            .params
            .iter()
            .map(|p| Pattern::Target(Expr::Name(p.clone(), 0)))
            .collect(),
        body,
        scope,
        own_name: false,
        text: (0, 0),
    };
    let script = Script {
        body: vec![Statement::Expr(Expr::Function(Box::new(function)), 0)],
        scopes: parser.scopes,
        imports: parser.imports,
    };
    Ok((script, module))
}

impl Parser<'_> {
    fn module_name(&mut self) -> Result<Name> {
        match self.advance()? {
            Token::Name(name, _) => Ok(name),
            Token::String(units) => Ok(String::from_utf16_lossy(&units).into()),
            _ => self.unexpected(),
        }
    }

    fn source(&mut self, module: &mut Module) -> Result<usize> {
        let Token::String(units) = self.advance()? else {
            return self.unexpected();
        };
        if self.is_word("with") || self.is_word("assert") && !self.newline {
            self.advance()?;
            self.primary()?;
        }
        Ok(module.request(&String::from_utf16_lossy(&units).into()))
    }

    fn import(&mut self, module: &mut Module, local: Name, field: Option<Name>) -> Result<()> {
        let kind = if field.is_some() {
            BindingKind::Import
        } else {
            BindingKind::Param
        };
        self.declare(&local, kind)?;
        if let Some(field) = field {
            self.imports.insert(local.clone(), field);
        }
        module.params.push(local);
        Ok(())
    }

    fn import_statement(&mut self, module: &mut Module) -> Result<()> {
        self.advance()?;
        if matches!(self.token, Token::String(_)) {
            self.source(module)?;
            return self.semicolon();
        }
        let before = module.params.len();
        loop {
            if self.eat("*")? {
                if !self.eat_word("as")? {
                    return self.unexpected();
                }
                let local = self.binding_name()?;
                self.import(module, local, None)?;
            } else if self.eat("{")? {
                while !self.eat("}")? {
                    let field = self.module_name()?;
                    let local = match self.eat_word("as")? {
                        true => self.binding_name()?,
                        false => field.clone(),
                    };
                    self.import(module, local, Some(field))?;
                    if !self.is("}") {
                        self.expect(",")?;
                    }
                }
            } else {
                let local = self.binding_name()?;
                self.import(module, local, Some(DEFAULT_EXPORT.into()))?;
            }
            if !self.eat(",")? {
                break;
            }
        }
        self.end_import(module, before)
    }

    fn end_import(&mut self, module: &mut Module, before: usize) -> Result<()> {
        if !self.eat_word("from")? {
            return self.unexpected();
        }
        let source = self.source(module)?;
        let count = module.params.len() - before;
        module.sources.extend(std::iter::repeat_n(source, count));
        self.semicolon()
    }

    fn module_item(&mut self, module: &mut Module) -> Result<Statement> {
        if self.is_word("import") && !matches!(self.peek()?.0, Token::Punct("(" | ".")) {
            self.import_statement(module)?;
            return Ok(Statement::Empty);
        }
        match self.eat_word("export")? {
            true => self.export(module),
            false => self.statement(),
        }
    }

    fn export(&mut self, module: &mut Module) -> Result<Statement> {
        if self.eat("*")? {
            if self.eat_word("as")? {
                let exported = self.module_name()?;
                let before = module.params.len();
                let local: Name = format!("%{before}").into();
                self.import(module, local.clone(), None)?;
                module.exports.push((exported, local));
                self.end_import(module, before)?;
            } else {
                if !self.eat_word("from")? {
                    return self.unexpected();
                }
                let source = self.source(module)?;
                module.stars.push(source);
                self.semicolon()?;
            }
            return Ok(Statement::Empty);
        }
        if self.eat("{")? {
            let mut pairs = Vec::new();
            while !self.eat("}")? {
                let local = self.module_name()?;
                let exported = match self.eat_word("as")? {
                    true => self.module_name()?,
                    false => local.clone(),
                };
                pairs.push((exported, local));
                if !self.is("}") {
                    self.expect(",")?;
                }
            }
            if !self.is_word("from") {
                module.exports.extend(pairs);
                self.semicolon()?;
                return Ok(Statement::Empty);
            }
            let before = module.params.len();
            for (exported, field) in pairs {
                let local: Name = format!("%{}", module.params.len()).into();
                self.import(module, local.clone(), Some(field))?;
                module.exports.push((exported, local));
            }
            self.end_import(module, before)?;
            return Ok(Statement::Empty);
        }
        match self.eat_word("default")? {
            true => self.default_export(module),
            false => self.declared_export(module),
        }
    }

    fn declared_export(&mut self, module: &mut Module) -> Result<Statement> {
        let statement = self.statement()?;
        let mut names = Vec::new();
        match &statement {
            Statement::Declare(_, list) => list.iter().for_each(|(p, _)| pattern_names(p, &mut names)),
            Statement::Function(function) => names.push(function.name.clone()),
            Statement::Class(class) => names.extend(class.name.clone()),
            _ => return self.error("Unexpected token 'export'"),
        }
        if matches!(statement, Statement::Declare(Declaration::Const, _)) {
            module.fixed.extend(names.iter().cloned());
        }
        module.exports.extend(names.into_iter().map(|n| (n.clone(), n)));
        Ok(statement)
    }

    fn default_export(&mut self, module: &mut Module) -> Result<Statement> {
        let exported: Name = DEFAULT_EXPORT.into();
        let local: Name = DEFAULT.into();
        if self.is_word("function") || self.is_async_function()? {
            let mut function = self.function(false)?;
            function.own_name = false;
            if function.name.is_empty() {
                function.name = local;
            }
            self.declare(&function.name, BindingKind::Function)?;
            self.uses(&function.name);
            module.exports.push((exported, function.name.clone()));
            return Ok(Statement::Function(function));
        }
        if self.is_word("class") {
            let class = self.class()?;
            if let Some(name) = class.name.clone() {
                self.declare(&name, BindingKind::Let)?;
                self.uses(&name);
                module.exports.push((exported, name));
                return Ok(Statement::Class(class));
            }
            return self.default_value(module, Expr::Class(class));
        }
        let value = self.assignment()?;
        self.semicolon()?;
        self.default_value(module, value)
    }

    fn default_value(&mut self, module: &mut Module, mut value: Expr) -> Result<Statement> {
        let local: Name = DEFAULT.into();
        name_function(&mut value, &DEFAULT_EXPORT.into());
        self.declare(&local, BindingKind::Const)?;
        self.uses(&local);
        module.fixed.push(DEFAULT_EXPORT.into());
        module.exports.push((DEFAULT_EXPORT.into(), local.clone()));
        let target = Pattern::Target(Expr::Name(local, 0));
        Ok(Statement::Declare(Declaration::Const, vec![(target, Some(value))]))
    }

    fn definitions(&mut self, module: &Module) -> Statement {
        let outer = self.scope;
        let mut getters = Vec::new();
        for (exported, local) in &module.exports {
            let scope = self.open(true, true);
            self.uses(local);
            self.scope = outer;
            let getter = Function {
                name: exported.clone(),
                kind: FunctionKind::Arrow,
                is_async: false,
                is_generator: false,
                params: Vec::new(),
                body: vec![Statement::Return(Some(Expr::Name(local.clone(), 0)))],
                scope,
                own_name: false,
                text: (0, 0),
            };
            let getter = Expr::Function(Box::new(getter));
            getters.push(Property::Pair(Key::Name(exported.clone()), getter, Role::Value));
        }
        self.uses(&DEFINE.into());
        Statement::Expr(call(DEFINE, vec![Expr::Object(getters)], 0), 0)
    }

    pub fn import_expression(&mut self, at: u32) -> Result<Expr> {
        if self.eat(".")? {
            if !self.eat_word("meta")? {
                return self.unexpected();
            }
            let meta: Rc<str> = META.into();
            self.uses(&meta);
            return Ok(Expr::Name(meta, at));
        }
        self.expect("(")?;
        let source = self.assignment()?;
        if self.eat(",")? && !self.is(")") {
            self.assignment()?;
            self.eat(",")?;
        }
        self.expect(")")?;
        self.uses(&IMPORT.into());
        Ok(call(IMPORT, vec![source], at))
    }
}
