use std::collections::HashMap;
use std::rc::Rc;

use super::lexer::{Builtin, Keyword, Token, tokens};
use super::pattern::Pattern;
use super::tree::{
    Arithmetic, Comparison, Condition, Expr, Function, Output, Program, Rule, Sink, Source, Statement, Target, Variable,
};
use super::value::Value;

const DEPTH_AT_MOST: usize = 128;

type Parsed<T> = Result<T, String>;

struct CallSite {
    caller: Option<usize>,
    callee: usize,
    names: Vec<Option<Variable>>,
}

struct Parser {
    tokens: Vec<(Token, usize)>,
    at: usize,
    depth: usize,
    in_output: bool,
    list_at: Option<usize>,
    globals: HashMap<String, usize>,
    global_arrays: Vec<bool>,
    functions: HashMap<String, usize>,
    bodies: Vec<Function>,
    locals: Vec<String>,
    current: Option<usize>,
    calls: Vec<CallSite>,
}

const COMPARISONS: [(&str, Comparison); 6] = [
    ("<", Comparison::Less),
    ("<=", Comparison::AtMost),
    ("==", Comparison::Equal),
    ("!=", Comparison::Different),
    (">=", Comparison::AtLeast),
    (">", Comparison::Greater),
];

const ASSIGNMENTS: [(&str, Option<Arithmetic>); 7] = [
    ("=", None),
    ("+=", Some(Arithmetic::Add)),
    ("-=", Some(Arithmetic::Subtract)),
    ("*=", Some(Arithmetic::Multiply)),
    ("/=", Some(Arithmetic::Divide)),
    ("%=", Some(Arithmetic::Remainder)),
    ("^=", Some(Arithmetic::Power)),
];

fn looked_up<T: Copy>(table: &[(&str, T)], token: &Token) -> Option<T> {
    let Token::Sign(sign) = token else { return None };
    table.iter().find(|(name, _)| name == sign).map(|(_, value)| *value)
}

fn arguments_allowed(builtin: Builtin) -> (usize, usize) {
    match builtin {
        Builtin::Length | Builtin::Srand | Builtin::Fflush => (0, 1),
        Builtin::Rand => (0, 0),
        Builtin::Substr | Builtin::Split | Builtin::Sub | Builtin::Gsub => (2, 3),
        Builtin::Index | Builtin::Match | Builtin::Atan2 => (2, 2),
        Builtin::Sprintf => (1, usize::MAX),
        _ => (1, 1),
    }
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.at].0
    }

    fn peek_after(&self, ahead: usize) -> &Token {
        &self.tokens[(self.at + ahead).min(self.tokens.len() - 1)].0
    }

    fn advance(&mut self) -> Token {
        let token = self.peek().clone();
        self.at = (self.at + 1).min(self.tokens.len() - 1);
        token
    }

    fn error<T>(&self, text: &str) -> Parsed<T> {
        Err(format!("line {}: {text}", self.tokens[self.at].1))
    }

    fn unexpected<T>(&self) -> Parsed<T> {
        let shown = match self.peek() {
            Token::Newline => "end of line".to_string(),
            Token::End => "end of program".to_string(),
            Token::Sign(sign) => format!("'{sign}'"),
            Token::Name(name) | Token::Called(name) => format!("'{name}'"),
            other => format!("{other:?}").to_lowercase(),
        };
        self.error(&format!("syntax error at {shown}"))
    }

    fn is(&self, sign: &str) -> bool {
        matches!(self.peek(), Token::Sign(s) if *s == sign)
    }

    fn is_key(&self, key: Keyword) -> bool {
        *self.peek() == Token::Key(key)
    }

    fn accept(&mut self, sign: &str) -> bool {
        let found = self.is(sign);
        if found {
            self.advance();
        }
        found
    }

    fn accept_key(&mut self, key: Keyword) -> bool {
        let found = self.is_key(key);
        if found {
            self.advance();
        }
        found
    }

    fn expect(&mut self, sign: &str) -> Parsed<()> {
        match self.accept(sign) {
            true => Ok(()),
            false => self.unexpected(),
        }
    }

    fn skip_newlines(&mut self) {
        while *self.peek() == Token::Newline {
            self.advance();
        }
    }

    fn skip_terminators(&mut self) {
        while *self.peek() == Token::Newline || self.is(";") {
            self.advance();
        }
    }

    fn nested<T>(&mut self, parse: impl FnOnce(&mut Self) -> Parsed<T>) -> Parsed<T> {
        if self.depth == DEPTH_AT_MOST {
            return self.error("nested too deeply");
        }
        self.depth += 1;
        let parsed = parse(self);
        self.depth -= 1;
        parsed
    }

    fn global(&mut self, name: &str) -> usize {
        if let Some(&index) = self.globals.get(name) {
            return index;
        }
        let index = self.global_arrays.len();
        self.globals.insert(name.to_string(), index);
        self.global_arrays.push(false);
        index
    }

    fn variable(&mut self, name: &str) -> Parsed<Variable> {
        if let Some(local) = self.locals.iter().position(|l| l == name) {
            return Ok(Variable::Local(local));
        }
        if self.functions.contains_key(name) {
            return self.error(&format!("{name} is a function"));
        }
        Ok(Variable::Global(self.global(name)))
    }

    fn mark_array(&mut self, caller: Option<usize>, variable: Variable) -> bool {
        let known = match (variable, caller) {
            (Variable::Global(i), _) => &mut self.global_arrays[i],
            (Variable::Local(i), Some(function)) => &mut self.bodies[function].arrays[i],
            (Variable::Local(_), None) => return false,
        };
        !std::mem::replace(known, true)
    }

    fn array(&mut self, name: &str) -> Parsed<Variable> {
        let variable = self.variable(name)?;
        self.mark_array(self.current, variable);
        Ok(variable)
    }

    fn function_index(&mut self, name: &str) -> usize {
        if let Some(&index) = self.functions.get(name) {
            return index;
        }
        let index = self.bodies.len();
        self.functions.insert(name.to_string(), index);
        self.bodies.push(Function::default());
        index
    }

    fn program(mut self) -> Parsed<Program> {
        let (mut begin, mut rules, mut end) = (Vec::new(), Vec::new(), Vec::new());
        self.skip_terminators();
        while *self.peek() != Token::End {
            match self.peek() {
                Token::Key(Keyword::Begin) => {
                    self.advance();
                    begin.push(self.block()?);
                }
                Token::Key(Keyword::End) => {
                    self.advance();
                    end.push(self.block()?);
                }
                Token::Key(Keyword::Function) => self.function()?,
                _ => rules.push(self.rule()?),
            }
            self.skip_terminators();
        }
        if let Some((name, _)) = self.functions.iter().find(|(_, i)| self.bodies[**i].body.is_none()) {
            return Err(format!("function {name} is not defined"));
        }
        self.settle_arrays()?;
        let mut globals = vec![String::new(); self.globals.len()];
        for (name, index) in self.globals {
            globals[index] = name;
        }
        Ok(Program {
            begin,
            rules,
            end,
            functions: self.bodies,
            globals,
            global_arrays: self.global_arrays,
        })
    }

    fn settle_arrays(&mut self) -> Parsed<()> {
        let calls = std::mem::take(&mut self.calls);
        if calls
            .iter()
            .any(|call| call.names.len() > self.bodies[call.callee].parameters)
        {
            return Err("a function is called with too many arguments".to_string());
        }
        loop {
            let mut changed = false;
            for call in &calls {
                for (i, name) in call.names.iter().enumerate() {
                    if let (Some(variable), true) = (name, self.bodies[call.callee].arrays[i]) {
                        changed |= self.mark_array(call.caller, *variable);
                    }
                }
            }
            if !changed {
                return Ok(());
            }
        }
    }

    fn function(&mut self) -> Parsed<()> {
        self.advance();
        let (Token::Name(name) | Token::Called(name)) = self.advance() else {
            return self.error("a function needs a name");
        };
        let index = self.function_index(&name);
        if self.bodies[index].body.is_some() {
            return self.error(&format!("function {name} is defined twice"));
        }
        self.expect("(")?;
        while !self.accept(")") {
            self.skip_newlines();
            let Token::Name(parameter) = self.advance() else {
                return self.error("a parameter needs a name");
            };
            self.locals.push(parameter);
            if !self.is(")") {
                self.expect(",")?;
            }
        }
        self.skip_newlines();
        self.bodies[index].parameters = self.locals.len();
        self.bodies[index].arrays = vec![false; self.locals.len()];
        self.current = Some(index);
        let body = self.block()?;
        self.current = None;
        self.locals.clear();
        self.bodies[index].body = Some(body);
        Ok(())
    }

    fn rule(&mut self) -> Parsed<Rule> {
        if self.is("{") {
            return Ok(Rule {
                condition: Condition::Always,
                action: Some(self.block()?),
            });
        }
        let first = self.expr()?;
        let condition = match self.accept(",") {
            true => {
                self.skip_newlines();
                Condition::Between(first, self.expr()?)
            }
            false => Condition::When(first),
        };
        let action = match self.is("{") {
            true => Some(self.block()?),
            false => None,
        };
        Ok(Rule { condition, action })
    }

    fn block(&mut self) -> Parsed<Statement> {
        self.expect("{")?;
        let mut statements = Vec::new();
        self.skip_terminators();
        while !self.accept("}") {
            if *self.peek() == Token::End {
                return self.error("a block is not closed");
            }
            statements.push(self.statement()?);
            self.skip_terminators();
        }
        Ok(Statement::Block(statements))
    }

    fn finish(&mut self) -> Parsed<()> {
        match self.peek() {
            Token::Newline | Token::Sign(";") => {
                self.advance();
                Ok(())
            }
            Token::Sign("}") | Token::End => Ok(()),
            _ => self.unexpected(),
        }
    }

    fn body(&mut self) -> Parsed<Box<Statement>> {
        self.skip_newlines();
        if self.accept(";") {
            return Ok(Box::new(Statement::Block(Vec::new())));
        }
        self.statement().map(Box::new)
    }

    fn statement(&mut self) -> Parsed<Statement> {
        self.nested(Self::one_statement)
    }

    fn one_statement(&mut self) -> Parsed<Statement> {
        if self.is("{") {
            return self.block();
        }
        let Token::Key(key) = *self.peek() else {
            return self.ended(Self::simple);
        };
        match key {
            Keyword::If => self.condition(),
            Keyword::While => {
                self.advance();
                let condition = self.parenthesised()?;
                Ok(Statement::While(condition, self.body()?))
            }
            Keyword::Do => {
                self.advance();
                let body = self.body()?;
                self.skip_terminators();
                if !self.accept_key(Keyword::While) {
                    return self.unexpected();
                }
                let condition = self.parenthesised()?;
                self.finish()?;
                Ok(Statement::Until(body, condition))
            }
            Keyword::For => self.iteration(),
            _ => self.ended(Self::simple),
        }
    }

    fn ended(&mut self, parse: impl FnOnce(&mut Self) -> Parsed<Statement>) -> Parsed<Statement> {
        let statement = parse(self)?;
        self.finish()?;
        Ok(statement)
    }

    fn parenthesised(&mut self) -> Parsed<Expr> {
        self.expect("(")?;
        let inner = self.expr()?;
        self.expect(")")?;
        Ok(inner)
    }

    fn condition(&mut self) -> Parsed<Statement> {
        self.advance();
        let condition = self.parenthesised()?;
        let then = self.body()?;
        let after = self.at;
        self.skip_terminators();
        if self.accept_key(Keyword::Else) {
            return Ok(Statement::If(condition, then, Some(self.body()?)));
        }
        self.at = after;
        Ok(Statement::If(condition, then, None))
    }

    fn iteration(&mut self) -> Parsed<Statement> {
        self.advance();
        self.expect("(")?;
        if let (Token::Name(name), Token::Key(Keyword::In), Token::Name(array), Token::Sign(")")) = (
            self.peek().clone(),
            self.peek_after(1),
            self.peek_after(2).clone(),
            self.peek_after(3),
        ) {
            self.at += 4;
            let (name, array) = (self.variable(&name)?, self.array(&array)?);
            return Ok(Statement::Each(name, array, self.body()?));
        }
        let start = match self.is(";") {
            true => None,
            false => Some(Box::new(self.simple()?)),
        };
        self.expect(";")?;
        self.skip_newlines();
        let condition = match self.is(";") {
            true => None,
            false => Some(self.expr()?),
        };
        self.expect(";")?;
        self.skip_newlines();
        let step = match self.is(")") {
            true => None,
            false => Some(Box::new(self.simple()?)),
        };
        self.expect(")")?;
        Ok(Statement::For {
            start,
            condition,
            step,
            body: self.body()?,
        })
    }

    fn optional_expr(&mut self) -> Parsed<Option<Expr>> {
        match self.peek() {
            Token::Newline | Token::End | Token::Sign(";" | "}") => Ok(None),
            _ => self.expr().map(Some),
        }
    }

    fn simple(&mut self) -> Parsed<Statement> {
        let Token::Key(key) = *self.peek() else {
            return self.expr().map(Statement::Expr);
        };
        if key == Keyword::Getline {
            return self.expr().map(Statement::Expr);
        }
        self.advance();
        match key {
            Keyword::Print => self.output().map(Statement::Print),
            Keyword::Printf => match self.output()? {
                output if output.values.is_empty() => self.error("printf needs a format"),
                output => Ok(Statement::Printf(output)),
            },
            Keyword::Break => Ok(Statement::Break),
            Keyword::Continue => Ok(Statement::Continue),
            Keyword::Next => Ok(Statement::Next),
            Keyword::NextFile => Ok(Statement::NextFile),
            Keyword::Exit => self.optional_expr().map(Statement::Exit),
            Keyword::Return if self.current.is_some() => self.optional_expr().map(Statement::Return),
            Keyword::Return => self.error("return outside a function"),
            Keyword::Delete => self.deletion(),
            _ => {
                self.at -= 1;
                self.unexpected()
            }
        }
    }

    fn deletion(&mut self) -> Parsed<Statement> {
        let Token::Name(name) = self.advance() else {
            return self.error("delete needs an array");
        };
        let array = self.array(&name)?;
        let index = match self.accept("[") {
            true => Some(self.list("]")?),
            false => None,
        };
        Ok(Statement::Delete(array, index))
    }

    fn output(&mut self) -> Parsed<Output> {
        let outer = std::mem::replace(&mut self.in_output, true);
        self.list_at = self.is("(").then_some(self.at);
        let mut values = Vec::new();
        while !matches!(
            self.peek(),
            Token::Newline | Token::End | Token::Sign(";" | "}" | ">" | ">>" | "|")
        ) {
            values.push(self.expr()?);
            if !self.accept(",") {
                break;
            }
            self.skip_newlines();
        }
        if let [Expr::List(_)] = values.as_slice()
            && let Some(Expr::List(inner)) = values.pop()
        {
            values = inner;
        }
        let sink = match self.peek() {
            Token::Sign(">") => Some(Sink::File),
            Token::Sign(">>") => Some(Sink::Append),
            Token::Sign("|") => Some(Sink::Command),
            _ => None,
        };
        let sink = match sink {
            Some(kind) => {
                self.advance();
                Some((kind, self.joined()?))
            }
            None => None,
        };
        self.in_output = outer;
        Ok(Output { values, sink })
    }

    fn list(&mut self, end: &str) -> Parsed<Vec<Expr>> {
        let in_output = std::mem::replace(&mut self.in_output, false);
        let mut values = Vec::new();
        self.skip_newlines();
        while !self.accept(end) {
            values.push(self.expr()?);
            self.skip_newlines();
            if !self.is(end) {
                self.expect(",")?;
                self.skip_newlines();
            }
        }
        self.in_output = in_output;
        Ok(values)
    }

    fn expr(&mut self) -> Parsed<Expr> {
        self.nested(Self::chosen)
    }

    fn chosen(&mut self) -> Parsed<Expr> {
        let first = self.either()?;
        if let Some(operation) = looked_up(&ASSIGNMENTS, self.peek()) {
            let Expr::Read(target) = first else {
                return self.error("assignment to something that is not a variable");
            };
            self.advance();
            self.skip_newlines();
            return Ok(Expr::Assign(target, operation, Box::new(self.expr()?)));
        }
        if !self.accept("?") {
            return Ok(first);
        }
        self.skip_newlines();
        let yes = self.expr()?;
        self.skip_newlines();
        self.expect(":")?;
        self.skip_newlines();
        Ok(Expr::Choose(Box::new(first), Box::new(yes), Box::new(self.expr()?)))
    }

    fn either(&mut self) -> Parsed<Expr> {
        let mut left = self.both()?;
        while self.accept("||") {
            self.skip_newlines();
            left = Expr::Or(Box::new(left), Box::new(self.both()?));
        }
        Ok(left)
    }

    fn both(&mut self) -> Parsed<Expr> {
        let mut left = self.membership()?;
        while self.accept("&&") {
            self.skip_newlines();
            left = Expr::And(Box::new(left), Box::new(self.membership()?));
        }
        Ok(left)
    }

    fn membership(&mut self) -> Parsed<Expr> {
        let mut left = self.matching()?;
        while self.accept_key(Keyword::In) {
            left = Expr::Contains(vec![left], self.array_name()?);
        }
        Ok(left)
    }

    fn array_name(&mut self) -> Parsed<Variable> {
        match self.advance() {
            Token::Name(name) => self.array(&name),
            _ => self.error("an array name is expected after in"),
        }
    }

    fn matching(&mut self) -> Parsed<Expr> {
        let mut left = self.comparison()?;
        while self.is("~") || self.is("!~") {
            let negated = self.advance() == Token::Sign("!~");
            left = Expr::Matches {
                text: Box::new(left),
                pattern: Box::new(self.comparison()?),
                negated,
            };
        }
        Ok(left)
    }

    fn comparison(&mut self) -> Parsed<Expr> {
        let left = self.piped()?;
        if self.in_output && self.is(">") {
            return Ok(left);
        }
        let Some(comparison) = looked_up(&COMPARISONS, self.peek()) else {
            return Ok(left);
        };
        self.advance();
        Ok(Expr::Compare(comparison, Box::new(left), Box::new(self.piped()?)))
    }

    fn piped(&mut self) -> Parsed<Expr> {
        let mut left = self.joined()?;
        while self.is("|") && *self.peek_after(1) == Token::Key(Keyword::Getline) {
            self.at += 2;
            let target = self.optional_target()?;
            left = Expr::Getline(Source::Command(Box::new(left)), target);
        }
        Ok(left)
    }

    fn starts_operand(&self) -> bool {
        matches!(
            self.peek(),
            Token::Number(_)
                | Token::Text(_)
                | Token::Pattern(_)
                | Token::Name(_)
                | Token::Called(_)
                | Token::Builtin(_)
                | Token::Sign("$" | "!" | "(" | "-" | "+" | "++" | "--")
        )
    }

    fn joined(&mut self) -> Parsed<Expr> {
        let first = self.sum()?;
        if !self.starts_operand() {
            return Ok(first);
        }
        let mut parts = vec![first];
        while self.starts_operand() {
            parts.push(self.sum()?);
        }
        Ok(Expr::Join(parts))
    }

    fn sum(&mut self) -> Parsed<Expr> {
        let mut left = self.product()?;
        loop {
            let operation = match self.peek() {
                Token::Sign("+") => Arithmetic::Add,
                Token::Sign("-") => Arithmetic::Subtract,
                _ => return Ok(left),
            };
            self.advance();
            left = Expr::Arithmetic(operation, Box::new(left), Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> Parsed<Expr> {
        let mut left = self.signed()?;
        loop {
            let operation = match self.peek() {
                Token::Sign("*") => Arithmetic::Multiply,
                Token::Sign("/") => Arithmetic::Divide,
                Token::Sign("%") => Arithmetic::Remainder,
                _ => return Ok(left),
            };
            self.advance();
            left = Expr::Arithmetic(operation, Box::new(left), Box::new(self.signed()?));
        }
    }

    fn signed(&mut self) -> Parsed<Expr> {
        let wrap = match self.peek() {
            Token::Sign("!") => Expr::Not,
            Token::Sign("-") => Expr::Negate,
            Token::Sign("+") => Expr::Plus,
            _ => return self.power(),
        };
        self.advance();
        self.nested(Self::signed).map(|inner| wrap(Box::new(inner)))
    }

    fn power(&mut self) -> Parsed<Expr> {
        let base = self.stepped()?;
        if !self.accept("^") {
            return Ok(base);
        }
        let exponent = self.nested(Self::signed)?;
        Ok(Expr::Arithmetic(Arithmetic::Power, Box::new(base), Box::new(exponent)))
    }

    fn step_sign(&self) -> Option<f64> {
        match self.peek() {
            Token::Sign("++") => Some(1.0),
            Token::Sign("--") => Some(-1.0),
            _ => None,
        }
    }

    fn stepped(&mut self) -> Parsed<Expr> {
        if let Some(by) = self.step_sign() {
            self.advance();
            return match self.nested(Self::operand)? {
                Expr::Read(target) => Ok(Expr::Step {
                    target,
                    by,
                    before: true,
                }),
                _ => self.error("++ and -- need a variable"),
            };
        }
        let operand = self.operand()?;
        match (operand, self.step_sign()) {
            (Expr::Read(target), Some(by)) => {
                self.advance();
                Ok(Expr::Step {
                    target,
                    by,
                    before: false,
                })
            }
            (other, _) => Ok(other),
        }
    }

    fn optional_target(&mut self) -> Parsed<Option<Target>> {
        match self.peek() {
            Token::Name(_) | Token::Sign("$") => match self.operand()? {
                Expr::Read(target) => Ok(Some(target)),
                _ => self.error("getline needs a variable"),
            },
            _ => Ok(None),
        }
    }

    fn grouped(&mut self) -> Parsed<Expr> {
        let opened = self.at;
        self.advance();
        let mut values = self.list(")")?;
        if self.is_key(Keyword::In) && values.len() > 1 {
            self.advance();
            return Ok(Expr::Contains(values, self.array_name()?));
        }
        let ends_output = matches!(
            self.peek(),
            Token::Newline | Token::End | Token::Sign(";" | "}" | ">" | ">>" | "|")
        );
        match (values.len(), self.list_at == Some(opened) && ends_output) {
            (1, _) => match values.remove(0) {
                read @ Expr::Read(_) if self.step_sign().is_none() => Ok(Expr::Join(vec![read])),
                other => Ok(other),
            },
            (2.., true) => Ok(Expr::List(values)),
            _ => self.unexpected(),
        }
    }

    fn operand(&mut self) -> Parsed<Expr> {
        match self.peek().clone() {
            Token::Number(n) => {
                self.advance();
                Ok(Expr::Constant(Value::Number(n)))
            }
            Token::Text(text) => {
                self.advance();
                Ok(Expr::Constant(Value::Text(text)))
            }
            Token::Pattern(source) => {
                self.advance();
                Pattern::new(&source).map(|p| Expr::Pattern(Rc::new(p)))
            }
            Token::Sign("$") => {
                self.advance();
                let index = match self.peek() {
                    Token::Sign("-" | "+" | "!") => self.nested(Self::signed)?,
                    Token::Sign("++" | "--") => self.nested(Self::stepped)?,
                    _ => self.nested(Self::operand)?,
                };
                Ok(Expr::Read(Target::Field(Box::new(index))))
            }
            Token::Sign("(") => self.nested(Self::grouped),
            Token::Name(name) => {
                self.advance();
                if self.accept("[") {
                    let array = self.array(&name)?;
                    return match self.list("]")? {
                        index if index.is_empty() => self.error("an array needs an index"),
                        index => Ok(Expr::Read(Target::Element(array, index))),
                    };
                }
                self.variable(&name).map(|v| Expr::Read(Target::Variable(v)))
            }
            Token::Called(name) => self.call(&name),
            Token::Builtin(builtin) => self.builtin(builtin),
            Token::Key(Keyword::Getline) => {
                self.advance();
                let target = self.optional_target()?;
                let source = match self.accept("<") {
                    true => Source::File(Box::new(self.stepped()?)),
                    false => Source::Main,
                };
                Ok(Expr::Getline(source, target))
            }
            _ => self.unexpected(),
        }
    }

    fn call(&mut self, name: &str) -> Parsed<Expr> {
        self.at += 2;
        if self.locals.iter().any(|l| l == name) || self.globals.contains_key(name) {
            return self.error(&format!("{name} is not a function"));
        }
        let callee = self.function_index(name);
        let arguments = self.list(")")?;
        let names = arguments
            .iter()
            .map(|argument| match argument {
                Expr::Read(Target::Variable(variable)) => Some(*variable),
                _ => None,
            })
            .collect();
        self.calls.push(CallSite {
            caller: self.current,
            callee,
            names,
        });
        Ok(Expr::Call(callee, arguments))
    }

    fn builtin(&mut self, builtin: Builtin) -> Parsed<Expr> {
        self.advance();
        let arguments = match self.accept("(") {
            true => self.list(")")?,
            false if builtin == Builtin::Length => Vec::new(),
            false => return self.unexpected(),
        };
        let (least, most) = arguments_allowed(builtin);
        if arguments.len() < least || arguments.len() > most {
            return self.error("wrong number of arguments for a built-in function");
        }
        if builtin == Builtin::Split {
            let Expr::Read(Target::Variable(array)) = &arguments[1] else {
                return self.error("split needs an array");
            };
            self.mark_array(self.current, *array);
        }
        if matches!(builtin, Builtin::Sub | Builtin::Gsub) && !matches!(arguments.get(2), None | Some(Expr::Read(_))) {
            return self.error("sub and gsub need a variable to change");
        }
        Ok(Expr::Builtin(builtin, arguments))
    }
}

pub fn parse(source: &[u8], reserved: &[&str]) -> Parsed<Program> {
    let mut parser = Parser {
        tokens: tokens(source)?,
        at: 0,
        depth: 0,
        in_output: false,
        list_at: None,
        globals: HashMap::new(),
        global_arrays: Vec::new(),
        functions: HashMap::new(),
        bodies: Vec::new(),
        locals: Vec::new(),
        current: None,
        calls: Vec::new(),
    };
    for name in reserved {
        parser.global(name);
    }
    parser.program()
}
