use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::format::{DEFAULT_CONVERSION, format_values, number_text};
use super::lexer::{Builtin, unescape};
use super::pattern::{Pattern, Patterns};
use super::record::{Record, split};
use super::streams::{Reader, Separator, Streams, path_of};
use super::tree::{
    Arithmetic, Comparison, Condition, Expr, Output, Program, Rule, Source, Statement, Target, Variable,
};
use super::value::{Text, Value, byte_offset, character_count, input, looks_numeric, text, truth};

const CALLS_AT_MOST: usize = 400;
const FIELDS_AT_MOST: usize = 1 << 20;

pub const RESERVED: [&str; 16] = [
    "NF", "NR", "FNR", "FS", "OFS", "ORS", "RS", "FILENAME", "SUBSEP", "RSTART", "RLENGTH", "CONVFMT", "OFMT", "ARGC",
    "ARGV", "ENVIRON",
];
const NF: usize = 0;
const NR: usize = 1;
const FNR: usize = 2;
const FS: usize = 3;
const OFS: usize = 4;
const ORS: usize = 5;
const RS: usize = 6;
const FILENAME: usize = 7;
const SUBSEP: usize = 8;
const RSTART: usize = 9;
const RLENGTH: usize = 10;
const CONVFMT: usize = 11;
const OFMT: usize = 12;
const ARGC: usize = 13;
const ARGV: usize = 14;
const ENVIRON: usize = 15;

type Array = Rc<RefCell<HashMap<Text, Value>>>;

#[derive(Clone)]
enum Cell {
    Value(Value),
    Array(Array),
}

impl Cell {
    fn fresh(array: bool) -> Self {
        match array {
            true => Self::Array(Array::default()),
            false => Self::Value(Value::Unset),
        }
    }
}

pub enum Stop {
    Next,
    NextFile,
    Exit,
    Quiet,
    Failed(String),
}

impl From<String> for Stop {
    fn from(text: String) -> Self {
        Self::Failed(text)
    }
}

type Run<T> = Result<T, Stop>;

enum Flow {
    Onward,
    Break,
    Continue,
    Return(Value),
}

struct Random {
    seed: f64,
    state: u64,
}

impl Random {
    fn new(seed: f64) -> Self {
        let state = seed.to_bits().wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x6a09_e667_f3bc_c909;
        Self {
            seed,
            state: state.max(1),
        }
    }

    fn next(&mut self) -> f64 {
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        let bits = self.state.wrapping_mul(0x2545_f491_4f6c_dd1d);
        (bits >> 11) as f64 / (1u64 << 53) as f64
    }
}

pub struct Machine<'p> {
    program: &'p Program,
    globals: Vec<Cell>,
    frames: Vec<Vec<Cell>>,
    record: Record,
    patterns: Patterns,
    streams: Streams,
    main: Option<Reader>,
    next_operand: usize,
    read_operand: bool,
    random: Random,
    within: Vec<bool>,
    status: i32,
}

fn io_failure(what: &str, e: &std::io::Error) -> Stop {
    match e.kind() {
        std::io::ErrorKind::BrokenPipe => Stop::Quiet,
        _ => Stop::Failed(format!("{what}: {}", crate::util::describe(e))),
    }
}

fn arithmetic(operation: Arithmetic, a: f64, b: f64) -> Run<f64> {
    if b == 0.0 && matches!(operation, Arithmetic::Divide | Arithmetic::Remainder) {
        return Err(Stop::Failed("division by zero".to_string()));
    }
    Ok(match operation {
        Arithmetic::Add => a + b,
        Arithmetic::Subtract => a - b,
        Arithmetic::Multiply => a * b,
        Arithmetic::Divide => a / b,
        Arithmetic::Remainder => a % b,
        Arithmetic::Power => a.powf(b),
    })
}

fn holds(comparison: Comparison, order: Option<Ordering>) -> bool {
    match comparison {
        Comparison::Less => order == Some(Ordering::Less),
        Comparison::AtMost => matches!(order, Some(Ordering::Less | Ordering::Equal)),
        Comparison::Equal => order == Some(Ordering::Equal),
        Comparison::Different => order != Some(Ordering::Equal),
        Comparison::AtLeast => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
        Comparison::Greater => order == Some(Ordering::Greater),
    }
}

fn substring(text: &[u8], from: f64, count: f64) -> &[u8] {
    let first = from.round_ties_even();
    let last = first + count.round_ties_even();
    let total = character_count(text) as f64;
    let (first, last) = (first.max(1.0), last.min(total + 1.0));
    if first.is_nan() || last.is_nan() || last <= first {
        return b"";
    }
    let start = byte_offset(text, first as usize - 1);
    &text[start..byte_offset(text, last as usize - 1)]
}

fn index_of(text: &[u8], sought: &[u8]) -> usize {
    if sought.is_empty() {
        return 0;
    }
    let found = text.windows(sought.len()).position(|w| w == sought);
    found.map_or(0, |at| character_count(&text[..at]) + 1)
}

fn append_replacement(out: &mut Vec<u8>, replacement: &[u8], matched: &[u8]) {
    let mut at = 0;
    while let Some(&byte) = replacement.get(at) {
        at += 1;
        match (byte, replacement.get(at)) {
            (b'\\', Some(&next @ (b'&' | b'\\'))) => {
                out.push(next);
                at += 1;
            }
            (b'&', _) => out.extend_from_slice(matched),
            _ => out.push(byte),
        }
    }
}

fn substituted(text: &[u8], pattern: &Pattern, replacement: &[u8], all: bool) -> Option<(Vec<u8>, usize)> {
    let mut out = Vec::with_capacity(text.len());
    let (mut at, mut count) = (0, 0);
    let mut last_end = None;
    while let Some(found) = pattern.find(&text[at..], at > 0) {
        let (start, end) = (at + found.start, at + found.end);
        out.extend_from_slice(&text[at..start]);
        if start < end || last_end != Some(start) {
            append_replacement(&mut out, replacement, &text[start..end]);
            count += 1;
            last_end = Some(end);
        }
        at = end;
        if start == end {
            let Some(&byte) = text.get(at) else { break };
            out.push(byte);
            at += 1;
        }
        if !all {
            break;
        }
    }
    out.extend_from_slice(&text[at..]);
    (count > 0).then_some((out, count))
}

fn by_key(a: &Text, b: &Text) -> Ordering {
    match (looks_numeric(a), looks_numeric(b)) {
        (Some(x), Some(y)) => x.total_cmp(&y).then_with(|| a.cmp(b)),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.cmp(b),
    }
}

impl<'p> Machine<'p> {
    pub fn new(program: &'p Program, operands: &[String]) -> Self {
        let globals = program.global_arrays.iter().map(|&array| Cell::fresh(array)).collect();
        let mut machine = Self {
            program,
            globals,
            frames: Vec::new(),
            record: Record::default(),
            patterns: Patterns::default(),
            streams: Streams::new(),
            main: None,
            next_operand: 1,
            read_operand: false,
            random: Random::new(0.0),
            within: vec![false; program.rules.len()],
            status: 0,
        };
        let texts: [(usize, &[u8]); 7] = [
            (FS, b" "),
            (OFS, b" "),
            (ORS, b"\n"),
            (RS, b"\n"),
            (SUBSEP, b"\x1c"),
            (CONVFMT, DEFAULT_CONVERSION),
            (OFMT, DEFAULT_CONVERSION),
        ];
        for (index, value) in texts {
            machine.globals[index] = Cell::Value(text(value));
        }
        machine.set_number(ARGC, operands.len() + 1);
        let arguments = std::iter::once("awk").chain(operands.iter().map(String::as_str));
        let arguments = arguments
            .enumerate()
            .map(|(i, argument)| (Rc::from(i.to_string().into_bytes()), input(argument.as_bytes())));
        machine.globals[ARGV] = Cell::Array(Rc::new(RefCell::new(arguments.collect())));
        let environment = std::env::vars_os().filter_map(|(name, value)| {
            let (name, value) = (name.into_string().ok()?, value.into_string().ok()?);
            Some((Rc::from(name.into_bytes()), input(value.as_bytes())))
        });
        machine.globals[ENVIRON] = Cell::Array(Rc::new(RefCell::new(environment.collect())));
        machine
    }

    pub fn assign_operand(&mut self, operand: &str) -> bool {
        let Some((name, value)) = operand.split_once('=') else {
            return false;
        };
        let starts = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
        if !starts || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return false;
        }
        if let Some(index) = self.program.globals.iter().position(|global| global == name)
            && matches!(self.globals[index], Cell::Value(_))
        {
            self.globals[index] = Cell::Value(input(&unescape(value.as_bytes())));
        }
        true
    }

    fn set_number(&mut self, index: usize, value: usize) {
        self.globals[index] = Cell::Value(Value::Number(value as f64));
    }

    fn global(&self, index: usize) -> Value {
        match &self.globals[index] {
            Cell::Value(value) => value.clone(),
            Cell::Array(_) => Value::Unset,
        }
    }

    fn global_text(&self, index: usize) -> Text {
        self.global(index).text(DEFAULT_CONVERSION)
    }

    fn text(&self, value: &Value) -> Text {
        match value {
            Value::Number(n) => Rc::from(number_text(*n, &self.global_text(CONVFMT))),
            other => other.text(DEFAULT_CONVERSION),
        }
    }

    fn cell(&mut self, variable: Variable) -> &mut Cell {
        match (variable, self.frames.last_mut()) {
            (Variable::Local(index), Some(frame)) => &mut frame[index],
            (Variable::Local(index) | Variable::Global(index), _) => &mut self.globals[index],
        }
    }

    fn array(&mut self, variable: Variable) -> Run<Array> {
        match self.cell(variable) {
            Cell::Array(array) => Ok(array.clone()),
            Cell::Value(_) => Err(Stop::Failed("a scalar is used as an array".to_string())),
        }
    }

    fn read_variable(&mut self, variable: Variable) -> Run<Value> {
        if variable == Variable::Global(NF) {
            return Ok(Value::Number(self.record.count(&mut self.patterns)? as f64));
        }
        match self.cell(variable) {
            Cell::Value(value) => Ok(value.clone()),
            Cell::Array(_) => Err(Stop::Failed("an array is used as a scalar".to_string())),
        }
    }

    fn write_variable(&mut self, variable: Variable, value: Value) -> Run<()> {
        if variable == Variable::Global(NF) {
            let count = self.field_index(&value)?;
            return Ok(self.record.set_count(count, &mut self.patterns)?);
        }
        match self.cell(variable) {
            Cell::Value(held) => *held = value,
            Cell::Array(_) => return Err(Stop::Failed("an array is assigned a value".to_string())),
        }
        Ok(())
    }

    fn field_index(&self, value: &Value) -> Run<usize> {
        let index = value.number();
        match index >= 0.0 && index <= FIELDS_AT_MOST as f64 {
            true => Ok(index as usize),
            false => Err(Stop::Failed(format!("field {index} is out of range"))),
        }
    }

    fn set_record(&mut self, whole: Value) {
        let paragraph = self.global_text(RS).is_empty();
        let separator = self.global_text(FS);
        self.record.set(whole, separator, paragraph);
    }

    fn whole(&mut self) -> Value {
        let (separator, conversion) = (self.global_text(OFS), self.global_text(CONVFMT));
        self.record.whole(&separator, &conversion)
    }

    fn key(&mut self, index: &[Expr]) -> Run<Text> {
        if let [one] = index {
            let value = self.eval(one)?;
            return Ok(self.text(&value));
        }
        let mut parts = Vec::with_capacity(index.len());
        for part in index {
            let value = self.eval(part)?;
            parts.push(self.text(&value));
        }
        Ok(Rc::from(parts.join(&self.global_text(SUBSEP)[..])))
    }

    fn read(&mut self, target: &Target) -> Run<Value> {
        match target {
            Target::Variable(variable) => self.read_variable(*variable),
            Target::Field(index) => {
                let index = self.eval(index)?;
                match self.field_index(&index)? {
                    0 => Ok(self.whole()),
                    index => Ok(self.record.field(index, &mut self.patterns)?),
                }
            }
            Target::Element(array, index) => {
                let key = self.key(index)?;
                let array = self.array(*array)?;
                Ok(array.borrow_mut().entry(key).or_default().clone())
            }
        }
    }

    fn write(&mut self, target: &Target, value: Value) -> Run<()> {
        match target {
            Target::Variable(variable) => self.write_variable(*variable, value),
            Target::Field(index) => {
                let index = self.eval(index)?;
                match self.field_index(&index)? {
                    0 => self.set_record(value),
                    index => self.record.set_field(index, value, &mut self.patterns)?,
                }
                Ok(())
            }
            Target::Element(array, index) => {
                let key = self.key(index)?;
                self.array(*array)?.borrow_mut().insert(key, value);
                Ok(())
            }
        }
    }

    fn eval_text(&mut self, expr: &Expr) -> Run<Text> {
        let value = self.eval(expr)?;
        Ok(self.text(&value))
    }

    fn eval_number(&mut self, expr: &Expr) -> Run<f64> {
        self.eval(expr).map(|value| value.number())
    }

    fn eval_true(&mut self, expr: &Expr) -> Run<bool> {
        self.eval(expr).map(|value| value.is_true())
    }

    fn pattern(&mut self, expr: &Expr) -> Run<Rc<Pattern>> {
        if let Expr::Pattern(pattern) = expr {
            return Ok(pattern.clone());
        }
        let source = self.eval_text(expr)?;
        Ok(self.patterns.get(&source)?)
    }

    fn eval(&mut self, expr: &Expr) -> Run<Value> {
        Ok(match expr {
            Expr::Constant(value) => value.clone(),
            Expr::Pattern(pattern) => {
                let whole = self.whole();
                truth(pattern.is_match(&self.text(&whole)))
            }
            Expr::Read(target) => self.read(target)?,
            Expr::Assign(target, None, value) => {
                let value = self.eval(value)?;
                self.write(target, value.clone())?;
                value
            }
            Expr::Assign(target, Some(operation), value) => {
                let by = self.eval_number(value)?;
                let old = self.read(target)?.number();
                let new = Value::Number(arithmetic(*operation, old, by)?);
                self.write(target, new.clone())?;
                new
            }
            Expr::Step { target, by, before } => {
                let old = self.read(target)?.number();
                self.write(target, Value::Number(old + by))?;
                Value::Number(if *before { old + by } else { old })
            }
            Expr::Choose(condition, yes, no) => match self.eval_true(condition)? {
                true => self.eval(yes)?,
                false => self.eval(no)?,
            },
            Expr::And(a, b) => truth(self.eval_true(a)? && self.eval_true(b)?),
            Expr::Or(a, b) => truth(self.eval_true(a)? || self.eval_true(b)?),
            Expr::Not(a) => truth(!self.eval_true(a)?),
            Expr::Negate(a) => Value::Number(-self.eval_number(a)?),
            Expr::Plus(a) => Value::Number(self.eval_number(a)?),
            Expr::Arithmetic(operation, a, b) => {
                let (a, b) = (self.eval_number(a)?, self.eval_number(b)?);
                Value::Number(arithmetic(*operation, a, b)?)
            }
            Expr::Join(parts) => match parts.as_slice() {
                [one] => self.eval(one)?,
                parts => {
                    let mut joined = Vec::new();
                    for part in parts {
                        joined.extend_from_slice(&self.eval_text(part)?);
                    }
                    text(joined)
                }
            },
            Expr::Compare(comparison, a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                truth(holds(*comparison, a.compare(&b, &self.global_text(CONVFMT))))
            }
            Expr::Matches { text, pattern, negated } => {
                let text = self.eval_text(text)?;
                truth(self.pattern(pattern)?.is_match(&text) != *negated)
            }
            Expr::Contains(index, array) => {
                let key = self.key(index)?;
                truth(self.array(*array)?.borrow().contains_key(&key))
            }
            Expr::Call(function, arguments) => self.call(*function, arguments)?,
            Expr::Builtin(builtin, arguments) => self.builtin(*builtin, arguments)?,
            Expr::Getline(source, target) => Value::Number(self.getline(source, target.as_ref())?),
            Expr::List(_) => return Err(Stop::Failed("a list is not a value".to_string())),
        })
    }

    fn call(&mut self, function: usize, arguments: &[Expr]) -> Run<Value> {
        let program = self.program;
        let callee = &program.functions[function];
        if self.frames.len() == CALLS_AT_MOST {
            return Err(Stop::Failed("functions call each other too deeply".to_string()));
        }
        let mut frame = Vec::with_capacity(callee.parameters);
        for (argument, &is_array) in arguments.iter().zip(&callee.arrays) {
            let passed = match argument {
                Expr::Read(Target::Variable(variable)) => match self.cell(*variable) {
                    Cell::Array(array) => Some(Cell::Array(array.clone())),
                    Cell::Value(_) => None,
                },
                _ => None,
            };
            frame.push(match passed {
                Some(array) => array,
                None if is_array => return Err(Stop::Failed("a scalar is passed as an array".to_string())),
                None => Cell::Value(self.eval(argument)?),
            });
        }
        frame.extend(callee.arrays[frame.len()..].iter().map(|&array| Cell::fresh(array)));
        let Some(body) = &callee.body else {
            return Ok(Value::Unset);
        };
        self.frames.push(frame);
        let flow = self.execute(body);
        self.frames.pop();
        match flow? {
            Flow::Return(value) => Ok(value),
            _ => Ok(Value::Unset),
        }
    }

    fn builtin(&mut self, builtin: Builtin, arguments: &[Expr]) -> Run<Value> {
        let number = match builtin {
            Builtin::Length => self.length(arguments.first())?,
            Builtin::Substr => {
                let source = self.eval_text(&arguments[0])?;
                let from = self.eval_number(&arguments[1])?;
                let count = match arguments.get(2) {
                    Some(count) => self.eval_number(count)?,
                    None => f64::INFINITY,
                };
                return Ok(text(substring(&source, from, count)));
            }
            Builtin::Index => {
                let source = self.eval_text(&arguments[0])?;
                index_of(&source, &self.eval_text(&arguments[1])?) as f64
            }
            Builtin::Split => self.split(arguments)?,
            Builtin::Sub => self.substitute(arguments, false)?,
            Builtin::Gsub => self.substitute(arguments, true)?,
            Builtin::Match => self.locate(arguments)?,
            Builtin::Sprintf => return self.formatted(arguments).map(text),
            Builtin::Sin => self.eval_number(&arguments[0])?.sin(),
            Builtin::Cos => self.eval_number(&arguments[0])?.cos(),
            Builtin::Atan2 => {
                let y = self.eval_number(&arguments[0])?;
                y.atan2(self.eval_number(&arguments[1])?)
            }
            Builtin::Exp => self.eval_number(&arguments[0])?.exp(),
            Builtin::Log => self.eval_number(&arguments[0])?.ln(),
            Builtin::Sqrt => self.eval_number(&arguments[0])?.sqrt(),
            Builtin::Int => self.eval_number(&arguments[0])?.trunc(),
            Builtin::Rand => self.random.next(),
            Builtin::Srand => {
                let seed = match arguments.first() {
                    Some(seed) => self.eval_number(seed)?,
                    None => SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0.0, |since| since.as_secs() as f64),
                };
                std::mem::replace(&mut self.random, Random::new(seed)).seed
            }
            Builtin::ToLower | Builtin::ToUpper => {
                let source = self.eval_text(&arguments[0])?;
                return Ok(match (std::str::from_utf8(&source), builtin) {
                    (Ok(source), Builtin::ToLower) => text(source.to_lowercase()),
                    (Ok(source), _) => text(source.to_uppercase()),
                    (Err(_), Builtin::ToLower) => text(source.to_ascii_lowercase()),
                    (Err(_), _) => text(source.to_ascii_uppercase()),
                });
            }
            Builtin::System => {
                let command = self.eval_text(&arguments[0])?;
                self.streams.system(&command).map_err(|e| io_failure("system", &e))?
            }
            Builtin::Close => {
                let name = self.eval_text(&arguments[0])?;
                self.streams.close(&name)
            }
            Builtin::Fflush => match arguments.first() {
                Some(name) => {
                    let name = self.eval_text(name)?;
                    if self.streams.flush_one(&name) { 0.0 } else { -1.0 }
                }
                None => {
                    self.streams.flush().map_err(|e| io_failure("fflush", &e))?;
                    0.0
                }
            },
        };
        Ok(Value::Number(number))
    }

    fn length(&mut self, argument: Option<&Expr>) -> Run<f64> {
        if let Some(Expr::Read(Target::Variable(variable))) = argument
            && let Cell::Array(array) = self.cell(*variable)
        {
            return Ok(array.borrow().len() as f64);
        }
        let value = match argument {
            Some(expr) => self.eval(expr)?,
            None => self.whole(),
        };
        Ok(character_count(&self.text(&value)) as f64)
    }

    fn split(&mut self, arguments: &[Expr]) -> Run<f64> {
        let source = self.eval_text(&arguments[0])?;
        let mut parts: Vec<Value> = Vec::new();
        match arguments.get(2) {
            Some(Expr::Pattern(pattern)) if !source.is_empty() => {
                let mut start = 0;
                while let Some(found) = pattern
                    .find(&source[start..], start > 0)
                    .filter(|found| found.end > found.start)
                {
                    parts.push(input(&source[start..start + found.start]));
                    start += found.end;
                }
                parts.push(input(&source[start..]));
            }
            Some(Expr::Pattern(_)) => {}
            separator => {
                let separator = match separator {
                    Some(expr) => self.eval_text(expr)?,
                    None => self.global_text(FS),
                };
                split(&source, &separator, false, &mut self.patterns, &mut |part| {
                    parts.push(input(part));
                })?;
            }
        }
        let Expr::Read(Target::Variable(array)) = &arguments[1] else {
            return Err(Stop::Failed("split needs an array".to_string()));
        };
        let array = self.array(*array)?;
        let count = parts.len();
        *array.borrow_mut() = parts
            .into_iter()
            .enumerate()
            .map(|(i, part)| (Rc::from((i + 1).to_string().into_bytes()), part))
            .collect();
        Ok(count as f64)
    }

    fn substitute(&mut self, arguments: &[Expr], all: bool) -> Run<f64> {
        let pattern = self.pattern(&arguments[0])?;
        let replacement = self.eval_text(&arguments[1])?;
        let old = match arguments.get(2) {
            Some(expr) => self.eval(expr)?,
            None => self.whole(),
        };
        let Some((new, count)) = substituted(&self.text(&old), &pattern, &replacement, all) else {
            return Ok(0.0);
        };
        match arguments.get(2) {
            Some(Expr::Read(target)) => self.write(target, text(new))?,
            _ => self.set_record(input(&new)),
        }
        Ok(count as f64)
    }

    fn locate(&mut self, arguments: &[Expr]) -> Run<f64> {
        let source = self.eval_text(&arguments[0])?;
        let found = self.pattern(&arguments[1])?.find(&source, false);
        let (start, length) = match found {
            Some(m) => (
                character_count(&source[..m.start]) as f64 + 1.0,
                character_count(&source[m.start..m.end]) as f64,
            ),
            None => (0.0, -1.0),
        };
        self.globals[RSTART] = Cell::Value(Value::Number(start));
        self.globals[RLENGTH] = Cell::Value(Value::Number(length));
        Ok(start)
    }

    fn formatted(&mut self, arguments: &[Expr]) -> Run<Vec<u8>> {
        let mut values = Vec::with_capacity(arguments.len());
        for argument in arguments {
            values.push(self.eval(argument)?);
        }
        let mut values = values.into_iter();
        let format = values.next().unwrap_or_default();
        let conversion = self.global_text(CONVFMT);
        Ok(format_values(&self.text(&format), &mut values, &conversion))
    }

    fn separator(&mut self) -> Run<Separator> {
        let separator = self.global_text(RS);
        Ok(match &separator[..] {
            b"" => Separator::BlankLines,
            [byte] => Separator::Byte(*byte),
            _ => Separator::Pattern(self.patterns.get(&separator)?),
        })
    }

    fn operand(&mut self) -> Option<Text> {
        while (self.next_operand as f64) < self.global(ARGC).number() {
            let key: Text = Rc::from(self.next_operand.to_string().into_bytes());
            self.next_operand += 1;
            let Cell::Array(arguments) = &self.globals[ARGV] else {
                return None;
            };
            let operand = arguments.borrow().get(&key).map(|v| v.text(DEFAULT_CONVERSION));
            let Some(operand) = operand.filter(|o| !o.is_empty()) else {
                continue;
            };
            let assigned = std::str::from_utf8(&operand).is_ok_and(|o| self.assign_operand(o));
            if !assigned {
                return Some(operand);
            }
        }
        let first = !self.read_operand;
        first.then(|| Rc::from(&b"-"[..]))
    }

    fn open_main(&mut self) -> Run<bool> {
        if self.main.is_some() {
            return Ok(true);
        }
        let Some(name) = self.operand() else {
            return Ok(false);
        };
        self.read_operand = true;
        let shown = String::from_utf8_lossy(&name).into_owned();
        let reader = path_of(&name)
            .and_then(Reader::file)
            .map_err(|e| io_failure(&shown, &e))?;
        self.main = Some(reader);
        self.set_number(FNR, 0);
        let named = if &name[..] == b"-" {
            Value::Unset
        } else {
            Value::Text(name)
        };
        self.globals[FILENAME] = Cell::Value(named);
        Ok(true)
    }

    fn next_record(&mut self) -> Run<Option<Vec<u8>>> {
        while self.open_main()? {
            let separator = self.separator()?;
            let Some(reader) = &mut self.main else { break };
            match reader.record(&separator) {
                Ok(Some(record)) => {
                    self.count_record(true);
                    return Ok(Some(record));
                }
                Ok(None) => self.main = None,
                Err(e) => return Err(io_failure("read", &e)),
            }
        }
        Ok(None)
    }

    fn count_record(&mut self, in_file: bool) {
        for index in std::iter::once(NR).chain(in_file.then_some(FNR)) {
            let count = self.global(index).number() + 1.0;
            self.globals[index] = Cell::Value(Value::Number(count));
        }
    }

    fn getline(&mut self, source: &Source, target: Option<&Target>) -> Run<f64> {
        let (name, command) = match source {
            Source::Main => (None, false),
            Source::File(name) => (Some(self.eval_text(name)?), false),
            Source::Command(command) => (Some(self.eval_text(command)?), true),
        };
        let record = match &name {
            None => self.next_record()?,
            Some(name) => {
                let separator = self.separator()?;
                let opened = self.streams.reader(name, command);
                match opened.and_then(|reader| reader.record(&separator)) {
                    Ok(record) => record,
                    Err(_) => return Ok(-1.0),
                }
            }
        };
        let Some(record) = record else {
            return Ok(0.0);
        };
        if command {
            self.count_record(false);
        }
        match target {
            Some(target) => self.write(target, input(&record))?,
            None => self.set_record(input(&record)),
        }
        Ok(1.0)
    }

    fn emit(&mut self, output: &Output, data: &[u8]) -> Run<()> {
        let Some((sink, name)) = &output.sink else {
            return self.streams.print(data).map_err(|e| io_failure("write", &e));
        };
        let name = self.eval_text(name)?;
        let shown = String::from_utf8_lossy(&name).into_owned();
        self.streams
            .write(*sink, &name, data)
            .map_err(|e| io_failure(&shown, &e))
    }

    fn print(&mut self, output: &Output) -> Run<()> {
        let conversion = self.global_text(OFMT);
        let mut line = Vec::new();
        if output.values.is_empty() {
            let whole = self.whole();
            line.extend_from_slice(&self.text(&whole));
        }
        for (i, expr) in output.values.iter().enumerate() {
            let value = self.eval(expr)?;
            if i > 0 {
                line.extend_from_slice(&self.global_text(OFS));
            }
            line.extend_from_slice(&value.text(&conversion));
        }
        line.extend_from_slice(&self.global_text(ORS));
        self.emit(output, &line)
    }

    fn iterate(
        &mut self,
        condition: Option<&Expr>,
        step: Option<&Statement>,
        body: &Statement,
        test_first: bool,
    ) -> Run<Flow> {
        let mut tested = !test_first;
        loop {
            if !tested
                && let Some(condition) = condition
                && !self.eval_true(condition)?
            {
                return Ok(Flow::Onward);
            }
            tested = false;
            match self.execute(body)? {
                Flow::Break => return Ok(Flow::Onward),
                Flow::Return(value) => return Ok(Flow::Return(value)),
                Flow::Onward | Flow::Continue => {}
            }
            if let Some(step) = step {
                self.execute(step)?;
            }
        }
    }

    fn each(&mut self, name: Variable, array: Variable, body: &Statement) -> Run<Flow> {
        let array = self.array(array)?;
        let mut keys: Vec<Text> = array.borrow().keys().cloned().collect();
        keys.sort_unstable_by(by_key);
        for key in keys {
            if !array.borrow().contains_key(&key) {
                continue;
            }
            self.write_variable(name, Value::Input(key))?;
            match self.execute(body)? {
                Flow::Break => break,
                Flow::Return(value) => return Ok(Flow::Return(value)),
                Flow::Onward | Flow::Continue => {}
            }
        }
        Ok(Flow::Onward)
    }

    fn execute(&mut self, statement: &Statement) -> Run<Flow> {
        match statement {
            Statement::Expr(expr) => {
                self.eval(expr)?;
            }
            Statement::Print(output) => self.print(output)?,
            Statement::Printf(output) => {
                let line = self.formatted(&output.values)?;
                self.emit(output, &line)?;
            }
            Statement::Block(statements) => {
                for statement in statements {
                    match self.execute(statement)? {
                        Flow::Onward => {}
                        other => return Ok(other),
                    }
                }
            }
            Statement::If(condition, then, otherwise) => {
                let chosen = match self.eval_true(condition)? {
                    true => Some(then),
                    false => otherwise.as_ref(),
                };
                if let Some(chosen) = chosen {
                    return self.execute(chosen);
                }
            }
            Statement::While(condition, body) => return self.iterate(Some(condition), None, body, true),
            Statement::Until(body, condition) => return self.iterate(Some(condition), None, body, false),
            Statement::For {
                start,
                condition,
                step,
                body,
            } => {
                if let Some(start) = start {
                    self.execute(start)?;
                }
                return self.iterate(condition.as_ref(), step.as_deref(), body, true);
            }
            Statement::Each(name, array, body) => return self.each(*name, *array, body),
            Statement::Break => return Ok(Flow::Break),
            Statement::Continue => return Ok(Flow::Continue),
            Statement::Next => return Err(Stop::Next),
            Statement::NextFile => return Err(Stop::NextFile),
            Statement::Exit(status) => {
                if let Some(status) = status {
                    self.status = self.eval_number(status)? as i32;
                }
                return Err(Stop::Exit);
            }
            Statement::Return(value) => {
                return Ok(Flow::Return(match value {
                    Some(value) => self.eval(value)?,
                    None => Value::Unset,
                }));
            }
            Statement::Delete(array, None) => self.array(*array)?.borrow_mut().clear(),
            Statement::Delete(array, Some(index)) => {
                let key = self.key(index)?;
                self.array(*array)?.borrow_mut().remove(&key);
            }
        }
        Ok(Flow::Onward)
    }

    fn selects(&mut self, index: usize, condition: &Condition) -> Run<bool> {
        match condition {
            Condition::Always => Ok(true),
            Condition::When(expr) => self.eval_true(expr),
            Condition::Between(first, last) => {
                if !self.within[index] && !self.eval_true(first)? {
                    return Ok(false);
                }
                self.within[index] = !self.eval_true(last)?;
                Ok(true)
            }
        }
    }

    fn apply(&mut self, rules: &[Rule]) -> Run<()> {
        for (index, rule) in rules.iter().enumerate() {
            if !self.selects(index, &rule.condition)? {
                continue;
            }
            match &rule.action {
                Some(action) => {
                    self.execute(action)?;
                }
                None => self.print(&Output {
                    values: Vec::new(),
                    sink: None,
                })?,
            }
        }
        Ok(())
    }

    fn process(&mut self) -> Run<()> {
        let program = self.program;
        for action in &program.begin {
            self.execute(action)?;
        }
        if program.rules.is_empty() && program.end.is_empty() {
            return Ok(());
        }
        while let Some(record) = self.next_record()? {
            self.set_record(input(&record));
            let applied = self.apply(&program.rules);
            self.frames.clear();
            match applied {
                Ok(()) | Err(Stop::Next) => {}
                Err(Stop::NextFile) => self.main = None,
                Err(other) => return Err(other),
            }
        }
        Ok(())
    }

    fn conclude(&mut self) -> Run<()> {
        self.frames.clear();
        let program = self.program;
        for action in &program.end {
            self.execute(action)?;
        }
        Ok(())
    }

    pub fn run(&mut self) -> Result<i32, String> {
        let done = match self.process() {
            Ok(()) | Err(Stop::Exit) => self.conclude(),
            other => other,
        };
        let closed = self.streams.close_all();
        match (done, closed) {
            (Err(Stop::Failed(text)), _) => Err(text),
            (Err(Stop::Next | Stop::NextFile), _) => Err("next is used outside a rule".to_string()),
            (Ok(()) | Err(Stop::Exit), Err(e)) if e.kind() != std::io::ErrorKind::BrokenPipe => {
                Err(format!("write: {}", crate::util::describe(&e)))
            }
            _ => Ok(self.status),
        }
    }
}
