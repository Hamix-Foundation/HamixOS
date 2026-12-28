use hxweb_scene::FontStyle;

use crate::fonts::Fonts;
use std::rc::Rc;

use super::color::Rgba;
use super::token::Token;
use crate::atom::Atom;

#[derive(Clone, Debug, PartialEq)]
pub enum CssValue {
    Keyword(Atom),
    Number(f32),
    Percent(f32),
    Length(f32, Atom),
    Color(Rgba),
    Text(Rc<str>),
    Url(Rc<str>),
    Math(Rc<Math>),
    Function(Atom, Rc<[Self]>),
    Names(Rc<[Atom]>),
    Comma,
    Slash,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Math {
    Number(f32),
    Percent(f32),
    Length(f32, Atom),
    Sum(Vec<(bool, Self)>),
    Product(Vec<(bool, Self)>),
    Min(Vec<Self>),
    Max(Vec<Self>),
    Clamp(Box<[Self; 3]>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Measure {
    pub px: f32,
    pub percent: f32,
    pub number: f32,
}

impl Measure {
    fn is_length(self) -> bool {
        self.px != 0.0 && self.percent == 0.0 && self.number == 0.0
    }
}

#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub font_size: f32,
    pub root_font_size: f32,
    pub line_height: f32,
    pub viewport: (f32, f32),
    pub container: Option<(f32, f32)>,
    pub zoom: f32,
    pub dark: bool,
    pub face: Option<(&'a Fonts, FontStyle)>,
}

impl Context<'_> {
    pub const fn plain(viewport: (f32, f32), dark: bool) -> Self {
        Self {
            font_size: 16.0,
            root_font_size: 16.0,
            line_height: 20.0,
            viewport,
            container: None,
            zoom: 1.0,
            dark,
            face: None,
        }
    }
}

pub fn is_length_unit(unit: &str) -> bool {
    !matches!(unit, "s" | "ms" | "deg" | "turn" | "rad" | "grad")
}

pub fn to_px(value: f32, unit: &str, c: &Context) -> Option<f32> {
    let (w, h) = c.viewport;
    let (cw, ch) = c.container.unwrap_or(c.viewport);
    Some(match unit {
        "em" => value * c.font_size,
        "ex" => value * c.font_size * 0.53,
        "ch" => {
            value
                * c.face.map_or(0.5 * c.font_size, |(fonts, face)| {
                    fonts.width(face, c.font_size, 0.0, "0")
                })
        }
        "lh" => value * c.line_height,
        "cqw" | "cqi" => value * cw / 100.0,
        "cqh" | "cqb" => value * ch / 100.0,
        "cqmin" => value * cw.min(ch) / 100.0,
        "cqmax" => value * cw.max(ch) / 100.0,
        "ms" | "deg" => value,
        "s" => value * 1000.0,
        "turn" => value * 360.0,
        "rad" => value.to_degrees(),
        "grad" => value * 0.9,
        unit => {
            let pixels = match unit {
                "px" => 1.0,
                "rem" => c.root_font_size,
                "vw" | "svw" | "dvw" | "lvw" | "vi" => w / 100.0,
                "vh" | "svh" | "dvh" | "lvh" | "vb" => h / 100.0,
                "vmin" => w.min(h) / 100.0,
                "vmax" => w.max(h) / 100.0,
                "pt" => 4.0 / 3.0,
                "pc" => 16.0,
                "in" => 96.0,
                "cm" => 96.0 / 2.54,
                "mm" => 96.0 / 25.4,
                "q" => 96.0 / 101.6,
                _ => return None,
            };
            value * pixels * c.zoom
        }
    })
}

impl Measure {
    fn weight(self, c: &Context) -> f32 {
        self.px + self.number + self.percent * c.viewport.0 / 100.0
    }
}

impl Math {
    pub fn plain_number(&self) -> Option<f32> {
        let context = Context::plain((0.0, 0.0), false);
        self.evaluate(&context).map(|m| m.number + m.percent / 100.0)
    }

    pub fn evaluate(&self, c: &Context) -> Option<Measure> {
        let pick = |items: &[Self], larger: bool| {
            let mut best: Option<Measure> = None;
            for item in items {
                let value = item.evaluate(c)?;
                let better = best.is_none_or(|b| (value.weight(c) > b.weight(c)) == larger);
                if better {
                    best = Some(value);
                }
            }
            best
        };
        match self {
            Self::Number(n) => Some(Measure {
                number: *n,
                ..Measure::default()
            }),
            Self::Percent(p) => Some(Measure {
                percent: *p,
                ..Measure::default()
            }),
            Self::Length(v, unit) => Some(Measure {
                px: to_px(*v, unit, c)?,
                ..Measure::default()
            }),
            Self::Sum(items) => items.iter().try_fold(Measure::default(), |all, (minus, item)| {
                let value = item.evaluate(c)?;
                let sign = if *minus { -1.0 } else { 1.0 };
                Some(Measure {
                    px: all.px + sign * value.px,
                    percent: all.percent + sign * value.percent,
                    number: all.number + sign * value.number,
                })
            }),
            Self::Product(items) => {
                let mut all = Measure {
                    number: 1.0,
                    ..Measure::default()
                };
                for (divide, item) in items {
                    let value = item.evaluate(c)?;
                    if *divide && value.is_length() && all.is_length() {
                        all = Measure {
                            number: all.px / value.px,
                            ..Measure::default()
                        };
                        continue;
                    }
                    let (base, factor) = match (divide, value.px == 0.0 && value.percent == 0.0) {
                        (true, _) if value.number == 0.0 => return None,
                        (true, _) => (all, 1.0 / value.number),
                        (false, true) => (all, value.number),
                        (false, false) => (value, all.number),
                    };
                    all = Measure {
                        px: base.px * factor,
                        percent: base.percent * factor,
                        number: base.number * factor,
                    };
                }
                Some(all)
            }
            Self::Min(items) => pick(items, false),
            Self::Max(items) => pick(items, true),
            Self::Clamp(parts) => {
                let [low, value, high] = parts.as_ref();
                let (low, value, high) = (low.evaluate(c)?, value.evaluate(c)?, high.evaluate(c)?);
                let inner = if value.weight(c) > high.weight(c) { high } else { value };
                Some(if inner.weight(c) < low.weight(c) { low } else { inner })
            }
        }
    }
}

pub struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
}

const MAX_NESTING: usize = 32;

impl<'a> Parser<'a> {
    pub const fn new(tokens: &'a [Token]) -> Self {
        Self { tokens, at: 0 }
    }

    fn skip_spaces(&mut self) {
        while self.tokens.get(self.at) == Some(&Token::Space) {
            self.at += 1;
        }
    }

    fn arguments(&mut self) -> &'a [Token] {
        let start = self.at;
        let mut depth = 1;
        while let Some(token) = self.tokens.get(self.at) {
            match token {
                Token::Function(_) | Token::Open(_) => depth += 1,
                Token::Close(_) => depth -= 1,
                _ => {}
            }
            self.at += 1;
            if depth == 0 {
                return &self.tokens[start..self.at - 1];
            }
        }
        &self.tokens[start..self.at]
    }

    pub fn values(&mut self, depth: usize) -> Option<Vec<CssValue>> {
        if depth > MAX_NESTING {
            return None;
        }
        let mut out = Vec::new();
        loop {
            self.skip_spaces();
            let Some(token) = self.tokens.get(self.at) else {
                return Some(out);
            };
            self.at += 1;
            out.push(match token {
                Token::Ident(name) => CssValue::Keyword(match name.starts_with("--") {
                    true => Atom::new(name),
                    false => Atom::lower(name),
                }),
                Token::Hash(digits) => CssValue::Color(Rgba::from_hex(digits)?),
                Token::Text(text) => CssValue::Text(text.clone()),
                Token::Url(url) => CssValue::Url(url.clone()),
                Token::Number(n) => CssValue::Number(*n),
                Token::Percent(n) => CssValue::Percent(*n),
                Token::Dimension(n, unit) => CssValue::Length(*n, Atom::new(unit)),
                Token::Comma => CssValue::Comma,
                Token::Delim('/') => CssValue::Slash,
                Token::Function(name) => {
                    let arguments = self.arguments();
                    self.function(name, arguments, depth)?
                }
                Token::Open('[') => {
                    let names = self.arguments().iter().filter_map(|t| match t {
                        Token::Ident(name) => Some(Atom::lower(name)),
                        _ => None,
                    });
                    CssValue::Names(names.collect())
                }
                _ => return None,
            });
        }
    }

    fn function(&self, name: &Rc<str>, arguments: &'a [Token], depth: usize) -> Option<CssValue> {
        let mut inner = Parser::new(arguments);
        match &**name {
            "calc" | "-webkit-calc" => inner.sum(depth + 1).map(|m| CssValue::Math(Rc::new(m))),
            "min" | "max" | "clamp" => math_function(name, arguments, depth + 1).map(|m| CssValue::Math(Rc::new(m))),
            "url" => match arguments.iter().find(|t| !matches!(t, Token::Space))? {
                Token::Text(url) => Some(CssValue::Url(url.clone())),
                _ => None,
            },
            _ => Some(CssValue::Function(Atom::new(name), inner.values(depth + 1)?.into())),
        }
    }

    fn sum(&mut self, depth: usize) -> Option<Math> {
        if depth > MAX_NESTING {
            return None;
        }
        let mut items = vec![(false, self.product(depth)?)];
        loop {
            self.skip_spaces();
            match self.tokens.get(self.at) {
                Some(Token::Delim(sign @ ('+' | '-'))) => {
                    self.at += 1;
                    items.push((*sign == '-', self.product(depth)?));
                }
                None => break,
                _ => return None,
            }
        }
        Some(Math::Sum(items))
    }

    fn product(&mut self, depth: usize) -> Option<Math> {
        let mut items = vec![(false, self.factor(depth)?)];
        loop {
            self.skip_spaces();
            match self.tokens.get(self.at) {
                Some(Token::Delim(sign @ ('*' | '/'))) => {
                    self.at += 1;
                    items.push((*sign == '/', self.factor(depth)?));
                }
                _ => return Some(Math::Product(items)),
            }
        }
    }

    fn factor(&mut self, depth: usize) -> Option<Math> {
        self.skip_spaces();
        let token = self.tokens.get(self.at)?;
        self.at += 1;
        match token {
            Token::Number(n) => Some(Math::Number(*n)),
            Token::Percent(n) => Some(Math::Percent(*n)),
            Token::Dimension(n, unit) => Some(Math::Length(*n, Atom::new(unit))),
            Token::Ident(name) if name.eq_ignore_ascii_case("infinity") => Some(Math::Number(1e6)),
            Token::Open('(') => Parser::new(self.arguments()).sum(depth + 1),
            Token::Function(name) => {
                let arguments = self.arguments();
                match &**name {
                    "calc" => Parser::new(arguments).sum(depth + 1),
                    _ => math_function(name, arguments, depth + 1),
                }
            }
            _ => None,
        }
    }
}

fn math_function(name: &str, arguments: &[Token], depth: usize) -> Option<Math> {
    let mut parts = Vec::new();
    let (mut start, mut level) = (0, 0);
    for (i, token) in arguments.iter().enumerate() {
        match token {
            Token::Function(_) | Token::Open(_) => level += 1,
            Token::Close(_) => level -= 1,
            Token::Comma if level == 0 => {
                parts.push(Parser::new(&arguments[start..i]).sum(depth)?);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(Parser::new(&arguments[start..]).sum(depth)?);
    match name {
        "min" => Some(Math::Min(parts)),
        "max" => Some(Math::Max(parts)),
        "clamp" => <[Math; 3]>::try_from(parts).ok().map(|p| Math::Clamp(Box::new(p))),
        _ => None,
    }
}

pub fn parse_values(tokens: &[Token]) -> Option<Vec<CssValue>> {
    Parser::new(tokens).values(0)
}
