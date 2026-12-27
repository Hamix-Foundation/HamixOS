use std::rc::Rc;

use super::color::{Rgba, resolve};
use super::longhand::Property;
use super::style::*;
use super::token::{Token, tokenize};
use super::value::{Context, CssValue, Measure, parse_values, to_px};
use crate::atom::Atom;

const MAX_REPEAT: usize = 200;
const MAX_SUBSTITUTED: usize = 1 << 16;
const MAX_VARIABLE_DEPTH: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wide {
    Inherit,
    Initial,
    Unset,
}

#[derive(Clone, Debug)]
pub enum Target {
    Longhand(Property),
    Shorthand(Atom),
    Custom(Atom),
}

#[derive(Clone, Debug)]
pub enum Given {
    Values(Rc<[CssValue]>),
    Tokens(Rc<[Token]>),
    Wide(Wide),
}

#[derive(Clone, Debug)]
pub struct Declaration {
    pub target: Target,
    pub given: Given,
    pub important: bool,
}

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
const INHERITED: [Property; 27] = [
    Property::Visibility,
    Property::Color,
    Property::FontSize,
    Property::FontWeight,
    Property::FontStyle,
    Property::FontFamily,
    Property::LineHeight,
    Property::LetterSpacing,
    Property::WordSpacing,
    Property::TextAlign,
    Property::TextTransform,
    Property::TextIndent,
    Property::WhiteSpace,
    Property::OverflowWrap,
    Property::WordBreak,
    Property::Direction,
    Property::ListStyleType,
    Property::ListStyleImage,
    Property::ListStylePosition,
    Property::BorderCollapse,
    Property::BorderSpacing,
    Property::CaptionSide,
    Property::Cursor,
    Property::PointerEvents,
    Property::Fill,
    Property::AccentColor,
    Property::TextDecorationColor,
];

fn alias(name: &str) -> String {
    let name = name
        .strip_prefix("-webkit-")
        .filter(|n| *n != "line-clamp" && !n.starts_with("box-"))
        .or(name.strip_prefix("-moz-"))
        .unwrap_or(name);
    let physical = match name {
        "inline-size" => "width",
        "block-size" => "height",
        "min-inline-size" => "min-width",
        "max-inline-size" => "max-width",
        "min-block-size" => "min-height",
        "max-block-size" => "max-height",
        "inset-inline-start" => "left",
        "inset-inline-end" => "right",
        "inset-block-start" => "top",
        "inset-block-end" => "bottom",
        "border-start-start-radius" => "border-top-left-radius",
        "border-start-end-radius" => "border-top-right-radius",
        "border-end-start-radius" => "border-bottom-left-radius",
        "border-end-end-radius" => "border-bottom-right-radius",
        "word-wrap" => "overflow-wrap",
        "grid-row-gap" => "row-gap",
        "grid-column-gap" => "column-gap",
        "line-clamp" => "-webkit-line-clamp",
        name => {
            return name
                .replace("inline-start", "left")
                .replace("inline-end", "right")
                .replace("block-start", "top")
                .replace("block-end", "bottom");
        }
    };
    physical.into()
}

fn is_shorthand(name: &str) -> bool {
    matches!(
        name,
        "margin"
            | "padding"
            | "inset"
            | "margin-inline"
            | "margin-block"
            | "padding-inline"
            | "padding-block"
            | "inset-inline"
            | "inset-block"
            | "border"
            | "border-width"
            | "border-style"
            | "border-color"
            | "border-top"
            | "border-right"
            | "border-bottom"
            | "border-left"
            | "border-inline"
            | "border-block"
            | "border-radius"
            | "background"
            | "background-position"
            | "mask"
            | "mask-position"
            | "font"
            | "list-style"
            | "flex"
            | "flex-flow"
            | "gap"
            | "grid-gap"
            | "grid-area"
            | "grid-row"
            | "grid-column"
            | "grid-template"
            | "grid"
            | "overflow"
            | "text-decoration"
            | "place-items"
            | "place-content"
            | "place-self"
            | "columns"
            | "translate"
            | "clip-path"
    )
}

fn target_of(name: &str) -> Option<Target> {
    if name.starts_with("--") {
        return Some(Target::Custom(Atom::new(name)));
    }
    let name = alias(&name.to_ascii_lowercase());
    match Property::named(&name) {
        Some(property) => Some(Target::Longhand(property)),
        None => is_shorthand(&name).then(|| Target::Shorthand(Atom::new(&name))),
    }
}

fn trimmed(mut tokens: &[Token]) -> &[Token] {
    while let [Token::Space, rest @ ..] = tokens {
        tokens = rest;
    }
    while let [rest @ .., Token::Space] = tokens {
        tokens = rest;
    }
    tokens
}

fn split_important(tokens: &[Token]) -> (&[Token], bool) {
    let tokens = trimmed(tokens);
    if let [rest @ .., Token::Ident(word)] = tokens
        && word.eq_ignore_ascii_case("important")
        && let [rest @ .., Token::Delim('!')] = trimmed(rest)
    {
        return (trimmed(rest), true);
    }
    (tokens, false)
}

fn has_variables(tokens: &[Token]) -> bool {
    tokens
        .iter()
        .any(|t| matches!(t, Token::Function(name) if &**name == "var"))
}

pub fn parse_declaration(name: &str, tokens: &[Token], out: &mut Vec<Declaration>) {
    let Some(target) = target_of(name) else {
        return;
    };
    let (tokens, important) = split_important(tokens);
    let mut push = |target, given| {
        out.push(Declaration {
            target,
            given,
            important,
        });
    };
    if let [Token::Ident(word)] = tokens {
        let wide = match word.to_ascii_lowercase().as_str() {
            "inherit" => Some(Wide::Inherit),
            "initial" => Some(Wide::Initial),
            "unset" | "revert" | "revert-layer" => Some(Wide::Unset),
            _ => None,
        };
        if let Some(wide) = wide {
            return push(target, Given::Wide(wide));
        }
    }
    if matches!(target, Target::Custom(_)) || has_variables(tokens) {
        return push(target, Given::Tokens(tokens.into()));
    }
    let Some(values) = parse_values(tokens) else {
        return;
    };
    match target {
        Target::Shorthand(name) => {
            for (property, values) in expand(&name, &values).unwrap_or_default() {
                push(Target::Longhand(property), Given::Values(values.into()));
            }
        }
        target => push(target, Given::Values(values.into())),
    }
}

pub fn is_supported(name: &str, tokens: &[Token]) -> bool {
    let mut parsed = Vec::new();
    parse_declaration(name, tokens, &mut parsed);
    let context = Context {
        font_size: 16.0,
        root_font_size: 16.0,
        line_height: 20.0,
        viewport: (1000.0, 800.0),
        dark: false,
    };
    let parent = Style::initial();
    parsed.iter().all(|d| match (&d.target, &d.given) {
        (Target::Longhand(property), Given::Values(values)) => {
            apply_values(*property, values, &mut Style::initial(), &parent, &context).is_some()
        }
        _ => true,
    }) && !parsed.is_empty()
}

fn word(text: &str) -> CssValue {
    CssValue::Keyword(Atom::new(text))
}

fn named(name: &str) -> Option<Property> {
    Property::named(name)
}

fn four(values: &[CssValue]) -> Option<[CssValue; 4]> {
    let pick = |a: usize, b: usize, c: usize, d: usize| [a, b, c, d].map(|i| values[i].clone());
    match values.len() {
        1 => Some(pick(0, 0, 0, 0)),
        2 => Some(pick(0, 1, 0, 1)),
        3 => Some(pick(0, 1, 2, 1)),
        4 => Some(pick(0, 1, 2, 3)),
        _ => None,
    }
}

type Expanded = Vec<(Property, Vec<CssValue>)>;

fn four_sides(values: &[CssValue], name: impl Fn(&str) -> String) -> Option<Expanded> {
    let sides = SIDES.iter().zip(four(values)?);
    sides.map(|(side, v)| Some((named(&name(side))?, vec![v]))).collect()
}

fn pair(values: &[CssValue], first: &str, second: &str) -> Option<Expanded> {
    let (a, b) = match values {
        [a] => (a, a),
        [a, b] => (a, b),
        _ => return None,
    };
    Some(vec![
        (named(first)?, vec![a.clone()]),
        (named(second)?, vec![b.clone()]),
    ])
}

fn is_color(value: &CssValue) -> bool {
    resolve(value, Rgba::BLACK, false).is_some()
}

fn border_sides(values: &[CssValue], sides: &[&str]) -> Option<Expanded> {
    let (mut width, mut style, mut color) = (word("medium"), word("none"), word("currentcolor"));
    for value in values {
        match value {
            CssValue::Keyword(k) if LineStyle::named(k).is_some() => style = value.clone(),
            CssValue::Keyword(k) if matches!(k.as_str(), "thin" | "medium" | "thick") => width = value.clone(),
            CssValue::Length(..) | CssValue::Number(_) | CssValue::Math(_) => width = value.clone(),
            value if is_color(value) => color = value.clone(),
            _ => return None,
        }
    }
    let mut out = Vec::new();
    for side in sides {
        for (part, value) in [("width", &width), ("style", &style), ("color", &color)] {
            out.push((named(&format!("border-{side}-{part}"))?, vec![value.clone()]));
        }
    }
    Some(out)
}

fn is_position(value: &CssValue) -> bool {
    match value {
        CssValue::Keyword(k) => matches!(k.as_str(), "left" | "right" | "top" | "bottom" | "center"),
        CssValue::Length(..) | CssValue::Percent(_) | CssValue::Number(_) | CssValue::Math(_) => true,
        _ => false,
    }
}

fn position_pair(values: &[CssValue]) -> Option<[Vec<CssValue>; 2]> {
    let vertical = |v: &CssValue| matches!(v, CssValue::Keyword(k) if matches!(k.as_str(), "top" | "bottom"));
    let horizontal = |v: &CssValue| matches!(v, CssValue::Keyword(k) if matches!(k.as_str(), "left" | "right"));
    Some(match values {
        [] => [vec![CssValue::Percent(0.0)], vec![CssValue::Percent(0.0)]],
        [one] if vertical(one) => [vec![word("center")], vec![one.clone()]],
        [one] => [vec![one.clone()], vec![word("center")]],
        [a, b] if vertical(a) || horizontal(b) => [vec![b.clone()], vec![a.clone()]],
        [a, b] => [vec![a.clone()], vec![b.clone()]],
        [a, b, c] if horizontal(a) && !vertical(b) => [vec![a.clone(), b.clone()], vec![c.clone()]],
        [a, b, c] => [vec![a.clone()], vec![b.clone(), c.clone()]],
        [a, b, c, d] if vertical(a) => [vec![c.clone(), d.clone()], vec![a.clone(), b.clone()]],
        [a, b, c, d] => [vec![a.clone(), b.clone()], vec![c.clone(), d.clone()]],
        _ => return None,
    })
}

fn is_image(value: &CssValue) -> bool {
    match value {
        CssValue::Url(_) => true,
        CssValue::Function(name, _) => name.ends_with("gradient"),
        _ => false,
    }
}

fn background(values: &[CssValue], mask: bool) -> Option<Expanded> {
    let mut color = CssValue::Color(Rgba::CLEAR);
    let mut images: Vec<CssValue> = Vec::new();
    let mut first: Option<[Vec<CssValue>; 3]> = None;
    for layer in values.split(|v| *v == CssValue::Comma) {
        let (mut position, mut size, mut repeat) = (Vec::new(), Vec::new(), vec![word("repeat")]);
        let mut after_slash = false;
        for value in layer {
            match value {
                CssValue::Slash => after_slash = true,
                value if is_image(value) => {
                    if !images.is_empty() {
                        images.push(CssValue::Comma);
                    }
                    images.push(value.clone());
                }
                CssValue::Keyword(k) if Repeat::named(k).is_some() => repeat = vec![value.clone()],
                CssValue::Keyword(k) if after_slash && matches!(k.as_str(), "auto" | "cover" | "contain") => {
                    size.push(value.clone());
                }
                value if after_slash && is_position(value) && size.len() < 2 => size.push(value.clone()),
                value if is_position(value) => position.push(value.clone()),
                value if !mask && is_color(value) => color = value.clone(),
                _ => {}
            }
        }
        if first.is_none() {
            first = Some([position, size, repeat]);
        }
    }
    let [position, size, repeat] = first?;
    let [x, y] = position_pair(&position)?;
    let images = if images.is_empty() { vec![word("none")] } else { images };
    let size = if size.is_empty() { vec![word("auto")] } else { size };
    Some(match mask {
        true => vec![
            (Property::MaskImage, images),
            (Property::MaskPositionX, x),
            (Property::MaskPositionY, y),
            (Property::MaskSize, size),
        ],
        false => vec![
            (Property::BackgroundColor, vec![color]),
            (Property::BackgroundImage, images),
            (Property::BackgroundPositionX, x),
            (Property::BackgroundPositionY, y),
            (Property::BackgroundSize, size),
            (Property::BackgroundRepeat, repeat),
        ],
    })
}

fn font(values: &[CssValue]) -> Option<Expanded> {
    if let [CssValue::Keyword(_)] = values {
        return Some(Vec::new());
    }
    let (mut style, mut weight, mut line) = (word("normal"), word("normal"), word("normal"));
    let mut at = 0;
    let size = loop {
        let value = values.get(at)?;
        at += 1;
        match value {
            CssValue::Keyword(k) => match k.as_str() {
                "italic" | "oblique" => style = value.clone(),
                "bold" | "bolder" | "lighter" => weight = value.clone(),
                "normal" | "small-caps" | "condensed" => {}
                _ => break value.clone(),
            },
            CssValue::Number(_) => weight = value.clone(),
            _ => break value.clone(),
        }
    };
    if values.get(at) == Some(&CssValue::Slash) {
        line = values.get(at + 1)?.clone();
        at += 2;
    }
    let family = values.get(at..).filter(|f| !f.is_empty())?.to_vec();
    Some(vec![
        (Property::FontStyle, vec![style]),
        (Property::FontWeight, vec![weight]),
        (Property::FontSize, vec![size]),
        (Property::LineHeight, vec![line]),
        (Property::FontFamily, family),
    ])
}

fn flex(values: &[CssValue]) -> Option<Expanded> {
    let (mut grow, mut shrink, mut basis) = (None, None, None);
    match values {
        [CssValue::Keyword(k)] if *k == "none" => (grow, shrink, basis) = (Some(0.0), Some(0.0), Some(word("auto"))),
        [CssValue::Keyword(k)] if *k == "auto" => (grow, basis) = (Some(1.0), Some(word("auto"))),
        [CssValue::Keyword(k)] if *k == "initial" => (grow, basis) = (Some(0.0), Some(word("auto"))),
        values => {
            for value in values {
                match value {
                    CssValue::Number(n) if grow.is_none() => grow = Some(*n),
                    CssValue::Number(n) if shrink.is_none() => shrink = Some(*n),
                    value => basis = Some(value.clone()),
                }
            }
        }
    }
    Some(vec![
        (Property::FlexGrow, vec![CssValue::Number(grow.unwrap_or(1.0))]),
        (Property::FlexShrink, vec![CssValue::Number(shrink.unwrap_or(1.0))]),
        (Property::FlexBasis, vec![basis.unwrap_or(CssValue::Percent(0.0))]),
    ])
}

fn grid_lines(values: &[CssValue], names: &[&str]) -> Option<Expanded> {
    let parts: Vec<&[CssValue]> = values.split(|v| *v == CssValue::Slash).collect();
    let mut out = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let fallback = match (names.len(), i) {
            (4, 3) if parts.len() > 1 => parts.get(1),
            (4, 1..) | (2, 1) => parts.first().filter(|_| i != 2 || parts.len() == 1),
            _ => None,
        };
        let is_name = |p: &&&[CssValue]| matches!(p, [CssValue::Keyword(k)] if *k != "auto" && *k != "span");
        let value = parts.get(i).or(fallback.filter(is_name));
        out.push((named(name)?, value.map_or(vec![word("auto")], |v| v.to_vec())));
    }
    Some(out)
}

fn grid_template(values: &[CssValue]) -> Option<Expanded> {
    if values.iter().any(|v| matches!(v, CssValue::Text(_))) {
        let mut sides = values.split(|v| *v == CssValue::Slash);
        let (mut areas, mut rows) = (Vec::new(), Vec::new());
        let mut pending = false;
        for value in sides.next()? {
            match value {
                CssValue::Text(_) => {
                    if pending {
                        rows.push(word("auto"));
                    }
                    areas.push(value.clone());
                    pending = true;
                }
                value => {
                    rows.push(value.clone());
                    pending &= matches!(value, CssValue::Names(_));
                }
            }
        }
        if pending {
            rows.push(word("auto"));
        }
        let columns = sides.next().map_or(vec![word("none")], <[CssValue]>::to_vec);
        return Some(vec![
            (Property::GridTemplateAreas, areas),
            (Property::GridTemplateRows, rows),
            (Property::GridTemplateColumns, columns),
        ]);
    }
    let mut sides = values.split(|v| *v == CssValue::Slash);
    let rows = sides.next()?.to_vec();
    let columns = sides.next().map_or(vec![word("none")], <[CssValue]>::to_vec);
    Some(vec![
        (Property::GridTemplateAreas, vec![word("none")]),
        (Property::GridTemplateRows, rows),
        (Property::GridTemplateColumns, columns),
    ])
}

pub fn expand(name: &str, values: &[CssValue]) -> Option<Expanded> {
    let list = |property: Property| Some(vec![(property, values.to_vec())]);
    match name {
        "margin" | "padding" => four_sides(values, |side| format!("{name}-{side}")),
        "inset" => four_sides(values, |side| side.to_string()),
        "border-width" | "border-style" | "border-color" => {
            let part = &name["border-".len()..];
            four_sides(values, |side| format!("border-{side}-{part}"))
        }
        "margin-inline" | "padding-inline" => {
            let base = &name[..name.len() - "-inline".len()];
            pair(values, &format!("{base}-left"), &format!("{base}-right"))
        }
        "margin-block" | "padding-block" => {
            let base = &name[..name.len() - "-block".len()];
            pair(values, &format!("{base}-top"), &format!("{base}-bottom"))
        }
        "inset-inline" => pair(values, "left", "right"),
        "inset-block" => pair(values, "top", "bottom"),
        "border" => border_sides(values, &SIDES),
        "border-inline" => border_sides(values, &["left", "right"]),
        "border-block" => border_sides(values, &["top", "bottom"]),
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            border_sides(values, &[&name["border-".len()..]])
        }
        "border-radius" => {
            let corners = four(values.split(|v| *v == CssValue::Slash).next()?)?;
            let names = [
                Property::BorderTopLeftRadius,
                Property::BorderTopRightRadius,
                Property::BorderBottomRightRadius,
                Property::BorderBottomLeftRadius,
            ];
            Some(names.into_iter().zip(corners.map(|c| vec![c])).collect())
        }
        "background" => background(values, false),
        "mask" => background(values, true),
        "background-position" | "mask-position" => {
            let [x, y] = position_pair(values.split(|v| *v == CssValue::Comma).next()?)?;
            Some(vec![
                (named(&format!("{name}-x"))?, x),
                (named(&format!("{name}-y"))?, y),
            ])
        }
        "font" => font(values),
        "list-style" => {
            let (mut kind, mut place, mut image) = (word("disc"), word("outside"), word("none"));
            for value in values {
                match value {
                    CssValue::Keyword(k) if matches!(k.as_str(), "inside" | "outside") => place = value.clone(),
                    CssValue::Url(_) => image = value.clone(),
                    value => kind = value.clone(),
                }
            }
            Some(vec![
                (Property::ListStyleType, vec![kind]),
                (Property::ListStylePosition, vec![place]),
                (Property::ListStyleImage, vec![image]),
            ])
        }
        "flex" => flex(values),
        "flex-flow" => values
            .iter()
            .map(|v| match v {
                CssValue::Keyword(k) if FlexDirection::named(k).is_some() => {
                    Some((Property::FlexDirection, vec![v.clone()]))
                }
                v => Some((Property::FlexWrap, vec![v.clone()])),
            })
            .collect(),
        "gap" | "grid-gap" => pair(values, "row-gap", "column-gap"),
        "grid-area" => grid_lines(
            values,
            &["grid-row-start", "grid-column-start", "grid-row-end", "grid-column-end"],
        ),
        "grid-row" => grid_lines(values, &["grid-row-start", "grid-row-end"]),
        "grid-column" => grid_lines(values, &["grid-column-start", "grid-column-end"]),
        "grid" | "grid-template" => grid_template(values),
        "overflow" => pair(values, "overflow-x", "overflow-y"),
        "text-decoration" => {
            let color = values.iter().find(|v| is_color(v)).cloned();
            let mut out = vec![(Property::TextDecorationLine, values.to_vec())];
            out.extend(color.map(|c| (Property::TextDecorationColor, vec![c])));
            Some(out)
        }
        "place-items" => pair(values, "align-items", "justify-items"),
        "place-content" => pair(values, "align-content", "justify-content"),
        "place-self" => pair(values, "align-self", "justify-self"),
        "columns" => values
            .iter()
            .map(|v| match v {
                CssValue::Number(_) => Some((Property::ColumnCount, vec![v.clone()])),
                v => Some((Property::ColumnWidth, vec![v.clone()])),
            })
            .collect(),
        "translate" => Some(vec![(
            Property::Transform,
            vec![CssValue::Function(
                Atom::new("translate"),
                match values {
                    [x, y, ..] => [x.clone(), CssValue::Comma, y.clone()].into(),
                    values => values.into(),
                },
            )],
        )]),
        "clip-path" => list(Property::Clip),
        _ => None,
    }
}

fn substitute(tokens: &[Token], variables: &Variables, out: &mut Vec<Token>, depth: usize) -> Option<()> {
    if depth > MAX_VARIABLE_DEPTH {
        return None;
    }
    let mut i = 0;
    while i < tokens.len() {
        if out.len() > MAX_SUBSTITUTED {
            return None;
        }
        let Token::Function(name) = &tokens[i] else {
            out.push(tokens[i].clone());
            i += 1;
            continue;
        };
        if &**name != "var" {
            out.push(tokens[i].clone());
            i += 1;
            continue;
        }
        let (start, mut level) = (i + 1, 1);
        i += 1;
        while i < tokens.len() && level > 0 {
            match &tokens[i] {
                Token::Function(_) | Token::Open(_) => level += 1,
                Token::Close(_) => level -= 1,
                _ => {}
            }
            i += 1;
        }
        let arguments = &tokens[start..i - usize::from(level == 0)];
        let comma = arguments.iter().position(|t| *t == Token::Comma);
        let name = arguments.iter().find_map(|t| match t {
            Token::Ident(name) => Some(Atom::new(name)),
            _ => None,
        })?;
        let before = out.len();
        let found = variables
            .get(&name)
            .and_then(|value| substitute(value, variables, out, depth + 1));
        if found.is_none() {
            out.truncate(before);
            substitute(&arguments[comma? + 1..], variables, out, depth + 1)?;
        }
    }
    Some(())
}

pub fn resolve_variables(tokens: &[Token], variables: &Variables) -> Option<Vec<Token>> {
    let mut out = Vec::with_capacity(tokens.len());
    substitute(tokens, variables, &mut out, 0)?;
    Some(out)
}

impl Declaration {
    pub fn is_custom(&self) -> bool {
        matches!(self.target, Target::Custom(_))
    }

    pub fn is_font(&self) -> bool {
        match &self.target {
            Target::Longhand(p) => matches!(p, Property::FontSize | Property::LineHeight),
            Target::Shorthand(name) => *name == "font",
            Target::Custom(_) => false,
        }
    }

    pub fn apply(&self, style: &mut Style, parent: &Style, context: &Context) {
        match (&self.target, &self.given) {
            (Target::Longhand(property), Given::Values(values)) => {
                apply_values(*property, values, style, parent, context);
            }
            (Target::Longhand(property), Given::Wide(wide)) => apply_wide(*property, *wide, style, parent),
            (Target::Shorthand(name), Given::Wide(wide)) => {
                let blank = [word("none")];
                for (property, _) in expand(name, &blank).unwrap_or_default() {
                    apply_wide(property, *wide, style, parent);
                }
            }
            (target, Given::Tokens(tokens)) => {
                let Some(tokens) = resolve_variables(tokens, &style.variables) else {
                    return;
                };
                let mut parsed = Vec::new();
                match target {
                    Target::Longhand(property) => {
                        if let [Token::Ident(word)] = trimmed(&tokens)
                            && matches!(&**word, "inherit" | "initial" | "unset")
                        {
                            let wide = if &**word == "initial" {
                                Wide::Initial
                            } else {
                                Wide::Unset
                            };
                            return apply_wide(*property, wide, style, parent);
                        }
                        if let Some(values) = parse_values(&tokens) {
                            apply_values(*property, &values, style, parent, context);
                        }
                    }
                    Target::Shorthand(name) => {
                        parse_declaration(name, &tokens, &mut parsed);
                        parsed.iter().for_each(|d| d.apply(style, parent, context));
                    }
                    Target::Custom(_) => {}
                }
            }
            _ => {}
        }
    }
}

fn apply_wide(property: Property, wide: Wide, style: &mut Style, parent: &Style) {
    match wide {
        Wide::Inherit => property.copy(parent, style),
        Wide::Unset if INHERITED.contains(&property) => property.copy(parent, style),
        _ => property.copy(&Style::initial(), style),
    }
}

fn measure(value: &CssValue, c: &Context) -> Option<Measure> {
    let mut out = Measure::default();
    match value {
        CssValue::Length(v, unit) => out.px = to_px(*v, unit, c)?,
        CssValue::Percent(p) => out.percent = *p,
        CssValue::Number(n) => out.number = *n,
        CssValue::Math(math) => out = math.evaluate(c)?,
        _ => return None,
    }
    let finite = out.px.is_finite() && out.percent.is_finite() && out.number.is_finite();
    finite.then_some(out)
}

fn extent(value: &CssValue, c: &Context) -> Option<Extent> {
    let m = measure(value, c)?;
    let px = match (value, m.number) {
        (CssValue::Number(n), _) if *n != 0.0 => return None,
        _ => m.px,
    };
    Some(Extent { px, percent: m.percent })
}

fn length(value: &CssValue, c: &Context) -> Option<f32> {
    extent(value, c).filter(|e| e.percent == 0.0).map(|e| e.px)
}

fn number(value: &CssValue, c: &Context) -> Option<f32> {
    measure(value, c).map(|m| m.number)
}

fn size(value: &CssValue, c: &Context) -> Option<Size> {
    match value {
        CssValue::Keyword(k) => match k.as_str() {
            "auto" | "none" | "normal" | "content" => Some(Size::Auto),
            "min-content" | "-webkit-min-content" | "-moz-min-content" => Some(Size::MinContent),
            "max-content" | "-webkit-max-content" | "-moz-max-content" | "intrinsic" => Some(Size::MaxContent),
            "fit-content" | "-webkit-fit-content" | "-moz-fit-content" => Some(Size::FitContent),
            "stretch" | "-webkit-fill-available" | "-moz-available" => Some(Size::Fixed(Extent {
                px: 0.0,
                percent: 100.0,
            })),
            _ => None,
        },
        CssValue::Function(name, _) if *name == "fit-content" => Some(Size::FitContent),
        value => extent(value, c).map(Size::Fixed),
    }
}

fn positive(value: &CssValue, c: &Context) -> Option<Size> {
    size(value, c).filter(|s| !matches!(s, Size::Fixed(e) if e.px < 0.0 && e.percent == 0.0))
}

fn border_width(value: &CssValue, c: &Context) -> Option<f32> {
    match value {
        CssValue::Keyword(k) => match k.as_str() {
            "thin" => Some(1.0),
            "medium" => Some(3.0),
            "thick" => Some(5.0),
            _ => None,
        },
        value => length(value, c).map(|w| if w > 0.0 && w < 1.0 { 1.0 } else { w.max(0.0).floor() }),
    }
}

fn optional_color(value: &CssValue, style: &Style, c: &Context) -> Option<Option<Rgba>> {
    match value {
        CssValue::Keyword(k) if matches!(k.as_str(), "currentcolor" | "auto") => Some(None),
        value => resolve(value, style.color, c.dark).map(Some),
    }
}

fn background_offset(values: &[CssValue], c: &Context) -> Option<Extent> {
    let values = values.split(|v| *v == CssValue::Comma).next()?;
    let side = |k: &str| match k {
        "left" | "top" => Some(0.0),
        "center" => Some(50.0),
        "right" | "bottom" => Some(100.0),
        _ => None,
    };
    match values {
        [CssValue::Keyword(k)] => side(k).map(|percent| Extent { px: 0.0, percent }),
        [CssValue::Keyword(k), offset] => {
            let offset = extent(offset, c)?;
            match side(k)? {
                100.0 => Some(Extent {
                    px: -offset.px,
                    percent: 100.0 - offset.percent,
                }),
                _ => Some(offset),
            }
        }
        [one] => extent(one, c),
        _ => None,
    }
}

fn background_size(values: &[CssValue], c: &Context) -> Option<BackgroundSize> {
    match values.split(|v| *v == CssValue::Comma).next()? {
        [CssValue::Keyword(k)] if *k == "cover" => Some(BackgroundSize::Cover),
        [CssValue::Keyword(k)] if *k == "contain" => Some(BackgroundSize::Contain),
        [CssValue::Keyword(k)] if *k == "auto" => Some(BackgroundSize::Auto),
        [w] => Some(BackgroundSize::Fixed(size(w, c)?, Size::Auto)),
        [w, h] => Some(BackgroundSize::Fixed(size(w, c)?, size(h, c)?)),
        _ => None,
    }
}

fn gradient(name: &str, args: &[CssValue], style: &Style, c: &Context) -> Option<Gradient> {
    let radial = !name.contains("linear");
    let mut angle = 180.0f32;
    let mut stops = Vec::new();
    for (i, part) in args.split(|v| *v == CssValue::Comma).enumerate() {
        let color = part.iter().find_map(|v| optional_color(v, style, c));
        if let Some(color) = color {
            let at = part.iter().filter_map(|v| extent(v, c));
            let at: Vec<Extent> = at.collect();
            stops.push((at.first().copied(), color));
            stops.extend(at.get(1).map(|second| (Some(*second), color)));
            continue;
        }
        if i > 0 {
            continue;
        }
        match part {
            [CssValue::Length(v, unit)] if !radial => {
                angle = match unit.as_str() {
                    "turn" => v * 360.0,
                    "rad" => v.to_degrees(),
                    "grad" => v * 0.9,
                    _ => *v,
                };
            }
            [CssValue::Keyword(to), sides @ ..] if *to == "to" => {
                let has = |side: &str| sides.iter().any(|s| matches!(s, CssValue::Keyword(k) if *k == side));
                angle = match (has("top"), has("bottom"), has("left"), has("right")) {
                    (true, _, true, _) => 315.0,
                    (true, _, _, true) => 45.0,
                    (true, ..) => 0.0,
                    (_, true, true, _) => 225.0,
                    (_, true, _, true) => 135.0,
                    (_, _, true, _) => 270.0,
                    (_, _, _, true) => 90.0,
                    _ => 180.0,
                };
            }
            _ => {}
        }
    }
    (stops.len() >= 2).then_some(Gradient { angle, radial, stops })
}

fn image(value: &CssValue, style: &Style, c: &Context) -> Option<Image> {
    match value {
        CssValue::Url(url) => Some(Image::Url(url.clone())),
        CssValue::Function(name, args) if name.ends_with("gradient") => {
            gradient(name, args, style, c).map(Image::Gradient)
        }
        _ => None,
    }
}

fn shadow(part: &[CssValue], style: &Style, c: &Context) -> Option<Shadow> {
    let lengths: Vec<f32> = part.iter().filter_map(|v| length(v, c)).collect();
    let color = part.iter().find_map(|v| optional_color(v, style, c)).flatten();
    let [x, y, rest @ ..] = lengths.as_slice() else {
        return None;
    };
    Some(Shadow {
        x: *x,
        y: *y,
        blur: rest.first().copied().unwrap_or(0.0).max(0.0),
        spread: rest.get(1).copied().unwrap_or(0.0),
        color,
        inset: part.iter().any(|v| matches!(v, CssValue::Keyword(k) if *k == "inset")),
    })
}

fn breadth(value: &CssValue, c: &Context) -> Option<Breadth> {
    match value {
        CssValue::Length(v, unit) if *unit == "fr" => Some(Breadth::Fraction(*v)),
        value => Some(match size(value, c)? {
            Size::Fixed(extent) => Breadth::Extent(extent),
            Size::MinContent => Breadth::MinContent,
            Size::MaxContent => Breadth::MaxContent,
            Size::Auto | Size::FitContent => Breadth::Auto,
        }),
    }
}

fn track(value: &CssValue, c: &Context) -> Option<Track> {
    if let CssValue::Function(name, args) = value {
        let parts: Vec<&CssValue> = args.iter().filter(|a| **a != CssValue::Comma).collect();
        return match (name.as_str(), parts.as_slice()) {
            ("minmax", [min, max]) => Some(Track {
                min: breadth(min, c)?,
                max: breadth(max, c)?,
            }),
            ("fit-content", [max]) => Some(Track {
                min: Breadth::Auto,
                max: breadth(max, c)?,
            }),
            _ => None,
        };
    }
    let both = breadth(value, c)?;
    let min = if matches!(both, Breadth::Fraction(_)) {
        Breadth::Auto
    } else {
        both
    };
    Some(Track { min, max: both })
}

fn tracks(values: &[CssValue], c: &Context) -> Option<Rc<[TrackItem]>> {
    let mut out = Vec::new();
    for value in values {
        match value {
            CssValue::Keyword(k) if matches!(k.as_str(), "none" | "subgrid" | "masonry") => {}
            CssValue::Names(names) => out.push(TrackItem::Names(names.clone())),
            CssValue::Function(name, args) if *name == "repeat" => {
                let comma = args.iter().position(|a| *a == CssValue::Comma)?;
                let inner = tracks(&args[comma + 1..], c)?;
                match &args[..comma] {
                    [CssValue::Number(n)] => {
                        for _ in 0..(*n as usize).min(MAX_REPEAT) {
                            out.extend(inner.iter().cloned());
                        }
                    }
                    [CssValue::Keyword(k)] => out.push(TrackItem::AutoRepeat {
                        fit: *k == "auto-fit",
                        tracks: inner
                            .iter()
                            .filter_map(|t| match t {
                                TrackItem::Track(t) => Some(*t),
                                _ => None,
                            })
                            .collect(),
                    }),
                    _ => return None,
                }
            }
            value => out.push(TrackItem::Track(track(value, c)?)),
        }
    }
    Some(out.into())
}

fn grid_line(values: &[CssValue]) -> Option<GridLine> {
    let mut spans = false;
    let (mut line, mut name) = (None, None);
    for value in values {
        match value {
            CssValue::Keyword(k) if *k == "span" => spans = true,
            CssValue::Keyword(k) if *k == "auto" => {}
            CssValue::Keyword(k) => name = Some(*k),
            CssValue::Number(n) => line = Some(*n as i32),
            _ => return None,
        }
    }
    Some(match (spans, line, name) {
        (true, line, _) => GridLine::Span(line.unwrap_or(1).clamp(1, 1000) as u32),
        (false, Some(line), _) => GridLine::Line(line.clamp(-1000, 1000)),
        (false, None, Some(name)) => GridLine::Name(name),
        _ => GridLine::Auto,
    })
}

fn list_style(value: Option<&CssValue>) -> ListStyle {
    match value {
        Some(CssValue::Keyword(k)) => ListStyle::named(k).unwrap_or(ListStyle::Decimal),
        _ => ListStyle::Decimal,
    }
}

fn content(values: &[CssValue]) -> Option<Option<Rc<[ContentPart]>>> {
    let mut parts = Vec::new();
    for value in values {
        parts.push(match value {
            CssValue::Keyword(k) => match k.as_str() {
                "none" | "normal" => return Some(None),
                "open-quote" => ContentPart::Quote(true),
                "close-quote" => ContentPart::Quote(false),
                _ => continue,
            },
            CssValue::Text(text) => ContentPart::Text(text.clone()),
            CssValue::Url(url) => ContentPart::Image(url.clone()),
            CssValue::Slash => break,
            CssValue::Function(name, args) => {
                let args: Vec<&CssValue> = args.iter().filter(|a| **a != CssValue::Comma).collect();
                match (name.as_str(), args.as_slice()) {
                    ("attr", [CssValue::Keyword(name), ..]) => ContentPart::Attribute(*name),
                    ("counter", [CssValue::Keyword(name), rest @ ..]) => {
                        ContentPart::Counter(*name, list_style(rest.first().copied()))
                    }
                    ("counters", [CssValue::Keyword(name), CssValue::Text(between), rest @ ..]) => {
                        ContentPart::Counters(*name, between.clone(), list_style(rest.first().copied()))
                    }
                    _ => continue,
                }
            }
            _ => continue,
        });
    }
    Some(Some(parts.into()))
}

fn counters(values: &[CssValue], default: i32) -> Counters {
    let mut out: Vec<(Atom, i32)> = Vec::new();
    for value in values {
        match value {
            CssValue::Keyword(k) if *k != "none" => out.push((*k, default)),
            CssValue::Number(n) => {
                if let Some(last) = out.last_mut() {
                    last.1 = *n as i32;
                }
            }
            _ => {}
        }
    }
    out.into()
}

fn transform(values: &[CssValue], c: &Context) -> (Extent, Extent) {
    let (mut x, mut y) = (Extent::ZERO, Extent::ZERO);
    let add = |to: &mut Extent, value: Option<&&CssValue>| {
        if let Some(e) = value.and_then(|v| extent(v, c)) {
            to.px += e.px;
            to.percent += e.percent;
        }
    };
    for value in values {
        let CssValue::Function(name, args) = value else {
            continue;
        };
        let args: Vec<&CssValue> = args.iter().filter(|a| **a != CssValue::Comma).collect();
        match name.as_str() {
            "translate" | "translate3d" => {
                add(&mut x, args.first());
                add(&mut y, args.get(1));
            }
            "translatex" => add(&mut x, args.first()),
            "translatey" => add(&mut y, args.first()),
            _ => {}
        }
    }
    (x, y)
}

fn is_clipped_away(values: &[CssValue], c: &Context) -> bool {
    values.iter().any(|v| match v {
        CssValue::Function(name, args) => {
            let numbers: Vec<Measure> = args.iter().filter_map(|a| measure(a, c)).collect();
            match name.as_str() {
                "rect" => {
                    let flat = |i: usize, j: usize| match (numbers.get(i), numbers.get(j)) {
                        (Some(a), Some(b)) => (a.px - b.px).abs() <= 2.0,
                        _ => false,
                    };
                    numbers.len() == 4 && flat(0, 2) && flat(1, 3)
                }
                "inset" => numbers.first().is_some_and(|n| n.percent >= 50.0),
                _ => false,
            }
        }
        _ => false,
    })
}

fn is_mono(values: &[CssValue]) -> bool {
    let first = values.iter().find_map(|v| {
        let name = match v {
            CssValue::Keyword(k) => k.to_ascii_lowercase(),
            CssValue::Text(t) => t.to_ascii_lowercase(),
            _ => return None,
        };
        let mono = ["mono", "courier", "consolas", "menlo", "monaco"]
            .iter()
            .any(|m| name.contains(m));
        let known = mono
            || ["sans", "serif", "arial", "helvetica", "system-ui", "georgia", "times"]
                .iter()
                .any(|k| name.contains(k));
        known.then_some(mono)
    });
    first.unwrap_or(false)
}

fn font_size(value: &CssValue, parent: f32, c: &Context) -> Option<f32> {
    let named = match value {
        CssValue::Keyword(k) => match k.as_str() {
            "xx-small" => 9.0,
            "x-small" => 10.0,
            "small" => 13.0,
            "medium" => 16.0,
            "large" => 18.0,
            "x-large" => 24.0,
            "xx-large" => 32.0,
            "xxx-large" => 48.0,
            "smaller" => parent / 1.2,
            "larger" => parent * 1.2,
            _ => return None,
        },
        value => {
            let context = Context {
                font_size: parent,
                ..*c
            };
            extent(value, &context)?.of(parent)
        }
    };
    Some(named.clamp(0.0, 400.0))
}

fn vertical_align(value: &CssValue, c: &Context) -> Option<VerticalAlign> {
    match value {
        CssValue::Keyword(k) => Some(match k.as_str() {
            "baseline" => VerticalAlign::Baseline,
            "sub" => VerticalAlign::Sub,
            "super" => VerticalAlign::Super,
            "top" => VerticalAlign::Top,
            "middle" | "-webkit-baseline-middle" => VerticalAlign::Middle,
            "bottom" => VerticalAlign::Bottom,
            "text-top" => VerticalAlign::TextTop,
            "text-bottom" => VerticalAlign::TextBottom,
            _ => return None,
        }),
        value => extent(value, c).map(VerticalAlign::Shift),
    }
}

pub fn apply_values(
    property: Property,
    values: &[CssValue],
    style: &mut Style,
    parent: &Style,
    c: &Context,
) -> Option<()> {
    let first = values.first()?;
    let keyword = match first {
        CssValue::Keyword(k) => k.as_str(),
        _ => "",
    };
    let align = || {
        let last = values.iter().rev().find_map(|v| match v {
            CssValue::Keyword(k) => Some(k.as_str()),
            _ => None,
        });
        Align::named(last?)
    };
    match property {
        Property::Display => {
            style.display = match keyword {
                "-webkit-box" | "-webkit-flex" | "-ms-flexbox" => Display::Flex,
                "-webkit-inline-box" | "-webkit-inline-flex" => Display::InlineFlex,
                "block" if values.len() > 1 => Display::FlowRoot,
                "ruby" | "ruby-base" | "math" => Display::Inline,
                name => Display::named(name)?,
            }
        }
        Property::Position => {
            style.position = match keyword {
                "-webkit-sticky" => Position::Sticky,
                name => Position::named(name)?,
            }
        }
        Property::Top => style.top = size(first, c)?,
        Property::Right => style.right = size(first, c)?,
        Property::Bottom => style.bottom = size(first, c)?,
        Property::Left => style.left = size(first, c)?,
        Property::Float => {
            style.float = match keyword {
                "inline-start" => Float::Left,
                "inline-end" => Float::Right,
                name => Float::named(name)?,
            }
        }
        Property::Clear => {
            style.clear = match keyword {
                "inline-start" => Clear::Left,
                "inline-end" => Clear::Right,
                name => Clear::named(name)?,
            }
        }
        Property::Width => style.width = positive(first, c)?,
        Property::Height => style.height = positive(first, c)?,
        Property::MinWidth => style.min_width = positive(first, c)?,
        Property::MinHeight => style.min_height = positive(first, c)?,
        Property::MaxWidth => style.max_width = positive(first, c)?,
        Property::MaxHeight => style.max_height = positive(first, c)?,
        Property::MarginTop => style.margin_top = size(first, c)?,
        Property::MarginRight => style.margin_right = size(first, c)?,
        Property::MarginBottom => style.margin_bottom = size(first, c)?,
        Property::MarginLeft => style.margin_left = size(first, c)?,
        Property::PaddingTop => style.padding_top = extent(first, c)?,
        Property::PaddingRight => style.padding_right = extent(first, c)?,
        Property::PaddingBottom => style.padding_bottom = extent(first, c)?,
        Property::PaddingLeft => style.padding_left = extent(first, c)?,
        Property::BorderTopWidth => style.border_top_width = border_width(first, c)?,
        Property::BorderRightWidth => style.border_right_width = border_width(first, c)?,
        Property::BorderBottomWidth => style.border_bottom_width = border_width(first, c)?,
        Property::BorderLeftWidth => style.border_left_width = border_width(first, c)?,
        Property::BorderTopStyle => style.border_top_style = LineStyle::named(keyword)?,
        Property::BorderRightStyle => style.border_right_style = LineStyle::named(keyword)?,
        Property::BorderBottomStyle => style.border_bottom_style = LineStyle::named(keyword)?,
        Property::BorderLeftStyle => style.border_left_style = LineStyle::named(keyword)?,
        Property::BorderTopColor => style.border_top_color = optional_color(first, style, c)?,
        Property::BorderRightColor => style.border_right_color = optional_color(first, style, c)?,
        Property::BorderBottomColor => style.border_bottom_color = optional_color(first, style, c)?,
        Property::BorderLeftColor => style.border_left_color = optional_color(first, style, c)?,
        Property::BorderTopLeftRadius => style.radius_top_left = extent(first, c)?,
        Property::BorderTopRightRadius => style.radius_top_right = extent(first, c)?,
        Property::BorderBottomRightRadius => style.radius_bottom_right = extent(first, c)?,
        Property::BorderBottomLeftRadius => style.radius_bottom_left = extent(first, c)?,
        Property::BoxSizing => style.box_sizing = BoxSizing::named(keyword)?,
        Property::OverflowX => style.overflow_x = overflow(keyword)?,
        Property::OverflowY => style.overflow_y = overflow(keyword)?,
        Property::Visibility => style.visibility = Visibility::named(keyword)?,
        Property::Opacity => {
            let m = measure(first, c)?;
            style.opacity = (m.number + m.percent / 100.0).clamp(0.0, 1.0);
        }
        Property::ZIndex => {
            style.z_index = match keyword {
                "auto" => None,
                _ => Some(number(first, c)? as i32),
            }
        }
        Property::Color => {
            style.color = match keyword {
                "currentcolor" => parent.color,
                _ => resolve(first, parent.color, c.dark)?,
            }
        }
        Property::BackgroundColor => style.background_color = resolve(first, style.color, c.dark)?,
        Property::BackgroundImage => {
            let images: Vec<Image> = values.iter().filter_map(|v| image(v, style, c)).collect();
            if images.is_empty() && keyword != "none" {
                return None;
            }
            style.background_image = images.into();
        }
        Property::BackgroundPositionX => style.background_position_x = background_offset(values, c)?,
        Property::BackgroundPositionY => style.background_position_y = background_offset(values, c)?,
        Property::BackgroundSize => style.background_size = background_size(values, c)?,
        Property::BackgroundRepeat => style.background_repeat = Repeat::named(keyword)?,
        Property::MaskImage => {
            style.mask_image = values.iter().find_map(|v| match v {
                CssValue::Url(url) => Some(url.clone()),
                _ => None,
            });
        }
        Property::MaskSize => style.mask_size = background_size(values, c)?,
        Property::MaskPositionX => style.mask_position_x = background_offset(values, c)?,
        Property::MaskPositionY => style.mask_position_y = background_offset(values, c)?,
        Property::FontSize => style.font_size = font_size(first, parent.font_size, c)?,
        Property::FontWeight => {
            style.font_weight = match keyword {
                "normal" => 400,
                "bold" => 700,
                "bolder" => (parent.font_weight + 300).clamp(400, 900),
                "lighter" => parent.font_weight.saturating_sub(300).max(100),
                _ => (number(first, c)? as u16).clamp(1, 1000),
            }
        }
        Property::FontStyle => {
            style.italic = match keyword {
                "italic" | "oblique" => true,
                "normal" => false,
                _ => return None,
            }
        }
        Property::FontFamily => style.mono = is_mono(values),
        Property::LineHeight => {
            style.line_height = match first {
                CssValue::Keyword(k) if *k == "normal" => LineHeight::Normal,
                CssValue::Number(n) => LineHeight::Factor(n.max(0.0)),
                value => {
                    let m = measure(value, c)?;
                    match m.number != 0.0 && m.px == 0.0 {
                        true => LineHeight::Factor(m.number),
                        false => LineHeight::Px((m.px + m.percent * style.font_size / 100.0).max(0.0)),
                    }
                }
            }
        }
        Property::LetterSpacing => style.letter_spacing = if keyword == "normal" { 0.0 } else { length(first, c)? },
        Property::WordSpacing => style.word_spacing = if keyword == "normal" { 0.0 } else { length(first, c)? },
        Property::TextAlign => {
            style.text_align = match keyword {
                "-moz-center" => TextAlign::LegacyCenter,
                "match-parent" => parent.text_align,
                name => TextAlign::named(name)?,
            }
        }
        Property::TextDecorationLine => {
            let has = |name: &str| values.iter().any(|v| matches!(v, CssValue::Keyword(k) if *k == name));
            style.underline = has("underline");
            style.strike = has("line-through");
        }
        Property::TextDecorationColor => style.decoration_color = optional_color(first, style, c)?,
        Property::TextTransform => style.text_transform = TextTransform::named(keyword)?,
        Property::TextIndent => style.text_indent = extent(first, c)?,
        Property::TextOverflow => style.ellipsis = keyword == "ellipsis",
        Property::WebkitLineClamp => {
            style.line_clamp = match keyword {
                "none" => None,
                _ => Some(number(first, c)? as u32).filter(|n| *n > 0),
            }
        }
        Property::WhiteSpace => style.white_space = WhiteSpace::named(keyword)?,
        Property::OverflowWrap => style.break_words = matches!(keyword, "break-word" | "anywhere"),
        Property::WordBreak => {
            style.break_all = keyword == "break-all";
            style.break_words |= keyword == "break-word";
        }
        Property::VerticalAlign => style.vertical_align = vertical_align(first, c)?,
        Property::Direction => style.direction = Direction::named(keyword)?,
        Property::ListStyleType => {
            style.list_style = match first {
                CssValue::Text(_) => ListStyle::Disc,
                _ => ListStyle::named(keyword).unwrap_or(ListStyle::Decimal),
            }
        }
        Property::ListStyleImage => {
            style.list_image = match first {
                CssValue::Url(url) => Some(url.clone()),
                _ => None,
            }
        }
        Property::ListStylePosition => style.list_inside = keyword == "inside",
        Property::FlexDirection => style.flex_direction = FlexDirection::named(keyword)?,
        Property::FlexWrap => style.flex_wrap = FlexWrap::named(keyword)?,
        Property::FlexGrow => style.flex_grow = number(first, c)?.max(0.0),
        Property::FlexShrink => style.flex_shrink = number(first, c)?.max(0.0),
        Property::FlexBasis => style.flex_basis = size(first, c)?,
        Property::Order => style.order = number(first, c)? as i32,
        Property::AlignItems => style.align_items = align()?,
        Property::AlignSelf => style.align_self = align()?,
        Property::AlignContent => style.align_content = align()?,
        Property::JustifyContent => style.justify_content = align()?,
        Property::JustifyItems => style.justify_items = align()?,
        Property::JustifySelf => style.justify_self = align()?,
        Property::RowGap => {
            style.row_gap = if keyword == "normal" {
                Extent::ZERO
            } else {
                extent(first, c)?
            }
        }
        Property::ColumnGap => {
            style.column_gap = if keyword == "normal" {
                None
            } else {
                Some(extent(first, c)?)
            }
        }
        Property::GridTemplateColumns => style.grid_columns = tracks(values, c)?,
        Property::GridTemplateRows => style.grid_rows = tracks(values, c)?,
        Property::GridTemplateAreas => {
            let rows = values.iter().filter_map(|v| match v {
                CssValue::Text(row) => Some(row.split_ascii_whitespace().map(Atom::lower).collect()),
                _ => None,
            });
            style.grid_areas = rows.collect();
        }
        Property::GridAutoColumns => style.grid_auto_columns = track(first, c)?,
        Property::GridAutoRows => style.grid_auto_rows = track(first, c)?,
        Property::GridAutoFlow => style.grid_flow = GridFlow::named(keyword)?,
        Property::GridRowStart => style.grid_row_start = grid_line(values)?,
        Property::GridRowEnd => style.grid_row_end = grid_line(values)?,
        Property::GridColumnStart => style.grid_column_start = grid_line(values)?,
        Property::GridColumnEnd => style.grid_column_end = grid_line(values)?,
        Property::ColumnCount => {
            style.column_count = match keyword {
                "auto" => None,
                _ => Some((number(first, c)? as u32).clamp(1, 64)),
            }
        }
        Property::ColumnWidth => {
            style.column_width = match keyword {
                "auto" => None,
                _ => Some(length(first, c)?.max(1.0)),
            }
        }
        Property::BorderCollapse => style.border_collapse = keyword == "collapse",
        Property::BorderSpacing => style.border_spacing = length(first, c)?.max(0.0),
        Property::CaptionSide => style.caption_side = CaptionSide::named(keyword)?,
        Property::TableLayout => style.fixed_table = keyword == "fixed",
        Property::Content => style.content = content(values)?,
        Property::CounterReset => style.counter_reset = counters(values, 0),
        Property::CounterIncrement => style.counter_increment = counters(values, 1),
        Property::BoxShadow => {
            let parts = values.split(|v| *v == CssValue::Comma);
            style.shadow = parts.filter_map(|p| shadow(p, style, c)).collect();
        }
        Property::Transform => (style.translate_x, style.translate_y) = transform(values, c),
        Property::Clip => style.clipped = is_clipped_away(values, c),
        Property::AspectRatio => {
            let numbers: Vec<f32> = values.iter().filter_map(|v| number(v, c)).collect();
            style.aspect_ratio = match numbers.as_slice() {
                [w, h] if *w > 0.0 && *h > 0.0 => Some(w / h),
                [ratio] if *ratio > 0.0 => Some(*ratio),
                _ => None,
            };
        }
        Property::ObjectFit => style.object_fit = ObjectFit::named(keyword)?,
        Property::Cursor => style.pointer = keyword == "pointer",
        Property::PointerEvents => style.inert = keyword == "none",
        Property::Fill => style.fill = optional_color(first, style, c)?,
        Property::Appearance => style.bare = keyword == "none",
        Property::AccentColor => style.accent = optional_color(first, style, c)?,
    }
    Some(())
}

fn overflow(keyword: &str) -> Option<Overflow> {
    match keyword {
        "overlay" => Some(Overflow::Auto),
        name => Overflow::named(name),
    }
}

pub fn simple(name: &str, value: &str) -> Vec<Declaration> {
    let mut out = Vec::new();
    parse_declaration(name, &tokenize(value), &mut out);
    out
}
