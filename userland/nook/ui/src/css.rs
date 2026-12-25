use alloc::string::{String, ToString};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pseudo {
    Hover,
    Active,
    Focus,
    FocusVisible,
    Disabled,
    Checked,
    Backdrop,
    Root,
}

impl Pseudo {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "hover" => Self::Hover,
            "active" => Self::Active,
            "focus" => Self::Focus,
            "focus-visible" => Self::FocusVisible,
            "disabled" => Self::Disabled,
            "checked" | "selected" => Self::Checked,
            "backdrop" => Self::Backdrop,
            "root" => Self::Root,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub pseudos: Vec<Pseudo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selector {
    pub subject: Compound,
    pub ancestors: Vec<(Combinator, Compound)>,
}

const ID_WEIGHT: u32 = 1 << 16;
const CLASS_WEIGHT: u32 = 1 << 8;

impl Selector {
    pub fn specificity(&self) -> u32 {
        core::iter::once(&self.subject)
            .chain(self.ancestors.iter().map(|(_, c)| c))
            .map(|c| {
                u32::from(c.id.is_some()) * ID_WEIGHT
                    + (c.classes.len() + c.pseudos.len()) as u32 * CLASS_WEIGHT
                    + u32::from(c.tag.is_some())
            })
            .sum()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub name: String,
    pub value: String,
    pub important: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stylesheet {
    pub imports: Vec<String>,
    pub rules: Vec<Rule>,
}

pub fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        out.push(' ');
        rest = match rest[start + 2..].find("*/") {
            Some(end) => &rest[start + 2 + end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

struct Scanner<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Scanner<'a> {
    fn skip_space(&mut self) {
        let rest = &self.text[self.at..];
        self.at += rest.len() - rest.trim_start().len();
    }

    fn done(&self) -> bool {
        self.at >= self.text.len()
    }

    fn until(&mut self, stops: &[char]) -> (&'a str, Option<char>) {
        let start = self.at;
        let mut depth = 0usize;
        let mut quote = None;
        for (offset, c) in self.text[start..].char_indices() {
            match (quote, c) {
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '(' | '[') => depth += 1,
                (None, ')' | ']') => depth = depth.saturating_sub(1),
                (None, c) if depth == 0 && stops.contains(&c) => {
                    self.at = start + offset + c.len_utf8();
                    return (&self.text[start..start + offset], Some(c));
                }
                _ => {}
            }
        }
        self.at = self.text.len();
        (&self.text[start..], None)
    }

    fn block(&mut self) -> &'a str {
        let start = self.at;
        let mut depth = 1usize;
        let mut quote = None;
        for (offset, c) in self.text[start..].char_indices() {
            match (quote, c) {
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, '"' | '\'') => quote = Some(c),
                (None, '{') => depth += 1,
                (None, '}') => {
                    depth -= 1;
                    if depth == 0 {
                        self.at = start + offset + 1;
                        return &self.text[start..start + offset];
                    }
                }
                _ => {}
            }
        }
        self.at = self.text.len();
        &self.text[start..]
    }
}

fn import_target(prelude: &str) -> Option<String> {
    let inner = prelude.trim();
    let inner = inner
        .strip_prefix("url(")
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(inner)
        .trim();
    let unquoted = inner
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| inner.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(inner);
    (!unquoted.is_empty()).then(|| unquoted.to_string())
}

pub fn parse(text: &str) -> Stylesheet {
    let clean = strip_comments(text);
    let mut scanner = Scanner { text: &clean, at: 0 };
    let mut sheet = Stylesheet::default();
    loop {
        scanner.skip_space();
        if scanner.done() {
            return sheet;
        }
        let (prelude, stop) = scanner.until(&['{', ';']);
        let prelude = prelude.trim();
        match (prelude.strip_prefix("@import"), stop) {
            (Some(target), Some(';')) => sheet.imports.extend(import_target(target)),
            (_, Some('{')) => {
                let body = scanner.block();
                if prelude.starts_with('@') {
                    continue;
                }
                if let Some(selectors) = selector_list(prelude) {
                    sheet.rules.push(Rule {
                        selectors,
                        declarations: declarations(body),
                    });
                }
            }
            _ => {}
        }
    }
}

pub fn declarations(body: &str) -> Vec<Declaration> {
    let mut scanner = Scanner { text: body, at: 0 };
    let mut out = Vec::new();
    while !scanner.done() {
        let (item, _) = scanner.until(&[';']);
        let Some((name, value)) = item.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        let (value, important) = match value.strip_suffix("!important") {
            Some(v) => (v.trim_end(), true),
            None => (value, false),
        };
        if name.is_empty() || value.is_empty() {
            continue;
        }
        let name = match name.starts_with("--") {
            true => name.to_string(),
            false => name.to_ascii_lowercase(),
        };
        out.push(Declaration {
            name,
            value: value.to_string(),
            important,
        });
    }
    out
}

pub fn selector_list(text: &str) -> Option<Vec<Selector>> {
    let mut scanner = Scanner { text, at: 0 };
    let mut out = Vec::new();
    while !scanner.done() {
        let (one, _) = scanner.until(&[',']);
        out.push(selector(one.trim())?);
    }
    (!out.is_empty()).then_some(out)
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || !c.is_ascii()
}

fn take_name(chars: &mut core::iter::Peekable<core::str::Chars>) -> Option<String> {
    let mut name = String::new();
    while let Some(&c) = chars.peek() {
        if !is_name_char(c) {
            break;
        }
        name.push(c);
        chars.next();
    }
    (!name.is_empty()).then_some(name)
}

fn selector(text: &str) -> Option<Selector> {
    let mut compounds: Vec<Compound> = Vec::new();
    let mut combinators: Vec<Combinator> = Vec::new();
    let mut current: Option<Compound> = None;
    let mut pending: Option<Combinator> = None;
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() || c == '>' {
            chars.next();
            if let Some(done) = current.take() {
                compounds.push(done);
                pending = Some(Combinator::Descendant);
            }
            if c == '>' {
                if compounds.is_empty() {
                    return None;
                }
                pending = Some(Combinator::Child);
            }
            continue;
        }
        if current.is_none()
            && let Some(combinator) = pending.take()
        {
            combinators.push(combinator);
        }
        let compound = current.get_or_insert_with(Compound::default);
        match c {
            '*' => {
                chars.next();
            }
            '.' => {
                chars.next();
                compound.classes.push(take_name(&mut chars)?);
            }
            '#' => {
                chars.next();
                compound.id = Some(take_name(&mut chars)?);
            }
            ':' => {
                chars.next();
                let name = take_name(&mut chars)?;
                compound.pseudos.push(Pseudo::named(&name.to_ascii_lowercase())?);
            }
            c if is_name_char(c) && compound.tag.is_none() && compound == &Compound::default() => {
                compound.tag = Some(take_name(&mut chars)?.to_ascii_lowercase());
            }
            _ => return None,
        }
    }
    if text.trim_end().ends_with('>') {
        return None;
    }
    compounds.extend(current);
    let subject = compounds.pop()?;
    if combinators.len() != compounds.len() {
        return None;
    }
    let ancestors = combinators.into_iter().zip(compounds).rev().collect();
    Some(Selector { subject, ancestors })
}
