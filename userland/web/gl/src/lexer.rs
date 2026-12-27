use std::collections::HashMap;

const MAX_TOKENS: usize = 1 << 18;
const MAX_DEPTH: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Word(String),
    Whole(i32),
    Real(f32),
    Sign(&'static str),
}

#[derive(Clone)]
struct Macro {
    params: Option<Vec<String>>,
    body: Vec<Token>,
}

const SIGNS: [&str; 45] = [
    "<<=", ">>=", "++", "--", "+=", "-=", "*=", "/=", "%=", "&&", "||", "^^", "==", "!=", "<=", ">=", "<<", ">>", "(",
    ")", "[", "]", "{", "}", ".", ",", ";", ":", "?", "+", "-", "*", "/", "%", "<", ">", "=", "!", "&", "|", "^", "~",
    "#", "@", "\\",
];

fn number(text: &str) -> Option<(Token, usize)> {
    let bytes = text.as_bytes();
    if text.starts_with("0x") || text.starts_with("0X") {
        let digits = text[2..].bytes().take_while(u8::is_ascii_hexdigit).count();
        let value = i64::from_str_radix(&text[2..2 + digits], 16).ok()?;
        return Some((Token::Whole(value as i32), 2 + digits));
    }
    let mut at = 0;
    let mut is_real = false;
    while at < bytes.len() {
        match bytes[at] {
            b'0'..=b'9' => {}
            b'.' => is_real = true,
            b'e' | b'E' => {
                is_real = true;
                at += usize::from(matches!(bytes.get(at + 1), Some(b'+' | b'-')));
            }
            _ => break,
        }
        at += 1;
    }
    let token = match is_real {
        true => Token::Real(text[..at].parse().ok()?),
        false => Token::Whole(text[..at].parse::<i64>().ok()? as i32),
    };
    let has_suffix = matches!(bytes.get(at), Some(b'f' | b'F' | b'u' | b'U'));
    Some((token, at + usize::from(has_suffix)))
}

fn scan(line: &str) -> Result<Vec<Token>, String> {
    let mut out = Vec::new();
    let mut rest = line.trim_start();
    while let Some(first) = rest.chars().next() {
        let next = rest[first.len_utf8()..].chars().next();
        let used = if first.is_ascii_alphabetic() || first == '_' {
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            let end = end.unwrap_or(rest.len());
            out.push(Token::Word(rest[..end].into()));
            end
        } else if first.is_ascii_digit() || first == '.' && next.is_some_and(|c| c.is_ascii_digit()) {
            let (token, used) = number(rest).ok_or("a number is not valid")?;
            out.push(token);
            used
        } else {
            let sign = SIGNS.iter().find(|s| rest.starts_with(**s));
            let sign = sign.ok_or_else(|| format!("'{first}' is not expected"))?;
            out.push(Token::Sign(sign));
            sign.len()
        };
        rest = rest[used..].trim_start();
    }
    Ok(out)
}

fn plain(source: &str) -> String {
    let joined = source.replace("\\\r\n", "").replace("\\\n", "");
    let mut out = String::with_capacity(joined.len());
    let mut rest = joined.as_str();
    while let Some(at) = rest.find('/') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        if rest.starts_with("//") {
            rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
        } else if rest.starts_with("/*") {
            let end = rest.find("*/").map_or(rest.len(), |e| e + 2);
            out.extend(rest[..end].chars().filter(|c| *c == '\n'));
            out.push(' ');
            rest = &rest[end..];
        } else {
            out.push('/');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

#[derive(Default)]
struct Preprocessor {
    macros: HashMap<String, Macro>,
    out: Vec<Token>,
}

struct Test<'a> {
    tokens: &'a [Token],
    at: usize,
}

impl Test<'_> {
    fn sign(&self) -> &'static str {
        match self.tokens.get(self.at) {
            Some(Token::Sign(sign)) => sign,
            _ => "",
        }
    }

    fn value(&mut self, least: u8) -> i64 {
        let mut left = self.unit();
        loop {
            let sign = self.sign();
            let rank = match sign {
                "||" => 1,
                "&&" => 2,
                "==" | "!=" => 3,
                "<" | ">" | "<=" | ">=" => 4,
                "+" | "-" => 5,
                "*" | "/" | "%" => 6,
                _ => return left,
            };
            if rank < least {
                return left;
            }
            self.at += 1;
            let right = self.value(rank + 1);
            left = match sign {
                "||" => i64::from(left != 0 || right != 0),
                "&&" => i64::from(left != 0 && right != 0),
                "==" => i64::from(left == right),
                "!=" => i64::from(left != right),
                "<" => i64::from(left < right),
                ">" => i64::from(left > right),
                "<=" => i64::from(left <= right),
                ">=" => i64::from(left >= right),
                "+" => left.wrapping_add(right),
                "-" => left.wrapping_sub(right),
                "*" => left.wrapping_mul(right),
                "/" => left.checked_div(right).unwrap_or(0),
                _ => left.checked_rem(right).unwrap_or(0),
            };
        }
    }

    fn unit(&mut self) -> i64 {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        match token {
            Some(Token::Whole(value)) => i64::from(value),
            Some(Token::Sign("!")) => i64::from(self.unit() == 0),
            Some(Token::Sign("-")) => self.unit().wrapping_neg(),
            Some(Token::Sign("(")) => {
                let value = self.value(0);
                self.at += 1;
                value
            }
            _ => 0,
        }
    }
}

impl Preprocessor {
    fn expand(&self, tokens: &[Token], depth: usize, out: &mut Vec<Token>) -> Result<(), String> {
        if out.len() > MAX_TOKENS || depth > MAX_DEPTH {
            return Err("the shader is too large".into());
        }
        let mut at = 0;
        while at < tokens.len() {
            let token = &tokens[at];
            at += 1;
            let known = match token {
                Token::Word(name) => self.macros.get(name),
                _ => None,
            };
            let Some(known) = known else {
                out.push(token.clone());
                continue;
            };
            let Some(params) = &known.params else {
                self.expand(&known.body, depth + 1, out)?;
                continue;
            };
            if tokens.get(at) != Some(&Token::Sign("(")) {
                out.push(token.clone());
                continue;
            }
            at += 1;
            let mut args: Vec<Vec<Token>> = vec![Vec::new()];
            let mut level = 0;
            while let Some(token) = tokens.get(at) {
                at += 1;
                match token {
                    Token::Sign(")") if level == 0 => break,
                    Token::Sign(",") if level == 0 => {
                        args.push(Vec::new());
                        continue;
                    }
                    Token::Sign("(") => level += 1,
                    Token::Sign(")") => level -= 1,
                    _ => {}
                }
                args.last_mut().ok_or("a macro is not valid")?.push(token.clone());
            }
            let mut body = Vec::new();
            for token in &known.body {
                let index = match token {
                    Token::Word(name) => params.iter().position(|p| p == name),
                    _ => None,
                };
                match index.and_then(|i| args.get(i)) {
                    Some(arg) => self.expand(arg, depth + 1, &mut body)?,
                    None => body.push(token.clone()),
                }
            }
            self.expand(&body, depth + 1, out)?;
        }
        Ok(())
    }

    fn test(&self, tokens: &[Token]) -> Result<bool, String> {
        let mut known = Vec::new();
        let mut at = 0;
        while at < tokens.len() {
            if tokens[at] == Token::Word("defined".into()) {
                at += 1;
                let is_wrapped = tokens.get(at) == Some(&Token::Sign("("));
                at += usize::from(is_wrapped);
                let is_known = matches!(tokens.get(at), Some(Token::Word(name)) if self.macros.contains_key(name));
                known.push(Token::Whole(i32::from(is_known)));
                at += 1 + usize::from(is_wrapped);
                continue;
            }
            known.push(tokens[at].clone());
            at += 1;
        }
        let mut plain = Vec::new();
        self.expand(&known, 0, &mut plain)?;
        let mut test = Test { tokens: &plain, at: 0 };
        Ok(test.value(0) != 0)
    }

    fn define(&mut self, text: &str) -> Result<(), String> {
        let end = text.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        let (name, rest) = text.split_at(end.unwrap_or(text.len()));
        let (params, body) = match rest.strip_prefix('(') {
            Some(rest) => {
                let (list, body) = rest.split_once(')').ok_or("a macro is not valid")?;
                (Some(list.split(',').map(|p| p.trim().to_string()).collect()), body)
            }
            None => (None, rest),
        };
        let body = scan(body)?;
        self.macros.insert(name.into(), Macro { params, body });
        Ok(())
    }
}

pub fn tokens(source: &str) -> Result<Vec<Token>, String> {
    let mut own = Preprocessor::default();
    for (name, value) in [("GL_ES", 1), ("__VERSION__", 100), ("GL_FRAGMENT_PRECISION_HIGH", 1)] {
        let body = vec![Token::Whole(value)];
        own.macros.insert(name.into(), Macro { params: None, body });
    }
    let mut levels: Vec<(bool, bool, bool)> = Vec::new();
    let mut pending: Vec<Token> = Vec::new();
    for line in plain(source).lines() {
        let is_live = levels.iter().all(|l| l.0);
        let Some(directive) = line.trim_start().strip_prefix('#') else {
            if is_live {
                pending.extend(scan(line)?);
            }
            continue;
        };
        let waiting = std::mem::take(&mut pending);
        let mut out = std::mem::take(&mut own.out);
        own.expand(&waiting, 0, &mut out)?;
        own.out = out;
        let directive = directive.trim();
        let (name, rest) = directive.split_once(char::is_whitespace).unwrap_or((directive, ""));
        let rest = rest.trim();
        match name {
            "ifdef" | "ifndef" => {
                let is_met = own.macros.contains_key(rest) == (name == "ifdef");
                levels.push((is_met, is_met, is_live));
            }
            "if" => {
                let is_met = is_live && own.test(&scan(rest)?)?;
                levels.push((is_met, is_met, is_live));
            }
            "elif" => {
                let (_, was_met, is_outer) = levels.pop().ok_or("#elif has no #if")?;
                let is_met = !was_met && is_outer && own.test(&scan(rest)?)?;
                levels.push((is_met, was_met || is_met, is_outer));
            }
            "else" => {
                let (_, was_met, is_outer) = levels.pop().ok_or("#else has no #if")?;
                levels.push((!was_met, true, is_outer));
            }
            "endif" => {
                levels.pop().ok_or("#endif has no #if")?;
            }
            "define" if is_live => own.define(rest)?,
            "undef" if is_live => {
                own.macros.remove(rest);
            }
            "error" if is_live => return Err(rest.into()),
            _ => {}
        }
    }
    let mut out = std::mem::take(&mut own.out);
    own.expand(&pending, 0, &mut out)?;
    Ok(out)
}
