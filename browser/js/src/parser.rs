use std::collections::HashMap;

use crate::ast::*;
use crate::lexer::{Lexer, SyntaxError, Token};

pub type Result<T> = std::result::Result<T, SyntaxError>;

const MAX_DEPTH: u32 = 1200;
const MAX_WITH_DEPTH: usize = 8;
const RESERVED: [&str; 33] = [
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "import",
    "in",
    "instanceof",
    "new",
    "null",
    "return",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
];
const ARGUMENTS: &str = "arguments";
const STRICT: &str = "use strict";

const fn is_lexical(kind: BindingKind) -> bool {
    matches!(kind, BindingKind::Let | BindingKind::Const)
}

pub struct Parser<'a> {
    lexer: Lexer<'a>,
    pub token: Token,
    start: usize,
    end: usize,
    pub newline: bool,
    pub scopes: Vec<Scope>,
    pub scope: ScopeId,
    hoisted: Vec<(usize, Name, ScopeId)>,
    pub imports: HashMap<Name, Name>,
    pub strict: bool,
    depth: u32,
    in_async: bool,
    in_generator: bool,
    no_in: bool,
}

#[derive(Clone, Copy)]
struct Mark {
    uses: usize,
    scopes: usize,
}

pub struct Context {
    strict: bool,
    scope: ScopeId,
    in_async: bool,
    in_generator: bool,
    no_in: bool,
}

const fn binary_of(token: &str) -> Option<(u8, Binary)> {
    Some(match token.as_bytes() {
        b"|" => (4, Binary::BitOr),
        b"^" => (5, Binary::BitXor),
        b"&" => (6, Binary::BitAnd),
        b"==" => (7, Binary::Eq),
        b"!=" => (7, Binary::Ne),
        b"===" => (7, Binary::StrictEq),
        b"!==" => (7, Binary::StrictNe),
        b"<" => (8, Binary::Lt),
        b"<=" => (8, Binary::Le),
        b">" => (8, Binary::Gt),
        b">=" => (8, Binary::Ge),
        b"<<" => (9, Binary::Shl),
        b">>" => (9, Binary::Shr),
        b">>>" => (9, Binary::UShr),
        b"+" => (10, Binary::Add),
        b"-" => (10, Binary::Sub),
        b"*" => (11, Binary::Mul),
        b"/" => (11, Binary::Div),
        b"%" => (11, Binary::Rem),
        b"**" => (12, Binary::Exp),
        _ => return None,
    })
}

fn assign_of(token: &str) -> Option<AssignOp> {
    let operator = token.strip_suffix('=')?;
    Some(match operator {
        "" => AssignOp::Plain,
        "&&" => AssignOp::Logical(Logical::And),
        "||" => AssignOp::Logical(Logical::Or),
        "??" => AssignOp::Logical(Logical::Nullish),
        "=" | "!" | "<" | ">" | "==" | "!=" => return None,
        other => AssignOp::Binary(binary_of(other)?.1),
    })
}

pub fn parse(text: &str) -> Result<Script> {
    let mut parser = Parser::new(text)?;
    parser.strict = parser.has_directive();
    let body = parser.statements_until_end()?;
    parser.resolve();
    Ok(Script {
        body,
        scopes: parser.scopes,
        imports: HashMap::new(),
    })
}

impl<'a> Parser<'a> {
    pub fn new(text: &'a str) -> Result<Self> {
        let mut parser = Self {
            lexer: Lexer::new(text),
            token: Token::End,
            start: 0,
            end: 0,
            newline: true,
            scopes: vec![Scope {
                is_function: true,
                ..Scope::default()
            }],
            scope: 0,
            imports: HashMap::new(),
            strict: false,
            depth: 0,
            hoisted: Vec::new(),
            in_async: false,
            in_generator: false,
            no_in: false,
        };
        parser.advance()?;
        Ok(parser)
    }

    pub fn advance(&mut self) -> Result<Token> {
        self.end = self.lexer.at;
        let next = self.lexer.next()?;
        self.start = self.lexer.start;
        self.newline = self.lexer.newline;
        Ok(std::mem::replace(&mut self.token, next))
    }

    pub fn error<T>(&self, message: impl Into<String>) -> Result<T> {
        Err(SyntaxError {
            message: message.into(),
            at: self.start as u32,
        })
    }

    pub fn unexpected<T>(&self) -> Result<T> {
        match &self.token {
            Token::End => self.error("Unexpected end of input"),
            Token::Name(name, _) => self.error(format!("Unexpected identifier '{name}'")),
            Token::Punct(p) => self.error(format!("Unexpected token '{p}'")),
            _ => self.error("Unexpected token"),
        }
    }

    pub fn is(&self, punctuator: &str) -> bool {
        matches!(self.token, Token::Punct(p) if p == punctuator)
    }

    pub fn is_word(&self, word: &str) -> bool {
        matches!(&self.token, Token::Name(n, false) if &**n == word)
    }

    pub fn eat(&mut self, punctuator: &str) -> Result<bool> {
        let found = self.is(punctuator);
        if found {
            self.advance()?;
        }
        Ok(found)
    }

    pub fn eat_word(&mut self, word: &str) -> Result<bool> {
        let found = self.is_word(word);
        if found {
            self.advance()?;
        }
        Ok(found)
    }

    pub fn expect(&mut self, punctuator: &str) -> Result<()> {
        if self.eat(punctuator)? {
            Ok(())
        } else {
            self.unexpected()
        }
    }

    pub fn peek(&self) -> Result<(Token, bool)> {
        let mut ahead = self.lexer.clone();
        let token = ahead.next()?;
        Ok((token, ahead.newline))
    }

    pub fn semicolon(&mut self) -> Result<()> {
        if self.eat(";")? || self.is("}") || self.token == Token::End || self.newline {
            return Ok(());
        }
        self.unexpected()
    }

    fn deeper<T>(&mut self, inner: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.error("The program is nested too deeply");
        }
        let result = inner(self);
        self.depth -= 1;
        result
    }

    pub fn open(&mut self, is_function: bool, is_arrow: bool) -> ScopeId {
        self.scopes.push(Scope {
            parent: Some(self.scope),
            is_function,
            is_arrow,
            ..Scope::default()
        });
        self.scope = self.scopes.len() as ScopeId - 1;
        self.scope
    }

    fn close(&mut self) {
        self.scope = self.scopes[self.scope as usize].parent.unwrap_or(0);
    }

    pub fn declare(&mut self, name: &Name, kind: BindingKind) -> Result<()> {
        let mut at = self.scope as usize;
        if matches!(kind, BindingKind::Var) {
            while !self.scopes[at].is_function {
                at = self.scopes[at].parent.unwrap_or(0) as usize;
            }
        }
        let is_hoisted = self
            .hoisted
            .iter()
            .any(|(place, known, _)| *place == at && known == name);
        if let Some(known) = self.scopes[at].bindings.find(name) {
            if is_lexical(kind) && is_hoisted {
                known.kind = kind;
                self.keep_in_blocks(at, name);
                return Ok(());
            }
            if is_lexical(kind) && known.kind != BindingKind::SelfName || is_lexical(known.kind) {
                return self.error(format!("Identifier '{name}' has already been declared"));
            }
            if kind != BindingKind::Var {
                known.kind = kind;
            }
            return Ok(());
        }
        self.scopes[at].bindings.push(Binding {
            name: name.clone(),
            kind,
            captured: false,
        });
        Ok(())
    }

    fn declare_block_function(&mut self, name: &Name) -> Result<()> {
        let block = self.scope;
        let mut at = block as usize;
        let mut is_taken = false;
        loop {
            let known = self.scopes[at].bindings.find(name);
            is_taken |= known.is_some_and(|b| is_lexical(b.kind) || b.kind == BindingKind::Param);
            if self.scopes[at].is_function {
                break;
            }
            at = self.scopes[at].parent.unwrap_or(0) as usize;
        }
        if is_taken {
            return self.declare(name, BindingKind::Function);
        }
        let is_new = self.scopes[at].bindings.find(name).is_none();
        if is_new
            || self
                .hoisted
                .iter()
                .any(|(place, known, _)| *place == at && known == name)
        {
            self.hoisted.push((at, name.clone(), block));
        }
        self.declare(name, BindingKind::Var)
    }

    fn keep_in_blocks(&mut self, function: usize, name: &Name) {
        let (kept, moved) = std::mem::take(&mut self.hoisted)
            .into_iter()
            .partition(|(place, known, _)| *place != function || known != name);
        self.hoisted = kept;
        let moved: Vec<(usize, Name, ScopeId)> = moved;
        for (_, name, block) in moved {
            let bindings = &mut self.scopes[block as usize].bindings;
            if bindings.find(&name).is_none() {
                bindings.push(Binding {
                    name,
                    kind: BindingKind::Function,
                    captured: false,
                });
            }
        }
    }

    fn mark(&self) -> Mark {
        Mark {
            uses: self.scopes[self.scope as usize].uses.len(),
            scopes: self.scopes.len(),
        }
    }

    pub fn uses(&mut self, name: &Name) {
        self.scopes[self.scope as usize].uses.push(name.clone());
    }

    fn calls_eval(&mut self) {
        self.scopes[self.scope as usize].calls_eval = true;
        self.uses(&ARGUMENTS.into());
    }

    fn capture_what_eval_sees(&mut self) {
        for index in 0..self.scopes.len() {
            let mut at = Some(index).filter(|i| self.scopes[*i].calls_eval);
            while let Some(seen) = at {
                self.scopes[seen].bindings.capture_all();
                at = self.scopes[seen].parent.map(|p| p as usize);
            }
        }
    }

    pub fn resolve(&mut self) {
        for index in 0..self.scopes.len() {
            for name in std::mem::take(&mut self.scopes[index].uses) {
                self.bind(index, &name);
            }
        }
        self.capture_what_eval_sees();
    }

    fn bind(&mut self, from: usize, name: &Name) {
        let mut at = Some(from);
        let mut crossed = false;
        while let Some(index) = at {
            let scope = &mut self.scopes[index];
            if let Some(binding) = scope.bindings.find(name) {
                binding.captured |= crossed;
                return;
            }
            if let Some(object) = scope.object.clone().filter(|_| !name.starts_with('%')) {
                self.bind(from, &object);
            }
            let scope = &mut self.scopes[index];
            let provides = scope.is_function && !scope.is_arrow && scope.parent.is_some();
            if provides && **name == *ARGUMENTS {
                scope.uses_arguments = true;
                scope.bindings.push(Binding {
                    name: name.clone(),
                    kind: BindingKind::Var,
                    captured: crossed,
                });
                return;
            }
            crossed |= scope.is_function;
            at = scope.parent.map(|p| p as usize);
        }
    }

    fn statements_until_end(&mut self) -> Result<Vec<Statement>> {
        let mut out = Vec::new();
        while self.token != Token::End {
            out.push(self.statement()?);
        }
        Ok(out)
    }

    fn block_body(&mut self) -> Result<Vec<Statement>> {
        self.expect("{")?;
        self.statements_until_brace()
    }

    fn statements_until_brace(&mut self) -> Result<Vec<Statement>> {
        let mut out = Vec::new();
        while !self.is("}") {
            out.push(self.statement()?);
        }
        self.advance()?;
        Ok(out)
    }

    fn has_directive(&self) -> bool {
        matches!(&self.token, Token::String(units) if units.iter().copied().eq(STRICT.encode_utf16()))
    }

    fn function_body(&mut self) -> Result<Vec<Statement>> {
        self.expect("{")?;
        self.strict |= self.has_directive();
        self.statements_until_brace()
    }

    fn block(&mut self) -> Result<Statement> {
        let scope = self.open(false, false);
        let body = self.block_body()?;
        self.close();
        Ok(Statement::Block(scope, body))
    }

    pub fn binding_name(&mut self) -> Result<Name> {
        match self.advance()? {
            Token::Name(name, _) if !RESERVED.contains(&&*name) => Ok(name),
            _ => self.unexpected(),
        }
    }

    fn binding_pattern(&mut self, kind: BindingKind) -> Result<Pattern> {
        if self.is("[") || self.is("{") {
            let literal = self.primary()?;
            let pattern = self.pattern_of(literal)?;
            self.declare_pattern(&pattern, kind)?;
            return Ok(pattern);
        }
        let at = self.start as u32;
        let name = self.binding_name()?;
        self.declare(&name, kind)?;
        self.uses(&name);
        Ok(Pattern::Target(Expr::Name(name, at)))
    }

    fn declare_pattern(&mut self, pattern: &Pattern, kind: BindingKind) -> Result<()> {
        match pattern {
            Pattern::Target(Expr::Name(name, _)) => self.declare(name, kind),
            Pattern::Target(_) => self.error("Invalid destructuring target"),
            Pattern::Array(items, rest) => {
                let all = items.iter().flatten().chain(rest.as_deref());
                all.into_iter().try_for_each(|p| self.declare_pattern(p, kind))
            }
            Pattern::Object(items, rest) => {
                let all = items.iter().map(|(_, p)| p).chain(rest.as_deref());
                all.into_iter().try_for_each(|p| self.declare_pattern(p, kind))
            }
            Pattern::Default(inner, _) | Pattern::Rest(inner) => self.declare_pattern(inner, kind),
        }
    }

    fn pattern_of(&self, expr: Expr) -> Result<Pattern> {
        Ok(match expr {
            Expr::Name(..) | Expr::Member(..) | Expr::SuperMember(_) => Pattern::Target(expr),
            Expr::Array(items) => {
                let mut out = Vec::new();
                let mut rest = None;
                let count = items.len();
                for (i, item) in items.into_iter().enumerate() {
                    match item {
                        Some(Expr::Spread(inner)) if i + 1 == count => rest = Some(Box::new(self.pattern_of(*inner)?)),
                        Some(item) => out.push(Some(self.pattern_of(item)?)),
                        None => out.push(None),
                    }
                }
                Pattern::Array(out, rest)
            }
            Expr::Object(items) => {
                let mut out = Vec::new();
                let mut rest = None;
                for item in items {
                    match item {
                        Property::Pair(key, value, Role::Value) => out.push((key, self.pattern_of(value)?)),
                        Property::Shorthand(name, at) => {
                            out.push((Key::Name(name.clone()), Pattern::Target(Expr::Name(name, at))));
                        }
                        Property::Defaulted(name, at, value) => {
                            let target = Pattern::Target(Expr::Name(name.clone(), at));
                            out.push((Key::Name(name), Pattern::Default(Box::new(target), Box::new(value))));
                        }
                        Property::Spread(inner) => rest = Some(Box::new(self.pattern_of(inner)?)),
                        Property::Pair(..) => return self.error("Invalid destructuring pattern"),
                    }
                }
                Pattern::Object(out, rest)
            }
            Expr::Assign(AssignOp::Plain, target, value) => Pattern::Default(target, value),
            _ => return self.error("Invalid assignment target"),
        })
    }

    fn declarations(&mut self, kind: Declaration, in_loop: bool) -> Result<Vec<(Pattern, Option<Expr>)>> {
        let binding = match kind {
            Declaration::Var => BindingKind::Var,
            Declaration::Let => BindingKind::Let,
            Declaration::Const => BindingKind::Const,
        };
        let mut out = Vec::new();
        loop {
            let pattern = self.binding_pattern(binding)?;
            let value = match self.eat("=")? {
                true => {
                    let mut value = self.assignment()?;
                    if let Pattern::Target(Expr::Name(name, _)) = &pattern {
                        name_function(&mut value, name);
                    }
                    Some(value)
                }
                false if !in_loop && (kind == Declaration::Const || !matches!(pattern, Pattern::Target(_))) => {
                    return self.error("Missing initializer in a declaration");
                }
                false => None,
            };
            out.push((pattern, value));
            if !self.eat(",")? {
                return Ok(out);
            }
        }
    }

    fn declaration_word(&self) -> Result<Option<Declaration>> {
        Ok(match &self.token {
            Token::Name(n, false) if &**n == "var" => Some(Declaration::Var),
            Token::Name(n, false) if &**n == "const" => Some(Declaration::Const),
            Token::Name(n, false) if &**n == "let" => match self.peek()?.0 {
                Token::Name(n, _) if &*n != "in" && &*n != "instanceof" => Some(Declaration::Let),
                Token::Punct("[" | "{") => Some(Declaration::Let),
                _ => None,
            },
            _ => None,
        })
    }

    pub fn is_async_function(&self) -> Result<bool> {
        if !self.is_word("async") {
            return Ok(false);
        }
        let (next, newline) = self.peek()?;
        Ok(!newline && matches!(next, Token::Name(n, false) if &*n == "function"))
    }

    pub fn statement(&mut self) -> Result<Statement> {
        self.deeper(Self::statement_inner)
    }

    fn statement_inner(&mut self) -> Result<Statement> {
        if let Some(kind) = self.declaration_word()? {
            self.advance()?;
            let list = self.declarations(kind, false)?;
            self.semicolon()?;
            return Ok(Statement::Declare(kind, list));
        }
        if self.is_async_function()? {
            return self.function_statement();
        }
        let at = self.start as u32;
        match &self.token {
            Token::Punct("{") => return self.block(),
            Token::Punct(";") => {
                self.advance()?;
                return Ok(Statement::Empty);
            }
            Token::Name(name, false) => {
                let name = name.clone();
                if let Some(statement) = self.keyword_statement(&name, at)? {
                    return Ok(statement);
                }
                if !RESERVED.contains(&&*name) && self.peek()?.0 == Token::Punct(":") {
                    self.advance()?;
                    self.advance()?;
                    return Ok(Statement::Labeled(name, Box::new(self.statement()?)));
                }
            }
            _ => {}
        }
        let expr = self.expression()?;
        self.semicolon()?;
        Ok(Statement::Expr(expr, at))
    }

    fn function_statement(&mut self) -> Result<Statement> {
        let function = self.function(true)?;
        match self.scopes[self.scope as usize].is_function {
            true => self.declare(&function.name, BindingKind::Function)?,
            false => self.declare_block_function(&function.name)?,
        }
        self.uses(&function.name);
        Ok(Statement::Function(function))
    }

    fn keyword_statement(&mut self, word: &str, at: u32) -> Result<Option<Statement>> {
        Ok(Some(match word {
            "function" => self.function_statement()?,
            "class" => {
                let class = self.class()?;
                let Some(name) = class.name.clone() else {
                    return self.error("A class declaration needs a name");
                };
                self.declare(&name, BindingKind::Let)?;
                self.uses(&name);
                Statement::Class(class)
            }
            "return" => {
                self.advance()?;
                let bare = self.is(";") || self.is("}") || self.token == Token::End || self.newline;
                let value = if bare { None } else { Some(self.expression()?) };
                self.semicolon()?;
                Statement::Return(value)
            }
            "if" => {
                self.advance()?;
                let test = self.parenthesized()?;
                let then = Box::new(self.statement()?);
                let other = match self.eat_word("else")? {
                    true => Some(Box::new(self.statement()?)),
                    false => None,
                };
                Statement::If(test, then, other)
            }
            "for" => self.for_statement()?,
            "with" => self.with_statement()?,
            "while" => {
                self.advance()?;
                let test = self.parenthesized()?;
                Statement::While(test, Box::new(self.statement()?))
            }
            "do" => {
                self.advance()?;
                let body = Box::new(self.statement()?);
                if !self.eat_word("while")? {
                    return self.unexpected();
                }
                let test = self.parenthesized()?;
                self.eat(";")?;
                Statement::DoWhile(body, test)
            }
            "break" | "continue" => {
                self.advance()?;
                let label = match &self.token {
                    Token::Name(name, false) if !self.newline && !RESERVED.contains(&&**name) => Some(name.clone()),
                    _ => None,
                };
                if label.is_some() {
                    self.advance()?;
                }
                self.semicolon()?;
                if word == "break" {
                    Statement::Break(label)
                } else {
                    Statement::Continue(label)
                }
            }
            "throw" => {
                self.advance()?;
                if self.newline {
                    return self.error("Illegal newline after throw");
                }
                let value = self.expression()?;
                self.semicolon()?;
                Statement::Throw(value, at)
            }
            "try" => self.try_statement()?,
            "switch" => self.switch_statement()?,
            "debugger" => {
                self.advance()?;
                self.semicolon()?;
                Statement::Empty
            }
            "import" if !matches!(self.peek()?.0, Token::Punct("(" | ".")) => {
                return self.error("Cannot use import statement outside a module");
            }
            "export" => return self.error("Cannot use export outside a module"),
            _ => return Ok(None),
        }))
    }

    fn with_statement(&mut self) -> Result<Statement> {
        self.advance()?;
        let object = self.parenthesized()?;
        if self.objects_around() >= MAX_WITH_DEPTH {
            return self.error("Too many nested with statements");
        }
        let scope = self.open(false, false);
        let name: Name = format!("%with{scope}").into();
        self.declare(&name, BindingKind::Const)?;
        self.uses(&name);
        self.scopes[scope as usize].object = Some(name);
        let body = self.statement();
        self.close();
        Ok(Statement::With(scope, object, Box::new(body?)))
    }

    fn objects_around(&self) -> usize {
        std::iter::successors(Some(self.scope), |id| self.scopes[*id as usize].parent)
            .filter(|id| self.scopes[*id as usize].object.is_some())
            .count()
    }

    fn parenthesized(&mut self) -> Result<Expr> {
        self.expect("(")?;
        let expr = self.expression()?;
        self.expect(")")?;
        Ok(expr)
    }

    fn for_statement(&mut self) -> Result<Statement> {
        self.advance()?;
        let is_await = self.eat_word("await")?;
        self.expect("(")?;
        let scope = self.open(false, false);
        let mut start = ForStart::Nothing;
        if !self.is(";") {
            self.no_in = true;
            let kind = self.declaration_word()?;
            start = match kind {
                Some(kind) => {
                    self.advance()?;
                    ForStart::Declare(kind, self.declarations(kind, true)?)
                }
                None => ForStart::Expr(self.expression()?),
            };
            self.no_in = false;
            let is_in = self.is_word("in");
            if is_in || self.is_word("of") {
                self.advance()?;
                let (declaration, target) = match start {
                    ForStart::Declare(kind, mut list) if list.len() == 1 => (Some(kind), list.remove(0).0),
                    ForStart::Expr(expr) => (None, self.pattern_of(expr)?),
                    _ => return self.error("Invalid loop variable"),
                };
                let source = if is_in { self.expression()? } else { self.assignment()? };
                self.expect(")")?;
                let body = self.statement()?;
                self.close();
                let whole = Box::new(Loop {
                    scope,
                    declaration,
                    target,
                    source,
                    body,
                    is_await,
                });
                return Ok(if is_in {
                    Statement::ForIn(whole)
                } else {
                    Statement::ForOf(whole)
                });
            }
        }
        self.expect(";")?;
        let test = if self.is(";") { None } else { Some(self.expression()?) };
        self.expect(";")?;
        let step = if self.is(")") { None } else { Some(self.expression()?) };
        self.expect(")")?;
        let body = Box::new(self.statement()?);
        self.close();
        Ok(Statement::For {
            scope,
            start,
            test,
            step,
            body,
        })
    }

    fn try_statement(&mut self) -> Result<Statement> {
        self.advance()?;
        let block = Box::new(self.block()?);
        let mut catch = None;
        if self.eat_word("catch")? {
            let scope = self.open(false, false);
            let mut pattern = None;
            if self.eat("(")? {
                pattern = Some(self.binding_pattern(BindingKind::Param)?);
                self.expect(")")?;
            }
            let body = self.block()?;
            self.close();
            catch = Some(Box::new((scope, pattern, body)));
        }
        let finally = match self.eat_word("finally")? {
            true => Some(Box::new(self.block()?)),
            false => None,
        };
        if catch.is_none() && finally.is_none() {
            return self.error("Missing catch or finally after try");
        }
        Ok(Statement::Try { block, catch, finally })
    }

    fn switch_statement(&mut self) -> Result<Statement> {
        self.advance()?;
        let subject = self.parenthesized()?;
        self.expect("{")?;
        let scope = self.open(false, false);
        let mut cases = Vec::new();
        while !self.eat("}")? {
            let test = match self.eat_word("default")? {
                true => None,
                false if self.eat_word("case")? => Some(self.expression()?),
                false => return self.unexpected(),
            };
            self.expect(":")?;
            let mut body = Vec::new();
            while !self.is("}") && !self.is_word("case") && !self.is_word("default") {
                body.push(self.statement()?);
            }
            cases.push((test, body));
        }
        self.close();
        Ok(Statement::Switch(subject, scope, cases))
    }

    pub fn enter_function(
        &mut self,
        scope: Option<ScopeId>,
        is_async: bool,
        is_generator: bool,
        is_arrow: bool,
    ) -> Context {
        let before = Context {
            strict: self.strict,
            scope: self.scope,
            in_async: self.in_async,
            in_generator: self.in_generator,
            no_in: self.no_in,
        };
        match scope {
            Some(scope) => self.scope = scope,
            None => {
                self.open(true, is_arrow);
            }
        }
        (self.in_async, self.in_generator, self.no_in) = (is_async, is_generator, false);
        before
    }

    fn leave_function(&mut self, before: &Context) {
        self.scope = before.scope;
        self.strict = before.strict;
        (self.in_async, self.in_generator, self.no_in) = (before.in_async, before.in_generator, before.no_in);
    }

    fn params(&mut self) -> Result<Vec<Pattern>> {
        self.expect("(")?;
        let mut params = Vec::new();
        while !self.eat(")")? {
            let is_rest = self.eat("...")?;
            let mut pattern = self.binding_pattern(BindingKind::Param)?;
            if is_rest {
                pattern = Pattern::Rest(Box::new(pattern));
            } else if self.eat("=")? {
                pattern = Pattern::Default(Box::new(pattern), Box::new(self.assignment()?));
            }
            params.push(pattern);
            if !self.is(")") {
                self.expect(",")?;
            }
        }
        Ok(params)
    }

    pub fn function(&mut self, is_statement: bool) -> Result<Box<Function>> {
        let from = self.start as u32;
        let is_async = self.eat_word("async")?;
        self.advance()?;
        let is_generator = self.eat("*")?;
        let name = match &self.token {
            Token::Name(name, _) => Some(name.clone()),
            _ if is_statement => return self.unexpected(),
            _ => None,
        };
        if name.is_some() {
            self.advance()?;
        }
        let own_name = !is_statement && name.is_some();
        let kind = FunctionKind::Normal;
        let name = name.unwrap_or_else(|| "".into());
        self.function_rest(name, kind, is_async, is_generator, own_name, from)
    }

    fn function_rest(
        &mut self,
        name: Name,
        kind: FunctionKind,
        is_async: bool,
        is_generator: bool,
        own_name: bool,
        from: u32,
    ) -> Result<Box<Function>> {
        let before = self.enter_function(None, is_async, is_generator, false);
        let scope = self.scope;
        if own_name {
            self.declare(&name, BindingKind::SelfName)?;
        }
        let params = self.params()?;
        let body = self.function_body()?;
        self.leave_function(&before);
        Ok(Box::new(Function {
            name,
            kind,
            is_async,
            is_generator,
            params,
            body,
            scope,
            own_name,
            text: (from, self.end as u32),
        }))
    }

    fn arrow(&mut self, mark: Mark, params: Vec<Expr>, is_async: bool, from: u32) -> Result<Expr> {
        let outer = self.scope;
        let mut patterns = Vec::new();
        for param in params {
            patterns.push(match param {
                Expr::Spread(inner) => Pattern::Rest(Box::new(self.pattern_of(*inner)?)),
                other => self.pattern_of(other)?,
            });
        }
        let first_inner = mark.scopes;
        let before = self.enter_function(None, is_async, false, true);
        let scope = self.scope;
        let moved = self.scopes[outer as usize].uses.split_off(mark.uses);
        self.scopes[scope as usize].uses = moved;
        for inner in &mut self.scopes[first_inner..scope as usize] {
            if inner.parent == Some(outer) {
                inner.parent = Some(scope);
            }
        }
        for pattern in &patterns {
            self.declare_pattern(pattern, BindingKind::Param)?;
        }
        self.expect("=>")?;
        let body = match self.is("{") {
            true => self.block_body_for_arrow(&before)?,
            false => {
                self.no_in = before.no_in;
                let value = self.assignment()?;
                self.leave_function(&before);
                vec![Statement::Return(Some(value))]
            }
        };
        Ok(Expr::Function(Box::new(Function {
            name: "".into(),
            kind: FunctionKind::Arrow,
            is_async,
            is_generator: false,
            params: patterns,
            body,
            scope,
            own_name: false,
            text: (from, self.end as u32),
        })))
    }

    fn block_body_for_arrow(&mut self, before: &Context) -> Result<Vec<Statement>> {
        let body = self.function_body()?;
        self.leave_function(before);
        Ok(body)
    }

    pub fn class(&mut self) -> Result<Box<Class>> {
        let from = self.start as u32;
        self.advance()?;
        let name = match &self.token {
            Token::Name(name, _) if &**name != "extends" => Some(name.clone()),
            _ => None,
        };
        if name.is_some() {
            self.advance()?;
        }
        let scope = self.open(false, false);
        if let Some(name) = &name {
            self.declare(name, BindingKind::Const)?;
        }
        let parent = match self.eat_word("extends")? {
            true => Some(Box::new(self.postfix_target()?)),
            false => None,
        };
        self.expect("{")?;
        let was_strict = std::mem::replace(&mut self.strict, true);
        let mut constructor = None;
        let mut members = Vec::new();
        while !self.eat("}")? {
            if self.eat(";")? {
                continue;
            }
            let member = self.class_member(parent.is_some())?;
            let is_constructor = !member.is_static && matches!(&member.key, Key::Name(n) if &**n == "constructor");
            match member.role {
                MemberRole::Function(Role::Method, function) if is_constructor => constructor = Some(function),
                _ => members.push(member),
            }
        }
        self.strict = was_strict;
        self.close();
        Ok(Box::new(Class {
            name,
            scope,
            parent,
            constructor,
            members,
            text: (from, self.end as u32),
        }))
    }

    fn modifier(&mut self, word: &str) -> Result<bool> {
        if !self.is_word(word) {
            return Ok(false);
        }
        let (next, newline) = self.peek()?;
        let is_name = matches!(next, Token::Punct("(" | "=" | ";" | "}" | "," | ":")) || word == "async" && newline;
        if !is_name {
            self.advance()?;
        }
        Ok(!is_name)
    }

    fn class_member(&mut self, is_derived: bool) -> Result<Member> {
        let from = self.start as u32;
        let is_static = self.modifier("static")?;
        if is_static && self.is("{") {
            let before = self.enter_function(None, false, false, false);
            let scope = self.scope;
            let body = self.block_body()?;
            self.leave_function(&before);
            return Ok(Member {
                key: Key::Name("".into()),
                is_static,
                role: MemberRole::Block(Box::new(thunk(scope, body, (from, self.end as u32)))),
            });
        }
        let is_async = self.modifier("async")?;
        let is_generator = self.eat("*")?;
        let role = match (self.modifier("get")?, self.modifier("set")?) {
            (true, _) => Role::Getter,
            (_, true) => Role::Setter,
            _ => Role::Method,
        };
        let key = self.property_key()?;
        if self.is("(") {
            let is_constructor = !is_static && matches!(&key, Key::Name(n) if &**n == "constructor");
            let kind = match (is_constructor, is_derived) {
                (true, true) => FunctionKind::DerivedConstructor,
                (true, false) => FunctionKind::Constructor,
                _ => FunctionKind::Method,
            };
            let name = key_name(&key);
            let function = self.function_rest(name, kind, is_async, is_generator, false, from)?;
            return Ok(Member {
                key,
                is_static,
                role: MemberRole::Function(role, function),
            });
        }
        let value = match self.eat("=")? {
            true => {
                let before = self.enter_function(None, false, false, false);
                let scope = self.scope;
                let mut value = self.assignment()?;
                name_function(&mut value, &key_name(&key));
                self.leave_function(&before);
                let body = vec![Statement::Return(Some(value))];
                Some(Box::new(thunk(scope, body, (from, self.end as u32))))
            }
            false => None,
        };
        self.semicolon()?;
        Ok(Member {
            key,
            is_static,
            role: MemberRole::Field(value),
        })
    }

    fn property_key(&mut self) -> Result<Key> {
        Ok(match self.advance()? {
            Token::Name(name, _) => Key::Name(name),
            Token::Private(name) => Key::Private(format!("\0{name}").into()),
            Token::Number(value) => Key::Number(value),
            Token::String(text) => Key::Name(String::from_utf16_lossy(&text).into()),
            Token::Punct("[") => {
                let before = std::mem::replace(&mut self.no_in, false);
                let key = self.assignment()?;
                self.no_in = before;
                self.expect("]")?;
                Key::Computed(Box::new(key))
            }
            _ => return self.unexpected(),
        })
    }

    fn property(&mut self) -> Result<Property> {
        if self.eat("...")? {
            return Ok(Property::Spread(self.assignment()?));
        }
        let from = self.start as u32;
        let is_async = self.modifier("async")?;
        let is_generator = self.eat("*")?;
        let role = match (self.modifier("get")?, self.modifier("set")?) {
            (true, _) => Role::Getter,
            (_, true) => Role::Setter,
            _ => Role::Method,
        };
        let is_plain_name = matches!(&self.token, Token::Name(..));
        let key = self.property_key()?;
        if self.is("(") {
            let name = key_name(&key);
            let function = self.function_rest(name, FunctionKind::Method, is_async, is_generator, false, from)?;
            return Ok(Property::Pair(key, Expr::Function(function), role));
        }
        if self.eat(":")? {
            let mut value = self.assignment()?;
            name_function(&mut value, &key_name(&key));
            return Ok(Property::Pair(key, value, Role::Value));
        }
        let Key::Name(name) = key else {
            return self.unexpected();
        };
        if !is_plain_name || RESERVED.contains(&&*name) {
            return self.unexpected();
        }
        self.uses(&name);
        if self.eat("=")? {
            return Ok(Property::Defaulted(name, from, self.assignment()?));
        }
        Ok(Property::Shorthand(name, from))
    }

    pub fn expression(&mut self) -> Result<Expr> {
        let first = self.assignment()?;
        if !self.is(",") {
            return Ok(first);
        }
        let mut all = vec![first];
        while self.eat(",")? {
            all.push(self.assignment()?);
        }
        Ok(Expr::Sequence(all))
    }

    pub fn assignment(&mut self) -> Result<Expr> {
        self.deeper(Self::assignment_inner)
    }

    fn yield_expression(&mut self) -> Result<Expr> {
        self.advance()?;
        if self.newline || matches!(self.token, Token::Punct(")" | "]" | "}" | "," | ";" | ":") | Token::End) {
            return Ok(Expr::Yield(None, false));
        }
        let delegates = self.eat("*")?;
        Ok(Expr::Yield(Some(Box::new(self.assignment()?)), delegates))
    }

    fn assignment_inner(&mut self) -> Result<Expr> {
        if self.in_generator && self.is_word("yield") {
            return self.yield_expression();
        }
        let from = self.start as u32;
        let mark = self.mark();
        if self.is_word("async") {
            let (next, newline) = self.peek()?;
            if let Token::Name(name, _) = next
                && !newline
                && &*name != "function"
                && !RESERVED.contains(&&*name)
            {
                self.advance()?;
                let at = self.start as u32;
                self.advance()?;
                self.uses(&name);
                return self.arrow(mark, vec![Expr::Name(name, at)], true, from);
            }
        }
        let left = self.condition()?;
        if self.is("=>") && !self.newline {
            let (params, is_async) = match left {
                Expr::Name(..) => (vec![left], false),
                Expr::Call(callee, arguments, _) if matches!(&*callee, Expr::Name(n, _) if &**n == "async") => {
                    (arguments, true)
                }
                _ => return self.error("Malformed arrow function parameters"),
            };
            return self.arrow(mark, params, is_async, from);
        }
        let Token::Punct(punctuator) = self.token else {
            return Ok(left);
        };
        let Some(operator) = assign_of(punctuator) else {
            return Ok(left);
        };
        let target = self.pattern_of(left)?;
        if operator != AssignOp::Plain && !matches!(target, Pattern::Target(_)) {
            return self.error("Invalid assignment target");
        }
        self.advance()?;
        let mut value = self.assignment()?;
        if let Pattern::Target(Expr::Name(name, _)) = &target {
            name_function(&mut value, name);
        }
        Ok(Expr::Assign(operator, Box::new(target), Box::new(value)))
    }

    fn condition(&mut self) -> Result<Expr> {
        let test = self.binary(0)?;
        if !self.eat("?")? {
            return Ok(test);
        }
        let before = std::mem::replace(&mut self.no_in, false);
        let then = self.assignment()?;
        self.no_in = before;
        self.expect(":")?;
        let other = self.assignment()?;
        Ok(Expr::Condition(Box::new(test), Box::new(then), Box::new(other)))
    }

    fn operator(&self) -> Option<(u8, Option<Binary>, Option<Logical>)> {
        match &self.token {
            Token::Punct("&&") => Some((3, None, Some(Logical::And))),
            Token::Punct("||") => Some((2, None, Some(Logical::Or))),
            Token::Punct("??") => Some((2, None, Some(Logical::Nullish))),
            Token::Punct(p) => binary_of(p).map(|(level, b)| (level, Some(b), None)),
            Token::Name(n, false) if &**n == "in" && !self.no_in => Some((8, Some(Binary::In), None)),
            Token::Name(n, false) if &**n == "instanceof" => Some((8, Some(Binary::InstanceOf), None)),
            _ => None,
        }
    }

    fn binary(&mut self, least: u8) -> Result<Expr> {
        let mut left = match &self.token {
            Token::Private(name) => {
                let name: Name = format!("\0{name}").into();
                self.advance()?;
                if !self.eat_word("in")? {
                    return self.unexpected();
                }
                Expr::PrivateIn(name, Box::new(self.binary(9)?))
            }
            _ => self.unary()?,
        };
        while let Some((level, binary, logical)) = self.operator().filter(|o| o.0 > least) {
            self.advance()?;
            let is_right = binary == Some(Binary::Exp);
            let right = Box::new(self.deeper(|p| p.binary(if is_right { level - 1 } else { level }))?);
            left = match (binary, logical) {
                (Some(operator), _) => Expr::Binary(operator, Box::new(left), right),
                (_, Some(operator)) => Expr::Logical(operator, Box::new(left), right),
                _ => left,
            };
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr> {
        self.deeper(Self::unary_inner)
    }

    fn unary_inner(&mut self) -> Result<Expr> {
        let operator = match &self.token {
            Token::Punct("-") => Some(Unary::Minus),
            Token::Punct("+") => Some(Unary::Plus),
            Token::Punct("!") => Some(Unary::Not),
            Token::Punct("~") => Some(Unary::BitNot),
            Token::Name(n, false) => match &**n {
                "typeof" => Some(Unary::Typeof),
                "void" => Some(Unary::Void),
                "delete" => Some(Unary::Delete),
                _ => None,
            },
            _ => None,
        };
        if let Some(operator) = operator {
            self.advance()?;
            let operand = self.unary()?;
            return Ok(match (operator, operand) {
                (Unary::Minus, Expr::Number(value)) => Expr::Number(-value),
                (operator, operand) => Expr::Unary(operator, Box::new(operand)),
            });
        }
        if self.is("++") || self.is("--") {
            let grows = self.is("++");
            self.advance()?;
            let target = Box::new(self.unary()?);
            self.check_simple(&target)?;
            return Ok(Expr::Update {
                grows,
                prefix: true,
                target,
            });
        }
        if self.in_async && self.is_word("await") {
            self.advance()?;
            return Ok(Expr::Await(Box::new(self.unary()?)));
        }
        let expr = self.postfix_target()?;
        if (self.is("++") || self.is("--")) && !self.newline {
            let grows = self.is("++");
            self.check_simple(&expr)?;
            self.advance()?;
            return Ok(Expr::Update {
                grows,
                prefix: false,
                target: Box::new(expr),
            });
        }
        Ok(expr)
    }

    fn check_simple(&self, target: &Expr) -> Result<()> {
        match target {
            Expr::Name(..) | Expr::Member(..) | Expr::SuperMember(_) => Ok(()),
            _ => self.error("Invalid operand of an update"),
        }
    }

    fn arguments(&mut self) -> Result<Vec<Expr>> {
        let before = std::mem::replace(&mut self.no_in, false);
        self.expect("(")?;
        let mut out = Vec::new();
        while !self.eat(")")? {
            out.push(self.element()?);
            if !self.is(")") {
                self.expect(",")?;
            }
        }
        self.no_in = before;
        Ok(out)
    }

    fn element(&mut self) -> Result<Expr> {
        match self.eat("...")? {
            true => Ok(Expr::Spread(Box::new(self.assignment()?))),
            false => self.assignment(),
        }
    }

    fn member_name(&mut self) -> Result<Key> {
        match self.advance()? {
            Token::Name(name, _) => Ok(Key::Name(name)),
            Token::Private(name) => Ok(Key::Private(format!("\0{name}").into())),
            _ => self.unexpected(),
        }
    }

    fn index(&mut self) -> Result<Key> {
        let before = std::mem::replace(&mut self.no_in, false);
        let key = self.expression()?;
        self.no_in = before;
        self.expect("]")?;
        Ok(match key {
            Expr::String(text) => Key::Name(String::from_utf16_lossy(&text).into()),
            Expr::Number(value) => Key::Number(value),
            other => Key::Computed(Box::new(other)),
        })
    }

    fn template_parts(&mut self) -> Result<(Template, Vec<Expr>)> {
        let mut template = Template {
            cooked: Vec::new(),
            raw: Vec::new(),
        };
        let mut values = Vec::new();
        loop {
            let Token::Template { cooked, raw, last } = self.token.clone() else {
                return self.unexpected();
            };
            template.cooked.push(cooked);
            template.raw.push(raw);
            self.advance()?;
            if last {
                return Ok((template, values));
            }
            let before = std::mem::replace(&mut self.no_in, false);
            values.push(self.expression()?);
            self.no_in = before;
            if !self.is("}") {
                return self.unexpected();
            }
            self.token = self.lexer.template()?;
        }
    }

    fn new_expression(&mut self) -> Result<Expr> {
        let at = self.start as u32;
        self.advance()?;
        if self.eat(".")? {
            return match self.eat_word("target")? {
                true => Ok(Expr::NewTarget),
                false => self.unexpected(),
            };
        }
        let mut callee = match self.is_word("new") {
            true => self.deeper(Self::new_expression)?,
            false => self.primary()?,
        };
        loop {
            let at = self.start as u32;
            if self.eat(".")? {
                callee = Expr::Member(Box::new(callee), Box::new(self.member_name()?), at);
            } else if self.eat("[")? {
                callee = Expr::Member(Box::new(callee), Box::new(self.index()?), at);
            } else {
                break;
            }
        }
        let arguments = if self.is("(") { self.arguments()? } else { Vec::new() };
        Ok(Expr::New(Box::new(callee), arguments, at))
    }

    fn postfix_target(&mut self) -> Result<Expr> {
        let mut expr = match self.is_word("new") {
            true => self.new_expression()?,
            false => self.primary()?,
        };
        let mut is_chain = false;
        loop {
            let at = self.start as u32;
            let Token::Punct(punctuator) = self.token else {
                if matches!(self.token, Token::Template { .. }) {
                    let (template, values) = self.template_parts()?;
                    expr = Expr::Tagged(Box::new(expr), template, values);
                    continue;
                }
                break;
            };
            expr = match punctuator {
                "." => {
                    self.advance()?;
                    Expr::Member(Box::new(expr), Box::new(self.member_name()?), at)
                }
                "[" => {
                    self.advance()?;
                    Expr::Member(Box::new(expr), Box::new(self.index()?), at)
                }
                "(" => {
                    if matches!(&expr, Expr::Name(name, _) if &**name == "eval") {
                        self.calls_eval();
                    }
                    let arguments = self.arguments()?;
                    Expr::Call(Box::new(expr), arguments, at)
                }
                "?." => {
                    is_chain = true;
                    self.advance()?;
                    if self.is("(") {
                        Expr::OptionalCall(Box::new(expr), self.arguments()?, at)
                    } else if self.eat("[")? {
                        Expr::OptionalMember(Box::new(expr), Box::new(self.index()?), at)
                    } else {
                        Expr::OptionalMember(Box::new(expr), Box::new(self.member_name()?), at)
                    }
                }
                _ => break,
            };
        }
        Ok(if is_chain { Expr::Chain(Box::new(expr)) } else { expr })
    }

    fn group(&mut self) -> Result<Expr> {
        let from = self.start as u32;
        let mark = self.mark();
        let before = std::mem::replace(&mut self.no_in, false);
        self.advance()?;
        let mut items = Vec::new();
        let mut only_params = false;
        while !self.is(")") {
            only_params |= self.is("...");
            items.push(self.element()?);
            if self.is(")") {
                break;
            }
            self.expect(",")?;
            only_params |= self.is(")");
        }
        self.advance()?;
        self.no_in = before;
        if self.is("=>") && !self.newline {
            return self.arrow(mark, items, false, from);
        }
        if only_params || items.is_empty() {
            return self.unexpected();
        }
        if items.len() > 1 {
            return Ok(Expr::Sequence(items));
        }
        Ok(match items.remove(0) {
            assigned @ (Expr::Assign(..) | Expr::Object(_) | Expr::Array(_)) => Expr::Sequence(vec![assigned]),
            other => other,
        })
    }

    pub fn primary(&mut self) -> Result<Expr> {
        let at = self.start as u32;
        match &self.token {
            Token::Punct("(") => return self.group(),
            Token::Punct("/" | "/=") => {
                self.token = self.lexer.regex()?;
            }
            Token::Template { .. } => {
                let (template, values) = self.template_parts()?;
                let mut parts = Vec::new();
                for part in template.cooked {
                    match part {
                        Some(part) => parts.push(part),
                        None => return self.error("Invalid escape in a template"),
                    }
                }
                return Ok(Expr::Template(parts, values));
            }
            Token::Name(name, false) => match &**name {
                "function" => return Ok(Expr::Function(self.function(false)?)),
                "class" => return Ok(Expr::Class(self.class()?)),
                "async" if self.is_async_function()? => return Ok(Expr::Function(self.function(false)?)),
                _ => {}
            },
            _ => {}
        }
        Ok(match self.advance()? {
            Token::Number(value) => Expr::Number(value),
            Token::Big(value) => Expr::Big(value),
            Token::String(text) => Expr::String(text),
            Token::Regex(body, flags) => Expr::Regex(body, flags),
            Token::Punct("[") => {
                let before = std::mem::replace(&mut self.no_in, false);
                let mut items = Vec::new();
                while !self.eat("]")? {
                    if self.eat(",")? {
                        items.push(None);
                        continue;
                    }
                    items.push(Some(self.element()?));
                    if !self.is("]") {
                        self.expect(",")?;
                    }
                }
                self.no_in = before;
                Expr::Array(items)
            }
            Token::Punct("{") => {
                let before = std::mem::replace(&mut self.no_in, false);
                let mut items = Vec::new();
                while !self.eat("}")? {
                    items.push(self.property()?);
                    if !self.is("}") {
                        self.expect(",")?;
                    }
                }
                self.no_in = before;
                Expr::Object(items)
            }
            Token::Name(name, escaped) => match &*name {
                "this" => Expr::This(self.strict),
                "null" => Expr::Null,
                "true" => Expr::Bool(true),
                "false" => Expr::Bool(false),
                "super" => self.super_expression()?,
                "import" => self.import_expression(at)?,
                other if RESERVED.contains(&other) && !escaped => {
                    return Err(SyntaxError {
                        message: format!("Unexpected token '{other}'"),
                        at,
                    });
                }
                _ => {
                    self.uses(&name);
                    Expr::Name(name, at)
                }
            },
            _ => {
                return Err(SyntaxError {
                    message: "Unexpected token".into(),
                    at,
                });
            }
        })
    }

    fn super_expression(&mut self) -> Result<Expr> {
        if self.is("(") {
            return Ok(Expr::Super(self.arguments()?));
        }
        let key = match self.eat("[")? {
            true => self.index()?,
            false => {
                self.expect(".")?;
                self.member_name()?
            }
        };
        Ok(Expr::SuperMember(Box::new(key)))
    }
}

fn thunk(scope: ScopeId, body: Vec<Statement>, text: (u32, u32)) -> Function {
    Function {
        name: "".into(),
        kind: FunctionKind::Method,
        is_async: false,
        is_generator: false,
        params: Vec::new(),
        body,
        scope,
        own_name: false,
        text,
    }
}

fn key_name(key: &Key) -> Name {
    match key {
        Key::Name(name) | Key::Private(name) => name.clone(),
        Key::Number(value) => value.to_string().into(),
        Key::Computed(_) => "".into(),
    }
}

pub fn name_function(value: &mut Expr, name: &Name) {
    match value {
        Expr::Function(function) if function.name.is_empty() => function.name = name.clone(),
        Expr::Class(class) if class.name.is_none() && class.text.0 != u32::MAX => class.name = Some(name.clone()),
        _ => {}
    }
}
