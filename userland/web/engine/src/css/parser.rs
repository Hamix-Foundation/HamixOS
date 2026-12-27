use std::rc::Rc;

use super::media::{self, Medium};
use super::property::{Declaration, is_supported, parse_declaration};
use super::selector::{Selector, parse_list};
use super::token::{Token, tokenize};

const MAX_DEPTH: usize = 24;
const VECTOR: [&str; 7] = [
    "fill",
    "stroke",
    "stroke-width",
    "fill-opacity",
    "stroke-opacity",
    "opacity",
    "text-anchor",
];

pub type Condition = Rc<[Token]>;

#[derive(Clone, Debug)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Rc<[Declaration]>,
    pub vector: Rc<[(String, String)]>,
    pub conditions: Vec<Condition>,
    pub layer: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct Import {
    pub url: Rc<str>,
    pub media: Condition,
}

#[derive(Clone, Debug, Default)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    pub imports: Vec<Import>,
    pub layers: Vec<String>,
}

#[derive(Clone, Default)]
struct Place {
    conditions: Vec<Condition>,
    layer: Option<usize>,
    layer_name: String,
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    sheet: Stylesheet,
}

fn matching_close(tokens: &[Token], open: usize) -> usize {
    let mut depth = 0;
    for (i, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Open(_) | Token::Function(_) => depth += 1,
            Token::Close(_) => {
                depth -= 1;
                if depth <= 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

fn supports(tokens: &[Token]) -> bool {
    media::condition(tokens, &|leaf| {
        if let [Token::Function(name), selector @ ..] = leaf {
            return &**name == "selector" && parse_list(selector, None, 0).is_some();
        }
        let Some(colon) = leaf.iter().position(|t| *t == Token::Colon) else {
            return false;
        };
        let name = leaf[..colon].iter().find_map(|t| match t {
            Token::Ident(name) => Some(name),
            _ => None,
        });
        name.is_some_and(|name| is_supported(name, &leaf[colon + 1..]))
    })
}

impl<'a> Parser<'a> {
    fn layer(&mut self, name: String) -> usize {
        let known = self.sheet.layers.iter().position(|l| *l == name && !name.is_empty());
        known.unwrap_or_else(|| {
            self.sheet.layers.push(name);
            self.sheet.layers.len() - 1
        })
    }

    fn prelude(&mut self) -> (&'a [Token], bool) {
        let start = self.at;
        while let Some(token) = self.tokens.get(self.at) {
            match token {
                Token::Open('{') => return (&self.tokens[start..self.at], true),
                Token::Semicolon | Token::Close('}') => return (&self.tokens[start..self.at], false),
                Token::Open(_) | Token::Function(_) => self.at = matching_close(self.tokens, self.at),
                _ => {}
            }
            self.at += 1;
        }
        self.at = self.tokens.len();
        (&self.tokens[start..], false)
    }

    fn block(&mut self) -> &'a [Token] {
        let end = matching_close(self.tokens, self.at);
        let body = &self.tokens[(self.at + 1).min(end)..end];
        self.at = (end + 1).min(self.tokens.len());
        body
    }

    fn nested(&mut self, body: &'a [Token], place: &Place, parent: Option<&[Selector]>, depth: usize) {
        let (tokens, at) = (self.tokens, self.at);
        (self.tokens, self.at) = (body, 0);
        match parent {
            Some(parent) => self.style_block(parent, place, depth + 1),
            None => self.rules(place, depth + 1),
        }
        (self.tokens, self.at) = (tokens, at);
    }

    fn rules(&mut self, place: &Place, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        while let Some(token) = self.tokens.get(self.at) {
            match token {
                Token::Space | Token::Semicolon | Token::Close(_) => self.at += 1,
                Token::At(name) => {
                    self.at += 1;
                    self.at_rule(name, place, None, depth);
                }
                _ => {
                    let (prelude, has_block) = self.prelude();
                    if !has_block {
                        self.at += 1;
                        continue;
                    }
                    let body = self.block();
                    if let Some(selectors) = parse_list(prelude, None, 0) {
                        self.nested(body, place, Some(&selectors), depth);
                    }
                }
            }
        }
    }

    fn at_rule(&mut self, name: &str, place: &Place, parent: Option<&[Selector]>, depth: usize) {
        let (prelude, has_block) = self.prelude();
        if !has_block {
            self.at += 1;
            match name {
                "import" => self.import(prelude),
                "layer" => {
                    for part in prelude.split(|t| *t == Token::Comma) {
                        let name = layer_name(part, &place.layer_name);
                        self.layer(name);
                    }
                }
                _ => {}
            }
            return;
        }
        let body = self.block();
        let mut inner = place.clone();
        match name {
            "media" => inner.conditions.push(prelude.into()),
            "supports" if supports(prelude) => {}
            "layer" => {
                inner.layer_name = layer_name(prelude, &place.layer_name);
                inner.layer = Some(self.layer(inner.layer_name.clone()));
            }
            "scope" | "starting-style" | "supports" | "container" => return,
            _ => return,
        }
        self.nested(body, &inner, parent, depth);
    }

    fn import(&mut self, prelude: &[Token]) {
        let mut rest = prelude.iter().enumerate();
        let found = rest.find_map(|(i, t)| match t {
            Token::Text(url) | Token::Url(url) => Some((i, url.clone())),
            _ => None,
        });
        if let Some((i, url)) = found {
            let skip = usize::from(matches!(prelude.get(i + 1), Some(Token::Close(_))));
            let media = prelude[i + 1 + skip..].iter().filter(|t| **t != Token::Space).cloned();
            self.sheet.imports.push(Import {
                url,
                media: media.collect(),
            });
        }
    }

    fn style_block(&mut self, selectors: &[Selector], place: &Place, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        let mut declarations = Vec::new();
        let mut vector = Vec::new();
        let index = self.sheet.rules.len();
        while let Some(token) = self.tokens.get(self.at) {
            match token {
                Token::Space | Token::Semicolon | Token::Close(_) => {
                    self.at += 1;
                    continue;
                }
                Token::At(name) => {
                    self.at += 1;
                    self.at_rule(name, place, Some(selectors), depth);
                    continue;
                }
                _ => {}
            }
            let start = self.at;
            if let Some((name, value)) = self.declaration() {
                parse_declaration(name, value, &mut declarations);
                if VECTOR.contains(&name) {
                    vector.push((name.to_string(), as_text(value)));
                }
                continue;
            }
            self.at = start;
            let (prelude, has_block) = self.prelude();
            if !has_block {
                self.at += 1;
                continue;
            }
            let body = self.block();
            if let Some(nested) = parse_list(prelude, Some(selectors), 0) {
                self.nested(body, place, Some(&nested), depth);
            }
        }
        if !declarations.is_empty() || !vector.is_empty() {
            let rule = Rule {
                selectors: selectors.to_vec(),
                declarations: declarations.into(),
                vector: vector.into(),
                conditions: place.conditions.clone(),
                layer: place.layer,
            };
            self.sheet.rules.insert(index, rule);
        }
    }

    fn declaration(&mut self) -> Option<(&'a str, &'a [Token])> {
        let Some(Token::Ident(name)) = self.tokens.get(self.at) else {
            return None;
        };
        self.at += 1;
        while self.tokens.get(self.at) == Some(&Token::Space) {
            self.at += 1;
        }
        if self.tokens.get(self.at) != Some(&Token::Colon) {
            return None;
        }
        self.at += 1;
        let start = self.at;
        while let Some(token) = self.tokens.get(self.at) {
            match token {
                Token::Semicolon | Token::Close('}') => break,
                Token::Open('{') if !name.starts_with("--") => return None,
                Token::Open(_) | Token::Function(_) => self.at = matching_close(self.tokens, self.at),
                _ => {}
            }
            self.at += 1;
        }
        self.at = self.at.min(self.tokens.len());
        Some((name, &self.tokens[start..self.at]))
    }
}

fn as_text(tokens: &[Token]) -> String {
    let parts = tokens.iter().map(|t| match t {
        Token::Ident(name) => name.to_string(),
        Token::Hash(digits) => format!("#{digits}"),
        Token::Number(n) => n.to_string(),
        Token::Percent(n) => format!("{n}%"),
        Token::Dimension(n, unit) => format!("{n}{unit}"),
        Token::Function(name) => format!("{name}("),
        Token::Url(url) => format!("url({url})"),
        Token::Comma => ",".into(),
        Token::Close(c) => c.to_string(),
        _ => " ".into(),
    });
    parts.collect()
}

fn layer_name(tokens: &[Token], outer: &str) -> String {
    let mut name = String::from(outer);
    for token in tokens {
        if let Token::Ident(part) = token {
            if !name.is_empty() {
                name.push('.');
            }
            name.push_str(part);
        }
    }
    name
}

pub fn parse_stylesheet(text: &str, absolute: &dyn Fn(&str) -> Option<String>) -> Stylesheet {
    let mut tokens = tokenize(text);
    let mut in_url = false;
    for token in &mut tokens {
        match token {
            Token::Url(url) => {
                if let Some(full) = absolute(url) {
                    *url = full.into();
                }
            }
            Token::Text(url) if in_url => {
                if let Some(full) = absolute(url) {
                    *url = full.into();
                }
            }
            _ => {}
        }
        in_url = matches!(token, Token::Function(name) if &**name == "url") || (in_url && *token == Token::Space);
    }
    let mut parser = Parser {
        tokens: &tokens,
        at: 0,
        sheet: Stylesheet::default(),
    };
    parser.rules(&Place::default(), 0);
    parser.sheet
}

pub fn parse_inline(text: &str) -> Rc<[Declaration]> {
    let tokens = tokenize(text);
    let mut parser = Parser {
        tokens: &tokens,
        at: 0,
        sheet: Stylesheet::default(),
    };
    let mut declarations = Vec::new();
    while parser.at < tokens.len() {
        match parser.declaration() {
            Some((name, value)) => parse_declaration(name, value, &mut declarations),
            None => parser.at += 1,
        }
    }
    declarations.into()
}

pub fn parse_selectors(text: &str) -> Option<Vec<Selector>> {
    parse_list(&tokenize(text), None, 0)
}

impl Import {
    pub fn applies(&self, medium: &Medium) -> bool {
        media::matches(&self.media, medium)
    }
}

impl Rule {
    pub fn applies(&self, medium: &Medium) -> bool {
        self.conditions.iter().all(|c| media::matches(c, medium))
    }
}
