pub trait Variables {
    fn get(&self, name: &str) -> Option<String>;
    fn set(&mut self, name: &str, value: String) -> Result<(), String>;
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(i64),
    Name(String),
    Op(&'static str),
}

const OPERATORS: [&str; 35] = [
    "<<=", ">>=", "&&", "||", "<<", ">>", "<=", ">=", "==", "!=", "*=", "/=", "%=", "+=", "-=", "&=", "^=", "|=", "+",
    "-", "*", "/", "%", "<", ">", "&", "^", "|", "!", "~", "?", ":", "=", "(", ")",
];

fn number(text: &str) -> Result<i64, String> {
    let bad = || format!("{text}: bad number");
    let (digits, radix) = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        (hex, 16)
    } else if text.len() > 1 && text.starts_with('0') {
        (&text[1..], 8)
    } else {
        (text, 10)
    };
    i64::from_str_radix(digits, radix).map_err(|_| bad())
}

fn tokens(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                i += 1;
            }
            out.push(Token::Number(number(&chars[start..i].iter().collect::<String>())?));
        } else if c == '_' || c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && (chars[i] == '_' || chars[i].is_ascii_alphanumeric()) {
                i += 1;
            }
            out.push(Token::Name(chars[start..i].iter().collect()));
        } else {
            let op = OPERATORS
                .iter()
                .find(|op| op.chars().enumerate().all(|(k, o)| chars.get(i + k) == Some(&o)))
                .ok_or_else(|| format!("{c}: bad arithmetic operator"))?;
            i += op.len();
            out.push(Token::Op(op));
        }
    }
    Ok(out)
}

struct Evaluator<'a, V: Variables> {
    tokens: Vec<Token>,
    at: usize,
    vars: &'a mut V,
    skip: usize,
}

fn binding(op: &str) -> Option<u8> {
    Some(match op {
        "||" => 1,
        "&&" => 2,
        "|" => 3,
        "^" => 4,
        "&" => 5,
        "==" | "!=" => 6,
        "<" | "<=" | ">" | ">=" => 7,
        "<<" | ">>" => 8,
        "+" | "-" => 9,
        "*" | "/" | "%" => 10,
        _ => return None,
    })
}

fn apply(op: &str, l: i64, r: i64) -> Result<i64, String> {
    Ok(match op {
        "||" => i64::from(l != 0 || r != 0),
        "&&" => i64::from(l != 0 && r != 0),
        "|" => l | r,
        "^" => l ^ r,
        "&" => l & r,
        "==" => i64::from(l == r),
        "!=" => i64::from(l != r),
        "<" => i64::from(l < r),
        "<=" => i64::from(l <= r),
        ">" => i64::from(l > r),
        ">=" => i64::from(l >= r),
        "<<" => l.wrapping_shl(r as u32),
        ">>" => l.wrapping_shr(r as u32),
        "+" => l.wrapping_add(r),
        "-" => l.wrapping_sub(r),
        "*" => l.wrapping_mul(r),
        "/" | "%" if r == 0 => return Err("division by zero".into()),
        "/" => l.wrapping_div(r),
        "%" => l.wrapping_rem(r),
        _ => return Err(format!("{op}: bad operator")),
    })
}

impl<V: Variables> Evaluator<'_, V> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn take(&mut self) -> Option<Token> {
        let t = self.tokens.get(self.at).cloned();
        self.at += 1;
        t
    }

    fn value_of(&self, name: &str) -> Result<i64, String> {
        match self.vars.get(name) {
            None => Ok(0),
            Some(v) if v.trim().is_empty() => Ok(0),
            Some(v) => number(v.trim()),
        }
    }

    fn assign(&mut self, name: &str, value: i64) -> Result<i64, String> {
        if self.skip == 0 {
            self.vars.set(name, value.to_string())?;
        }
        Ok(value)
    }

    fn expression(&mut self) -> Result<i64, String> {
        if let (Some(Token::Name(name)), Some(Token::Op(op))) = (self.tokens.get(self.at), self.tokens.get(self.at + 1))
            && op.ends_with('=')
            && !matches!(*op, "==" | "!=" | "<=" | ">=")
        {
            let (name, op) = (name.clone(), *op);
            self.at += 2;
            let right = self.expression()?;
            let value = match op {
                "=" => right,
                compound => {
                    let current = self.value_of(&name)?;
                    apply(&compound[..compound.len() - 1], current, right)?
                }
            };
            return self.assign(&name, value);
        }
        self.conditional()
    }

    fn conditional(&mut self) -> Result<i64, String> {
        let condition = self.binary(1)?;
        if self.peek() != Some(&Token::Op("?")) {
            return Ok(condition);
        }
        self.take();
        if condition == 0 {
            self.skip += 1;
        }
        let yes = self.expression()?;
        if condition == 0 {
            self.skip -= 1;
        }
        if self.take() != Some(Token::Op(":")) {
            return Err("':' expected".into());
        }
        if condition != 0 {
            self.skip += 1;
        }
        let no = self.conditional()?;
        if condition != 0 {
            self.skip -= 1;
        }
        Ok(if condition != 0 { yes } else { no })
    }

    fn binary(&mut self, min: u8) -> Result<i64, String> {
        let mut left = self.unary()?;
        while let Some(Token::Op(op)) = self.peek().cloned() {
            let Some(power) = binding(op).filter(|&p| p >= min) else {
                break;
            };
            self.take();
            let short = (op == "&&" && left == 0) || (op == "||" && left != 0);
            if short {
                self.skip += 1;
            }
            let right = self.binary(power + 1);
            if short {
                self.skip -= 1;
            }
            let right = right?;
            left = match (short, self.skip > 0) {
                (true, _) => i64::from(op == "||"),
                (false, true) => apply(op, left, right).unwrap_or(0),
                (false, false) => apply(op, left, right)?,
            };
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<i64, String> {
        match self.take() {
            Some(Token::Op("-")) => Ok(self.unary()?.wrapping_neg()),
            Some(Token::Op("+")) => self.unary(),
            Some(Token::Op("!")) => Ok(i64::from(self.unary()? == 0)),
            Some(Token::Op("~")) => Ok(!self.unary()?),
            Some(Token::Op("(")) => {
                let value = self.expression()?;
                match self.take() {
                    Some(Token::Op(")")) => Ok(value),
                    _ => Err("')' expected".into()),
                }
            }
            Some(Token::Number(n)) => Ok(n),
            Some(Token::Name(name)) => self.value_of(&name),
            Some(Token::Op(op)) => Err(format!("{op}: unexpected")),
            None => Err("expression expected".into()),
        }
    }
}

pub fn evaluate<V: Variables>(text: &str, vars: &mut V) -> Result<i64, String> {
    let tokens = tokens(text)?;
    if tokens.is_empty() {
        return Ok(0);
    }
    let mut evaluator = Evaluator {
        tokens,
        at: 0,
        vars,
        skip: 0,
    };
    let value = evaluator.expression()?;
    match evaluator.peek() {
        None => Ok(value),
        Some(t) => Err(format!("{t:?}: unexpected")),
    }
}
