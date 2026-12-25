use std::cmp::Ordering;

use hxregex::{Options, Regex, Syntax};

use crate::util::{Status, Tool};

const TROUBLE: Status = 2;
const DEPTH_AT_MOST: usize = 256;

#[derive(Clone, Debug)]
enum Value {
    Number(i64),
    Text(String),
}

impl Value {
    fn parsed(text: &str) -> Self {
        text.parse().map_or_else(|_| Self::Text(text.to_string()), Self::Number)
    }

    fn is_true(&self) -> bool {
        match self {
            Self::Number(n) => *n != 0,
            Self::Text(text) => !text.is_empty(),
        }
    }

    fn number(&self) -> Result<i64, String> {
        match self {
            Self::Number(n) => Ok(*n),
            Self::Text(_) => Err("non-numeric argument".to_string()),
        }
    }

    fn shown(&self) -> String {
        match self {
            Self::Number(n) => n.to_string(),
            Self::Text(text) => text.clone(),
        }
    }

    fn compare(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a.cmp(b),
            _ => self.shown().cmp(&other.shown()),
        }
    }
}

struct Parser<'a> {
    words: &'a [String],
    depth: usize,
}

type Parsed = Result<Value, String>;

const LEVELS: [&[&str]; 6] = [
    &["|"],
    &["&"],
    &["=", ">", ">=", "<", "<=", "!="],
    &["+", "-"],
    &["*", "/", "%"],
    &[":"],
];

fn matched(text: &str, pattern: &str) -> Parsed {
    let regex = Regex::new(format!("^{pattern}").as_bytes(), Syntax::default())
        .map_err(|e| format!("{pattern}: bad regular expression: {e:?}"))?;
    let groups = regex.find(text.as_bytes(), Options::default()).ok().flatten();
    let group = |index: usize| groups.as_ref().and_then(|g| g.get(index).copied().flatten());
    Ok(match (regex.groups() > 0, group(0), group(1)) {
        (true, _, Some(m)) => Value::parsed(&text[m.start..m.end]),
        (true, _, None) => Value::Text(String::new()),
        (false, Some(m), _) => Value::Number(text[m.start..m.end].chars().count() as i64),
        (false, None, _) => Value::Number(0),
    })
}

fn applied(operator: &str, a: Value, b: Value) -> Parsed {
    let arithmetic = |result: Option<i64>| result.map(Value::Number).ok_or_else(|| "overflow".to_string());
    let truth = |yes: bool| Ok(Value::Number(i64::from(yes)));
    let order = a.compare(&b);
    match operator {
        "|" if a.is_true() => Ok(a),
        "|" if b.is_true() => Ok(b),
        "|" => Ok(Value::Number(0)),
        "&" if a.is_true() && b.is_true() => Ok(a),
        "&" => Ok(Value::Number(0)),
        "=" => truth(order == Ordering::Equal),
        "!=" => truth(order != Ordering::Equal),
        ">" => truth(order == Ordering::Greater),
        ">=" => truth(order != Ordering::Less),
        "<" => truth(order == Ordering::Less),
        "<=" => truth(order != Ordering::Greater),
        ":" => matched(&a.shown(), &b.shown()),
        "/" | "%" if b.number()? == 0 => Err("division by zero".to_string()),
        "+" => arithmetic(a.number()?.checked_add(b.number()?)),
        "-" => arithmetic(a.number()?.checked_sub(b.number()?)),
        "*" => arithmetic(a.number()?.checked_mul(b.number()?)),
        "/" => arithmetic(a.number()?.checked_div(b.number()?)),
        _ => arithmetic(a.number()?.checked_rem(b.number()?)),
    }
}

impl<'a> Parser<'a> {
    fn advance(&mut self) -> Option<&'a str> {
        let (first, rest) = self.words.split_first()?;
        self.words = rest;
        Some(first)
    }

    fn level(&mut self, level: usize) -> Parsed {
        let Some(operators) = LEVELS.get(level) else {
            return self.operand();
        };
        let mut left = self.level(level + 1)?;
        while let Some(operator) = self.words.first().filter(|word| operators.contains(&word.as_str())) {
            self.advance();
            let right = self.level(level + 1)?;
            left = applied(operator, left, right)?;
        }
        Ok(left)
    }

    fn operand(&mut self) -> Parsed {
        let word = self.advance().ok_or("syntax error")?;
        if word != "(" {
            return Ok(Value::parsed(word));
        }
        if self.depth == DEPTH_AT_MOST {
            return Err("nested too deeply".to_string());
        }
        self.depth += 1;
        let inner = self.level(0)?;
        self.depth -= 1;
        match self.advance() {
            Some(")") => Ok(inner),
            _ => Err("syntax error".to_string()),
        }
    }
}

pub fn expr(tool: &mut Tool, args: &[String]) -> Status {
    let words = args.strip_prefix(&["--".to_string()]).unwrap_or(args);
    let mut parser = Parser { words, depth: 0 };
    let result = parser.level(0).and_then(|value| match parser.words.is_empty() {
        true => Ok(value),
        false => Err("syntax error".to_string()),
    });
    match result {
        Ok(value) => {
            println!("{}", value.shown());
            Status::from(!value.is_true())
        }
        Err(text) => {
            tool.warn(text);
            TROUBLE
        }
    }
}
