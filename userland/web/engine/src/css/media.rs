use super::token::Token;
use super::value::{Context, Parser, to_px};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Medium {
    pub width: f32,
    pub height: f32,
    pub dark: bool,
}

fn length(tokens: &[Token], medium: &Medium) -> Option<f32> {
    let context = Context {
        font_size: 16.0,
        root_font_size: 16.0,
        line_height: 20.0,
        viewport: (medium.width, medium.height),
        dark: medium.dark,
    };
    let values = Parser::new(tokens).values(0)?;
    match values.as_slice() {
        [super::CssValue::Length(v, unit)] => match unit.as_str() {
            "dppx" | "x" => Some(*v),
            "dpi" => Some(v / 96.0),
            unit => to_px(*v, unit, &context),
        },
        [super::CssValue::Number(n)] => Some(*n),
        [
            super::CssValue::Number(a),
            super::CssValue::Slash,
            super::CssValue::Number(b),
        ] => Some(a / b),
        [super::CssValue::Math(m)] => m.evaluate(&context).map(|m| m.px + m.number),
        _ => None,
    }
}

fn dimension(name: &str, medium: &Medium) -> Option<f32> {
    match name {
        "width" | "device-width" | "inline-size" => Some(medium.width),
        "height" | "device-height" | "block-size" => Some(medium.height),
        "aspect-ratio" | "device-aspect-ratio" => Some(medium.width / medium.height.max(1.0)),
        "resolution" | "-webkit-device-pixel-ratio" => Some(1.0),
        "color" => Some(8.0),
        "monochrome" | "color-index" | "grid" => Some(0.0),
        _ => None,
    }
}

fn keyword_feature(name: &str, value: &str, medium: &Medium) -> bool {
    match name {
        "prefers-color-scheme" => (value == "dark") == medium.dark,
        "orientation" => (value == "landscape") == (medium.width >= medium.height),
        "hover" | "any-hover" => value == "hover",
        "pointer" | "any-pointer" => value == "fine",
        "prefers-reduced-motion" => value == "reduce",
        "display-mode" => value == "browser",
        "scripting" => value == "enabled",
        "update" => value == "fast",
        "prefers-contrast" | "prefers-reduced-transparency" | "prefers-reduced-data" => value == "no-preference",
        "forced-colors" | "inverted-colors" => value == "none",
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Relation {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
}

impl Relation {
    fn holds(self, a: f32, b: f32) -> bool {
        match self {
            Self::Less => a < b,
            Self::LessEqual => a <= b,
            Self::Greater => a > b,
            Self::GreaterEqual => a >= b,
            Self::Equal => (a - b).abs() < 0.01,
        }
    }
}

fn split_relations(tokens: &[Token]) -> (Vec<&[Token]>, Vec<Relation>) {
    let (mut parts, mut relations) = (Vec::new(), Vec::new());
    let (mut start, mut i) = (0, 0);
    while i < tokens.len() {
        if let Token::Delim(c @ ('<' | '>' | '=')) = tokens[i] {
            parts.push(&tokens[start..i]);
            let equal = tokens.get(i + 1) == Some(&Token::Delim('='));
            relations.push(match (c, equal) {
                ('<', true) => Relation::LessEqual,
                ('<', false) => Relation::Less,
                ('>', true) => Relation::GreaterEqual,
                ('>', false) => Relation::Greater,
                _ => Relation::Equal,
            });
            i += usize::from(equal && c != '=');
            start = i + 1;
        }
        i += 1;
    }
    parts.push(&tokens[start..]);
    (parts, relations)
}

fn only_name(tokens: &[Token]) -> Option<String> {
    let mut names = tokens.iter().filter(|t| **t != Token::Space);
    match (names.next(), names.next()) {
        (Some(Token::Ident(name)), None) => Some(name.to_ascii_lowercase()),
        _ => None,
    }
}

fn feature(tokens: &[Token], medium: &Medium) -> bool {
    if let Some(colon) = tokens.iter().position(|t| *t == Token::Colon) {
        let Some(name) = only_name(&tokens[..colon]) else {
            return false;
        };
        let value = &tokens[colon + 1..];
        let (base, relation) = match (name.strip_prefix("min-"), name.strip_prefix("max-")) {
            (Some(base), _) => (base, Relation::GreaterEqual),
            (_, Some(base)) => (base, Relation::LessEqual),
            _ => (name.as_str(), Relation::Equal),
        };
        return match (dimension(base, medium), length(value, medium)) {
            (Some(actual), Some(wanted)) => relation.holds(actual, wanted),
            (Some(_), None) => false,
            (None, _) => only_name(value).is_some_and(|v| keyword_feature(&name, &v, medium)),
        };
    }
    let (parts, relations) = split_relations(tokens);
    if relations.is_empty() {
        return only_name(tokens).is_some_and(|name| match dimension(&name, medium) {
            Some(value) => value > 0.0,
            None => matches!(
                name.as_str(),
                "hover" | "any-hover" | "pointer" | "any-pointer" | "scripting" | "prefers-reduced-motion"
            ),
        });
    }
    let value = |part: &[Token]| {
        only_name(part)
            .and_then(|name| dimension(&name, medium))
            .or_else(|| length(part, medium))
    };
    parts
        .windows(2)
        .zip(relations)
        .all(|(pair, relation)| match (value(pair[0]), value(pair[1])) {
            (Some(a), Some(b)) => relation.holds(a, b),
            _ => false,
        })
}

fn close_of(tokens: &[Token], open: usize) -> usize {
    let mut depth = 0;
    for (i, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Open(_) | Token::Function(_) => depth += 1,
            Token::Close(_) => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

pub fn condition(tokens: &[Token], leaf: &dyn Fn(&[Token]) -> bool) -> bool {
    let (mut result, mut either, mut negate) = (None::<bool>, false, false);
    let mut i = 0;
    while i < tokens.len() {
        let value = match &tokens[i] {
            Token::Space => {
                i += 1;
                continue;
            }
            Token::Ident(word) => {
                i += 1;
                match word.to_ascii_lowercase().as_str() {
                    "not" => negate = !negate,
                    "or" => either = true,
                    "and" => either = false,
                    "only" | "screen" | "all" => {
                        let value = !negate;
                        negate = false;
                        result = Some(result.unwrap_or(true) && value);
                    }
                    _ => {
                        result = Some(result.unwrap_or(true) && negate);
                        negate = false;
                    }
                }
                continue;
            }
            Token::Open('(') => {
                let end = close_of(tokens, i);
                let inner = &tokens[i + 1..end];
                i = end + 1;
                let nested = inner.iter().find(|t| **t != Token::Space).is_some_and(|t| {
                    matches!(t, Token::Open('(')) || matches!(t, Token::Ident(w) if w.eq_ignore_ascii_case("not"))
                });
                match nested {
                    true => condition(inner, leaf),
                    false => leaf(inner),
                }
            }
            Token::Function(_) => {
                let end = close_of(tokens, i);
                let whole = &tokens[i..end];
                i = end + 1;
                leaf(whole)
            }
            _ => return false,
        };
        let value = value != negate;
        negate = false;
        result = Some(match (result, either) {
            (None, _) => value,
            (Some(before), true) => before || value,
            (Some(before), false) => before && value,
        });
    }
    result.unwrap_or(true)
}

pub fn matches(tokens: &[Token], medium: &Medium) -> bool {
    let mut parts = tokens.split(|t| *t == Token::Comma);
    parts.any(|part| condition(part, &|inner| feature(inner, medium)))
}
