use std::rc::Rc;

use super::media::{self, Medium};
use super::property::{Declaration, is_supported, parse_declaration};
use super::selector::{Selector, parse_list};
use super::token::{Token, css_text, tokenize};
use crate::atom::Atom;

const MAX_DEPTH: usize = 24;

pub type Condition = Rc<[Token]>;

#[derive(Clone, Debug)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Rc<[Declaration]>,
    pub conditions: Vec<Condition>,
    pub containers: Vec<Condition>,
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
    pub keyframes: Vec<(Atom, Rc<[Keyframe]>)>,
    pub faces: Vec<FaceRule>,
}

#[derive(Clone, Debug)]
pub struct Keyframe {
    pub at: f32,
    pub declarations: Rc<[Declaration]>,
}

#[derive(Clone, Debug)]
pub struct FaceRule {
    pub family: Atom,
    pub sources: Vec<Rc<str>>,
    pub weight: (f32, f32),
    pub stretch: (f32, f32),
    pub italic: bool,
    pub ranges: Vec<(u32, u32)>,
}

#[derive(Clone, Default)]
struct Place {
    conditions: Vec<Condition>,
    containers: Vec<Condition>,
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
            "container" => inner.containers.push(container_query(prelude)),
            "keyframes" | "-webkit-keyframes" => return self.keyframes(prelude, body),
            "font-face" => {
                self.sheet.faces.extend(font_face(body));
                return;
            }
            "layer" => {
                inner.layer_name = layer_name(prelude, &place.layer_name);
                inner.layer = Some(self.layer(inner.layer_name.clone()));
            }
            _ => return,
        }
        self.nested(body, &inner, parent, depth);
    }

    fn keyframes(&mut self, prelude: &[Token], body: &'a [Token]) {
        let name = prelude.iter().find_map(|t| match t {
            Token::Ident(name) | Token::Text(name) => Some(Atom::new(name)),
            _ => None,
        });
        let Some(name) = name else {
            return;
        };
        let (tokens, at) = (self.tokens, self.at);
        (self.tokens, self.at) = (body, 0);
        let mut frames = Vec::new();
        while self.at < self.tokens.len() {
            let (stops, has_block) = self.prelude();
            if !has_block {
                self.at += 1;
                continue;
            }
            let declarations = declarations(self.block());
            let places = stops.iter().filter_map(|t| match t {
                Token::Percent(p) => Some(p / 100.0),
                Token::Ident(word) if word.eq_ignore_ascii_case("from") => Some(0.0),
                Token::Ident(word) if word.eq_ignore_ascii_case("to") => Some(1.0),
                _ => None,
            });
            frames.extend(places.map(|at| Keyframe {
                at,
                declarations: declarations.clone(),
            }));
        }
        frames.sort_by(|a, b| a.at.total_cmp(&b.at));
        (self.tokens, self.at) = (tokens, at);
        self.sheet.keyframes.push((name, frames.into()));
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
        if !declarations.is_empty() {
            let rule = Rule {
                selectors: selectors.to_vec(),
                declarations: declarations.into(),
                conditions: place.conditions.clone(),
                containers: place.containers.clone(),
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

fn container_query(prelude: &[Token]) -> Condition {
    let is_name = |t: &Token| matches!(t, Token::Ident(word) if !word.eq_ignore_ascii_case("not"));
    let start = prelude.iter().position(|t| *t != Token::Space).unwrap_or(0);
    let skip = start + usize::from(prelude.get(start).is_some_and(is_name));
    prelude[skip..].into()
}

fn declared<'t>(body: &'t [Token], mut each: impl FnMut(&'t str, &'t [Token])) {
    let mut parser = Parser {
        tokens: body,
        at: 0,
        sheet: Stylesheet::default(),
    };
    while parser.at < body.len() {
        match parser.declaration() {
            Some((name, value)) => each(name, value),
            None => parser.at += 1,
        }
    }
}

fn declarations(body: &[Token]) -> Rc<[Declaration]> {
    let mut out = Vec::new();
    declared(body, |name, value| parse_declaration(name, value, &mut out));
    out.into()
}

fn hex(text: &str) -> Option<u32> {
    u32::from_str_radix(text, 16).ok()
}

fn unicode_ranges(tokens: &[Token]) -> Vec<(u32, u32)> {
    let text = css_text(tokens).replace("/**/", "");
    let parts = text.split(',').filter_map(|part| {
        let body: String = part.chars().filter(|c| !c.is_whitespace()).collect();
        let body = body.trim_start_matches(['u', 'U']).trim_start_matches('+');
        match body.split_once('-') {
            Some((from, to)) => Some((hex(from)?, hex(to)?)),
            None => Some((hex(&body.replace('?', "0"))?, hex(&body.replace('?', "f"))?)),
        }
    });
    parts.collect()
}

fn font_face(body: &[Token]) -> Option<FaceRule> {
    let mut face = FaceRule {
        family: Atom::new(""),
        sources: Vec::new(),
        weight: (400.0, 400.0),
        stretch: (100.0, 100.0),
        italic: false,
        ranges: Vec::new(),
    };
    let span = |value: &[Token]| {
        let numbers = value.iter().filter_map(|t| match t {
            Token::Number(n) | Token::Percent(n) => Some(*n),
            Token::Ident(word) => match &**word {
                "normal" => Some(400.0),
                "bold" => Some(700.0),
                _ => None,
            },
            _ => None,
        });
        let numbers: Vec<f32> = numbers.collect();
        Some((*numbers.first()?, *numbers.last()?))
    };
    declared(body, |name, value| match name.to_ascii_lowercase().as_str() {
        "font-family" => {
            let words = value.iter().filter_map(|t| match t {
                Token::Ident(word) | Token::Text(word) => Some(&**word),
                _ => None,
            });
            face.family = Atom::lower(&words.collect::<Vec<_>>().join(" "));
        }
        "font-weight" => face.weight = span(value).unwrap_or(face.weight),
        "font-stretch" => {
            let is_plain = value.iter().any(|t| matches!(t, Token::Ident(_)));
            face.stretch = span(value).filter(|_| !is_plain).unwrap_or(face.stretch);
        }
        "font-style" => {
            face.italic = value
                .iter()
                .any(|t| matches!(t, Token::Ident(w) if matches!(&**w, "italic" | "oblique")));
        }
        "unicode-range" => face.ranges = unicode_ranges(value),
        "src" => {
            face.sources = value
                .split(|t| *t == Token::Comma)
                .filter_map(|part| {
                    let old = ["embedded-opentype", "svg"];
                    let is_old = part.iter().any(|t| matches!(t, Token::Text(w) if old.contains(&&**w)));
                    let mut inside = false;
                    let found = part.iter().find_map(|t| match t {
                        Token::Url(url) => Some(url.clone()),
                        Token::Function(name) => {
                            inside = &**name == "url";
                            None
                        }
                        Token::Text(url) if inside => Some(url.clone()),
                        _ => None,
                    });
                    found.filter(|_| !is_old)
                })
                .collect();
        }
        _ => {}
    });
    (!face.sources.is_empty()).then_some(face)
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
    declarations(&tokenize(text))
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
