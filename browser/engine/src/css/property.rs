use std::rc::Rc;

use super::color::{Rgba, resolve};
use super::longhand::{Property, edit};
use super::style::*;
use super::token::{Token, tokenize};
use super::value::{Context, CssValue, Math, Measure, is_length_unit, parse_values, to_px};
use crate::atom::Atom;

const MAX_REPEAT: usize = 200;
const MAX_SUBSTITUTED: usize = 1 << 16;
const MAX_VARIABLE_DEPTH: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wide {
    Inherit,
    Initial,
    Unset,
    Revert,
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
const INHERITED: [Property; 43] = [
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
    Property::TextUnderlineOffset,
    Property::FontStretch,
    Property::TextShadow,
    Property::TextWrap,
    Property::Stroke,
    Property::StrokeWidth,
    Property::FillOpacity,
    Property::StrokeOpacity,
    Property::FillRule,
    Property::StrokeLinecap,
    Property::StrokeLinejoin,
    Property::StrokeDasharray,
    Property::StrokeDashoffset,
    Property::TextAnchor,
    Property::StopColor,
    Property::StopOpacity,
    Property::Zoom,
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
        "text-fill-color" => "color",
        "text-wrap-style" => "text-wrap",
        "container" => "container-type",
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
        "all"
            | "margin"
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
            | "outline"
            | "transition"
            | "animation"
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
        .any(|t| matches!(t, Token::Function(name) if matches!(&**name, "var" | "env")))
}

fn wide_keyword(tokens: &[Token]) -> Option<Wide> {
    let [Token::Ident(word)] = tokens else {
        return None;
    };
    match word.to_ascii_lowercase().as_str() {
        "inherit" => Some(Wide::Inherit),
        "initial" => Some(Wide::Initial),
        "unset" => Some(Wide::Unset),
        "revert" | "revert-layer" => Some(Wide::Revert),
        _ => None,
    }
}

fn longhands(shorthand: &str) -> Vec<Property> {
    match shorthand {
        "font" => vec![
            Property::FontStyle,
            Property::FontWeight,
            Property::LineHeight,
            Property::FontSize,
            Property::FontFamily,
        ],
        "flex-flow" => ["flex-direction", "flex-wrap"]
            .into_iter()
            .filter_map(Property::named)
            .collect(),
        "columns" => ["column-width", "column-count"]
            .into_iter()
            .filter_map(Property::named)
            .collect(),
        name => {
            let expanded = expand(name, &[word("none")]).unwrap_or_default();
            expanded.into_iter().map(|(property, _)| property).collect()
        }
    }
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
    if let Some(wide) = wide_keyword(tokens) {
        return push(target, Given::Wide(wide));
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
    let context = Context::plain((1000.0, 800.0), false);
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

fn listed(layers: Vec<Vec<CssValue>>) -> Vec<CssValue> {
    layers.join(&CssValue::Comma)
}

fn paint_box(keyword: &str) -> Option<PaintBox> {
    match keyword {
        "border-box" => Some(PaintBox::Border),
        "padding-box" => Some(PaintBox::Padding),
        "content-box" => Some(PaintBox::Content),
        _ => None,
    }
}

fn paint_boxes(values: &[CssValue]) -> Vec<PaintBox> {
    let layer = |v: &CssValue| match v {
        CssValue::Keyword(k) => paint_box(k),
        _ => None,
    };
    values.iter().filter_map(layer).collect()
}

fn background(values: &[CssValue], mask: bool) -> Option<Expanded> {
    let mut color = CssValue::Color(Rgba::CLEAR);
    let (mut clips, mut origins) = (Vec::new(), Vec::new());
    let mut parts: [Vec<Vec<CssValue>>; 5] = Default::default();
    for layer in values.split(|v| *v == CssValue::Comma) {
        let (mut position, mut size, mut repeat) = (Vec::new(), Vec::new(), Vec::new());
        let mut image = word("none");
        let mut after_slash = false;
        let mut boxes = Vec::new();
        let mut clips_text = false;
        for value in layer {
            match value {
                CssValue::Slash => after_slash = true,
                value if is_image(value) => image = value.clone(),
                CssValue::Keyword(k) if Repeat::named(k).is_some() => repeat.push(value.clone()),
                CssValue::Keyword(k) if after_slash && matches!(k.as_str(), "auto" | "cover" | "contain") => {
                    size.push(value.clone());
                }
                CssValue::Keyword(k) if *k == "text" => clips_text = true,
                CssValue::Keyword(k) if paint_box(k).is_some() => boxes.push(value.clone()),
                value if after_slash && is_position(value) && size.len() < 2 => size.push(value.clone()),
                value if is_position(value) => position.push(value.clone()),
                value if !mask && is_color(value) => color = value.clone(),
                _ => {}
            }
        }
        let clip = match clips_text {
            true => word("text"),
            false => boxes.last().cloned().unwrap_or_else(|| word("border-box")),
        };
        clips.push(vec![clip]);
        origins.push(vec![boxes.first().cloned().unwrap_or_else(|| word("padding-box"))]);
        let [x, y] = position_pair(&position)?;
        let or = |list: Vec<CssValue>, default: &str| if list.is_empty() { vec![word(default)] } else { list };
        let layer = [vec![image], x, y, or(size, "auto"), or(repeat, "repeat")];
        parts.iter_mut().zip(layer).for_each(|(all, own)| all.push(own));
    }
    let [images, x, y, size, repeat] = parts.map(listed);
    Some(match mask {
        true => vec![
            (Property::MaskImage, images),
            (Property::MaskPositionX, x),
            (Property::MaskPositionY, y),
            (Property::MaskSize, size),
            (Property::MaskRepeat, repeat),
        ],
        false => vec![
            (Property::BackgroundColor, vec![color]),
            (Property::BackgroundImage, images),
            (Property::BackgroundPositionX, x),
            (Property::BackgroundPositionY, y),
            (Property::BackgroundSize, size),
            (Property::BackgroundRepeat, repeat),
            (Property::BackgroundClip, listed(clips)),
            (Property::BackgroundOrigin, listed(origins)),
        ],
    })
}

fn is_time(value: &CssValue) -> bool {
    fn measured(math: &Math) -> bool {
        match math {
            Math::Length(_, unit) => matches!(unit.as_str(), "s" | "ms"),
            Math::Sum(items) | Math::Product(items) => items.iter().any(|(_, m)| measured(m)),
            Math::Min(items) | Math::Max(items) => items.iter().any(measured),
            Math::Clamp(parts) => parts.iter().any(measured),
            _ => false,
        }
    }
    match value {
        CssValue::Length(_, unit) => matches!(unit.as_str(), "s" | "ms"),
        CssValue::Math(math) => measured(math),
        _ => false,
    }
}

fn is_ease(value: &CssValue) -> bool {
    match value {
        CssValue::Keyword(k) => matches!(
            k.as_str(),
            "ease" | "linear" | "ease-in" | "ease-out" | "ease-in-out" | "step-start" | "step-end"
        ),
        CssValue::Function(name, _) => matches!(name.as_str(), "cubic-bezier" | "steps" | "linear"),
        _ => false,
    }
}

fn transition(values: &[CssValue]) -> Option<Expanded> {
    let mut parts: [Vec<Vec<CssValue>>; 4] = Default::default();
    for layer in values.split(|v| *v == CssValue::Comma) {
        let zero = CssValue::Length(0.0, Atom::new("s"));
        let (mut name, mut ease, mut times) = (word("all"), word("ease"), Vec::new());
        for value in layer {
            match value {
                value if is_time(value) => times.push(value.clone()),
                value if is_ease(value) => ease = value.clone(),
                CssValue::Keyword(k) if !matches!(k.as_str(), "allow-discrete" | "normal") => name = value.clone(),
                _ => {}
            }
        }
        let time = |i: usize| times.get(i).unwrap_or(&zero).clone();
        let layer = [name, time(0), ease, time(1)];
        parts.iter_mut().zip(layer).for_each(|(all, own)| all.push(vec![own]));
    }
    let names = [
        Property::TransitionProperty,
        Property::TransitionDuration,
        Property::TransitionTimingFunction,
        Property::TransitionDelay,
    ];
    Some(names.into_iter().zip(parts.map(listed)).collect())
}

fn animation(values: &[CssValue]) -> Option<Expanded> {
    let mut parts: [Vec<Vec<CssValue>>; 8] = Default::default();
    for layer in values.split(|v| *v == CssValue::Comma) {
        let zero = CssValue::Length(0.0, Atom::new("s"));
        let (mut name, mut ease, mut times) = (word("none"), word("ease"), Vec::new());
        let (mut count, mut direction) = (CssValue::Number(1.0), word("normal"));
        let (mut fill, mut state) = (word("none"), word("running"));
        for value in layer {
            match value {
                value if is_time(value) => times.push(value.clone()),
                value if is_ease(value) => ease = value.clone(),
                CssValue::Number(_) => count = value.clone(),
                CssValue::Keyword(k) => match k.as_str() {
                    "infinite" => count = value.clone(),
                    "normal" | "reverse" | "alternate" | "alternate-reverse" => direction = value.clone(),
                    "forwards" | "backwards" | "both" => fill = value.clone(),
                    "running" | "paused" => state = value.clone(),
                    _ => name = value.clone(),
                },
                CssValue::Text(text) => name = word(text),
                _ => {}
            }
        }
        let time = |i: usize| times.get(i).unwrap_or(&zero).clone();
        let layer = [name, time(0), ease, time(1), count, direction, fill, state];
        parts.iter_mut().zip(layer).for_each(|(all, own)| all.push(vec![own]));
    }
    let names = [
        Property::AnimationName,
        Property::AnimationDuration,
        Property::AnimationTimingFunction,
        Property::AnimationDelay,
        Property::AnimationIterationCount,
        Property::AnimationDirection,
        Property::AnimationFillMode,
        Property::AnimationPlayState,
    ];
    Some(names.into_iter().zip(parts.map(listed)).collect())
}

fn outline(values: &[CssValue]) -> Option<Expanded> {
    let sides = border_sides(
        &values
            .iter()
            .filter(|v| !matches!(v, CssValue::Keyword(k) if *k == "auto"))
            .cloned()
            .collect::<Vec<_>>(),
        &["top"],
    )?;
    let is_auto = values.iter().any(|v| matches!(v, CssValue::Keyword(k) if *k == "auto"));
    let names = [Property::OutlineWidth, Property::OutlineStyle, Property::OutlineColor];
    let mut out: Expanded = names.into_iter().zip(sides.into_iter().map(|(_, v)| v)).collect();
    if is_auto {
        out[1].1 = vec![word("solid")];
    }
    Some(out)
}

const SIZE_WORDS: [&str; 10] = [
    "xx-small",
    "x-small",
    "small",
    "medium",
    "large",
    "x-large",
    "xx-large",
    "xxx-large",
    "smaller",
    "larger",
];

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
                name if SIZE_WORDS.contains(&name) => break value.clone(),
                _ => return None,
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
        "transition" => transition(values),
        "animation" => animation(values),
        "outline" => outline(values),
        "background-position" | "mask-position" => {
            let pairs = values.split(|v| *v == CssValue::Comma).map(position_pair);
            let pairs = pairs.collect::<Option<Vec<_>>>()?;
            let x = listed(pairs.iter().map(|[x, _]| x.clone()).collect());
            let y = listed(pairs.iter().map(|[_, y]| y.clone()).collect());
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
            let is_length =
                |v: &&CssValue| matches!(v, CssValue::Length(..) | CssValue::Percent(_) | CssValue::Math(_));
            let thickness = values.iter().find(is_length).cloned();
            Some(vec![
                (Property::TextDecorationLine, values.to_vec()),
                (
                    Property::TextDecorationColor,
                    vec![color.unwrap_or_else(|| word("currentcolor"))],
                ),
                (
                    Property::TextDecorationThickness,
                    vec![thickness.unwrap_or_else(|| word("auto"))],
                ),
            ])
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
        let is_environment = &**name == "env";
        if &**name != "var" && !is_environment {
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
        let found = if is_environment {
            name.as_str()
                .starts_with("safe-area-inset-")
                .then(|| out.push(Token::Dimension(0.0, "px".into())))
        } else {
            variables
                .get(&name)
                .and_then(|value| substitute(value, variables, out, depth + 1))
        };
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

    pub fn touch(&self, style: &Style, out: &mut Vec<Property>) {
        let mut add = |property| {
            if !out.contains(&property) {
                out.push(property);
            }
        };
        match (&self.target, &self.given) {
            (Target::Longhand(property), _) => add(*property),
            (Target::Shorthand(name), Given::Tokens(tokens)) => {
                let mut parsed = Vec::new();
                if let Some(tokens) = resolve_variables(tokens, &style.variables) {
                    parse_declaration(name, &tokens, &mut parsed);
                }
                parsed.iter().for_each(|d| d.touch(style, out));
            }
            (Target::Shorthand(name), _) => longhands(name).into_iter().for_each(add),
            (Target::Custom(_), _) => {}
        }
    }

    pub fn is_font(&self) -> bool {
        match &self.target {
            Target::Longhand(p) => matches!(p, Property::FontSize | Property::LineHeight),
            Target::Shorthand(name) => *name == "font",
            Target::Custom(_) => false,
        }
    }

    pub fn resets_everything(&self) -> Option<Wide> {
        match (&self.target, &self.given) {
            (Target::Shorthand(name), Given::Wide(wide)) if *name == "all" => Some(*wide),
            _ => None,
        }
    }

    pub fn apply(&self, style: &mut Style, parent: &Style, context: &Context) {
        match (&self.target, &self.given) {
            (Target::Longhand(property), Given::Values(values)) => {
                apply_values(*property, values, style, parent, context);
            }
            (Target::Longhand(property), Given::Wide(wide)) => apply_wide(*property, *wide, style, parent),
            (Target::Shorthand(name), Given::Wide(wide)) => {
                for property in longhands(name) {
                    apply_wide(property, *wide, style, parent);
                }
            }
            (Target::Longhand(property), Given::Tokens(tokens)) => {
                let tokens = resolve_variables(tokens, &style.variables);
                if let Some(wide) = tokens.as_deref().and_then(|t| wide_keyword(trimmed(t))) {
                    return apply_wide(*property, wide, style, parent);
                }
                let applied = tokens
                    .as_deref()
                    .and_then(parse_values)
                    .and_then(|values| apply_values(*property, &values, style, parent, context));
                if applied.is_none() {
                    apply_wide(*property, Wide::Unset, style, parent);
                }
            }
            (Target::Shorthand(name), Given::Tokens(tokens)) => {
                let mut parsed = Vec::new();
                if let Some(tokens) = resolve_variables(tokens, &style.variables) {
                    parse_declaration(name, &tokens, &mut parsed);
                }
                if parsed.is_empty() {
                    for property in longhands(name) {
                        apply_wide(property, Wide::Unset, style, parent);
                    }
                }
                parsed.iter().for_each(|d| d.apply(style, parent, context));
            }
            _ => {}
        }
    }
}

fn apply_wide(property: Property, wide: Wide, style: &mut Style, parent: &Style) {
    match wide {
        Wide::Inherit => property.copy(parent, style),
        Wide::Unset | Wide::Revert if INHERITED.contains(&property) => property.copy(parent, style),
        _ => property.copy(&Style::initial(), style),
    }
}

fn measure(value: &CssValue, c: &Context) -> Option<Measure> {
    let mut out = Measure::default();
    match value {
        CssValue::Length(v, unit) if is_length_unit(unit) => out.px = to_px(*v, unit, c)?,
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
        CssValue::Math(math) => either(math, c).or_else(|| extent(value, c).map(Size::Fixed)),
        value => extent(value, c).map(Size::Fixed),
    }
}

fn either(math: &Math, c: &Context) -> Option<Size> {
    let (parts, pick) = match math {
        Math::Min(parts) => (parts, Pick::Lesser),
        Math::Max(parts) => (parts, Pick::Greater),
        _ => return None,
    };
    let [first, second] = parts.as_slice() else {
        return None;
    };
    let part = |math: &Math| extent(&CssValue::Math(Rc::new(math.clone())), c);
    let (first, second) = (part(first)?, part(second)?);
    (first.is_relative() != second.is_relative()).then_some(Size::Either(first, second, pick))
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

fn quantity(value: &CssValue, c: &Context) -> Option<f32> {
    match value {
        CssValue::Length(v, unit) => to_px(*v, unit, c),
        CssValue::Number(n) => Some(*n),
        CssValue::Math(math) => math.evaluate(c).map(|m| m.px + m.number),
        _ => None,
    }
}

fn each<T>(values: &[CssValue], read: impl Fn(&[CssValue]) -> Option<T>) -> Option<Vec<T>> {
    values.split(|v| *v == CssValue::Comma).map(read).collect()
}

fn side(name: &str) -> Option<f32> {
    match name {
        "left" | "top" => Some(0.0),
        "center" => Some(50.0),
        "right" | "bottom" => Some(100.0),
        _ => None,
    }
}

fn background_offset(values: &[CssValue], c: &Context) -> Option<Extent> {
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

fn place(values: &[CssValue], c: &Context) -> Option<(Extent, Extent)> {
    let [x, y] = position_pair(&values[..values.len().min(4)])?;
    Some((background_offset(&x, c)?, background_offset(&y, c)?))
}

fn background_size(values: &[CssValue], c: &Context) -> Option<BackgroundSize> {
    match values {
        [CssValue::Keyword(k)] if *k == "cover" => Some(BackgroundSize::Cover),
        [CssValue::Keyword(k)] if *k == "contain" => Some(BackgroundSize::Contain),
        [CssValue::Keyword(k)] if *k == "auto" => Some(BackgroundSize::Auto),
        [w] => Some(BackgroundSize::Fixed(size(w, c)?, Size::Auto)),
        [w, h] => Some(BackgroundSize::Fixed(size(w, c)?, size(h, c)?)),
        _ => None,
    }
}

fn background_repeat(values: &[CssValue]) -> Option<Repeat> {
    let named = |v: &CssValue| match v {
        CssValue::Keyword(k) => Repeat::named(k),
        _ => None,
    };
    match values {
        [one] => named(one),
        [x, y] => Some(match (named(x)?, named(y)?) {
            (Repeat::None, Repeat::None) => Repeat::None,
            (Repeat::None, _) => Repeat::Y,
            (_, Repeat::None) => Repeat::X,
            (x, _) => x,
        }),
        _ => None,
    }
}

fn angle(value: &CssValue, c: &Context) -> Option<f32> {
    match value {
        CssValue::Length(_, unit) if is_length_unit(unit) => None,
        CssValue::Number(n) if *n != 0.0 => None,
        value => quantity(value, c),
    }
}

fn gradient_line(part: &[CssValue], c: &Context) -> Option<f32> {
    let [CssValue::Keyword(to), sides @ ..] = part else {
        return angle(part.first()?, c);
    };
    if *to != "to" {
        return None;
    }
    let has = |side: &str| sides.iter().any(|s| matches!(s, CssValue::Keyword(k) if *k == side));
    Some(match (has("top"), has("bottom"), has("left"), has("right")) {
        (true, _, true, _) => 315.0,
        (true, _, _, true) => 45.0,
        (true, ..) => 0.0,
        (_, true, true, _) => 225.0,
        (_, true, _, true) => 135.0,
        (_, _, true, _) => 270.0,
        (_, _, _, true) => 90.0,
        _ => 180.0,
    })
}

fn gradient_centre(part: &[CssValue], c: &Context) -> (Extent, Extent) {
    let is_at = |v: &CssValue| matches!(v, CssValue::Keyword(k) if *k == "at");
    let after = part.iter().position(is_at).map(|i| &part[i + 1..]);
    let middle = Extent { px: 0.0, percent: 50.0 };
    after.and_then(|p| place(p, c)).unwrap_or((middle, middle))
}

fn radial_form(part: &[CssValue], c: &Context) -> GradientForm {
    let at = gradient_centre(part, c);
    let (mut circle, mut reach, mut lengths) = (false, Reach::FarthestCorner, Vec::new());
    for value in part {
        match value {
            CssValue::Keyword(k) => match k.as_str() {
                "at" => break,
                "circle" => circle = true,
                "closest-side" => reach = Reach::ClosestSide,
                "closest-corner" => reach = Reach::ClosestCorner,
                "farthest-side" => reach = Reach::FarthestSide,
                _ => {}
            },
            value => lengths.extend(extent(value, c)),
        }
    }
    match lengths.as_slice() {
        [radius] => {
            circle = true;
            reach = Reach::Exact(*radius, *radius);
        }
        [x, y] => reach = Reach::Exact(*x, *y),
        _ => {}
    }
    GradientForm::Radial { circle, reach, at }
}

fn gradient(name: &str, args: &[CssValue], style: &Style, c: &Context) -> Option<Gradient> {
    let kind = name.trim_start_matches("-webkit-").trim_start_matches("repeating-");
    let is_conic = kind.starts_with("conic");
    let parts: Vec<&[CssValue]> = args.split(|v| *v == CssValue::Comma).collect();
    let head = *parts.first()?;
    let mut form = match kind {
        kind if kind.starts_with("linear") => GradientForm::Linear(180.0),
        _ if is_conic => GradientForm::Conic {
            from: 0.0,
            at: gradient_centre(head, c),
        },
        _ => radial_form(&[], c),
    };
    let is_stop = |part: &[CssValue]| part.iter().any(|v| optional_color(v, style, c).is_some());
    let has_head = !is_stop(head);
    if has_head {
        form = match form {
            GradientForm::Linear(_) => GradientForm::Linear(gradient_line(head, c)?),
            GradientForm::Radial { .. } => radial_form(head, c),
            GradientForm::Conic { at, .. } => GradientForm::Conic {
                from: head.iter().find_map(|v| angle(v, c)).unwrap_or(0.0),
                at,
            },
        };
    }
    let place_of = |v: &CssValue| match v {
        value if is_conic && angle(value, c).is_some() => angle(value, c).map(|a| Extent {
            px: 0.0,
            percent: a / 3.6,
        }),
        value => extent(value, c),
    };
    let mut stops = Vec::new();
    for part in &parts[usize::from(has_head)..] {
        let at: Vec<Extent> = part.iter().filter_map(place_of).collect();
        let Some(color) = part.iter().find_map(|v| optional_color(v, style, c)) else {
            continue;
        };
        stops.push((at.first().copied(), color));
        stops.extend(at.get(1).map(|second| (Some(*second), color)));
    }
    if let [only] = stops.as_slice() {
        stops.push(*only);
    }
    (stops.len() >= 2).then_some(Gradient {
        form,
        repeats: name.contains("repeating-"),
        stops,
    })
}

fn image(value: &CssValue, style: &Style, c: &Context) -> Option<Image> {
    match value {
        CssValue::Url(url) => Some(Image::Url(url.clone())),
        CssValue::Function(name, args) if name.ends_with("gradient") => {
            gradient(name, args, style, c).map(Image::Gradient)
        }
        CssValue::Function(name, args) if name.ends_with("image-set") => args.iter().find_map(|a| image(a, style, c)),
        _ => None,
    }
}

fn images(values: &[CssValue], style: &Style, c: &Context) -> Option<Vec<Image>> {
    let found: Vec<Image> = values.iter().filter_map(|v| image(v, style, c)).collect();
    let is_none = matches!(values, [CssValue::Keyword(k)] if *k == "none");
    (is_none || !found.is_empty()).then_some(found)
}

fn ease(values: &[CssValue], c: &Context) -> Option<Ease> {
    match values.first()? {
        CssValue::Keyword(k) => Some(match k.as_str() {
            "ease" => Ease::EASE,
            "linear" => Ease::Linear,
            "ease-in" => Ease::Curve([0.42, 0.0, 1.0, 1.0]),
            "ease-out" => Ease::Curve([0.0, 0.0, 0.58, 1.0]),
            "ease-in-out" => Ease::Curve([0.42, 0.0, 0.58, 1.0]),
            "step-start" => Ease::Steps(1, true),
            "step-end" => Ease::Steps(1, false),
            _ => return None,
        }),
        CssValue::Function(name, args) => {
            let numbers: Vec<f32> = args.iter().filter_map(|a| number(a, c)).collect();
            let starts = args
                .iter()
                .any(|a| matches!(a, CssValue::Keyword(k) if k.contains("start")));
            match (name.as_str(), numbers.as_slice()) {
                ("cubic-bezier", [a, b, c, d]) => Some(Ease::Curve([a.clamp(0.0, 1.0), *b, c.clamp(0.0, 1.0), *d])),
                ("steps", [count, ..]) => Some(Ease::Steps(count.clamp(1.0, 1000.0) as u32, starts)),
                ("linear", _) => Some(Ease::Linear),
                _ => None,
            }
        }
        _ => None,
    }
}

fn moved(values: &[CssValue]) -> Option<Moved> {
    let [CssValue::Keyword(name)] = values else {
        return None;
    };
    Some(match (name.as_str(), target_of(name)) {
        ("all", _) => Moved::All,
        (_, Some(Target::Longhand(property))) => Moved::Only(property),
        (_, Some(Target::Shorthand(name))) => {
            let parts = expand(&name, &[word("none")]).unwrap_or_default();
            Moved::Several(parts.into_iter().map(|(p, _)| p).collect())
        }
        _ => Moved::Nothing,
    })
}

fn operations(values: &[CssValue], c: &Context) -> Option<Vec<Operation>> {
    let mut out = Vec::new();
    for value in values {
        let CssValue::Function(name, args) = value else {
            continue;
        };
        let args: Vec<&CssValue> = args.iter().filter(|a| **a != CssValue::Comma).collect();
        let shift = |i: usize| args.get(i).and_then(|v| extent(v, c)).unwrap_or(Extent::ZERO);
        let ratio = |i: usize| {
            args.get(i)
                .and_then(|v| measure(v, c))
                .map(|m| m.number + m.percent / 100.0)
        };
        let turn = |i: usize| args.get(i).and_then(|v| angle(v, c)).unwrap_or(0.0);
        out.push(match name.to_ascii_lowercase().as_str() {
            "translate" | "translate3d" => Operation::Shift(shift(0), shift(1)),
            "translatex" => Operation::Shift(shift(0), Extent::ZERO),
            "translatey" => Operation::Shift(Extent::ZERO, shift(0)),
            "scale" | "scale3d" => {
                let x = ratio(0)?;
                Operation::Scale(x, ratio(1).unwrap_or(x))
            }
            "scalex" => Operation::Scale(ratio(0)?, 1.0),
            "scaley" => Operation::Scale(1.0, ratio(0)?),
            "rotate" | "rotatez" => Operation::Turn(turn(0)),
            "rotatex" => Operation::Flip(turn(0), 0.0),
            "rotatey" => Operation::Flip(0.0, turn(0)),
            "skew" => Operation::Skew(turn(0), turn(1)),
            "skewx" => Operation::Skew(turn(0), 0.0),
            "skewy" => Operation::Skew(0.0, turn(0)),
            "matrix" => {
                let all: Vec<f32> = args.iter().filter_map(|v| number(v, c)).collect();
                let mut all = <[f32; 6]>::try_from(all).ok()?;
                (all[4], all[5]) = (all[4] * c.zoom, all[5] * c.zoom);
                Operation::Matrix(all)
            }
            "matrix3d" => {
                let all: Vec<f32> = args.iter().filter_map(|v| number(v, c)).collect();
                let all = <[f32; 16]>::try_from(all).ok()?;
                Operation::Matrix([all[0], all[1], all[4], all[5], all[12] * c.zoom, all[13] * c.zoom])
            }
            "translatez" | "perspective" => continue,
            _ => return None,
        });
    }
    Some(out)
}

fn ink(value: &CssValue, style: &Style, c: &Context) -> Option<Ink> {
    match value {
        CssValue::Url(url) => Some(Ink::Server(url.rsplit('#').next()?.into())),
        CssValue::Keyword(k) => match k.as_str() {
            "none" => Some(Ink::None),
            "currentcolor" | "context-fill" | "context-stroke" => Some(Ink::Current),
            _ => resolve(value, style.color, c.dark).map(Ink::Solid),
        },
        value => resolve(value, style.color, c.dark).map(Ink::Solid),
    }
}

fn user_length(value: &CssValue, c: &Context) -> Option<f32> {
    match value {
        CssValue::Number(n) => Some(*n),
        value => extent(value, c).map(|e| e.of(100.0)),
    }
}

fn share(value: &CssValue, c: &Context) -> Option<f32> {
    let m = measure(value, c)?;
    Some((m.number + m.percent / 100.0).clamp(0.0, 1.0))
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
        CssValue::Math(_) => extent(value, c).map(Breadth::Extent),
        value => Some(match size(value, c)? {
            Size::Fixed(extent) => Breadth::Extent(extent),
            Size::MinContent => Breadth::MinContent,
            Size::MaxContent => Breadth::MaxContent,
            Size::Auto | Size::FitContent | Size::Either(..) => Breadth::Auto,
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

fn families(values: &[CssValue]) -> Rc<[Atom]> {
    let names = values.split(|v| *v == CssValue::Comma).filter_map(|part| match part {
        [CssValue::Text(name)] => Some(Atom::lower(name)),
        words => {
            let words = words.iter().map(|w| match w {
                CssValue::Keyword(k) => Some(k.as_str()),
                _ => None,
            });
            words.collect::<Option<Vec<_>>>().map(|w| Atom::lower(&w.join(" ")))
        }
    });
    names.collect()
}

const MONOSPACE_SIZE: &str = "-hx-monospace";
const MONOSPACE_SCALE: f32 = 13.0 / 16.0;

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
            let found = images(values, style, c)?;
            edit(&mut style.background).images = found;
        }
        Property::BackgroundPositionX => {
            edit(&mut style.background).x = each(values, |v| background_offset(v, c))?;
        }
        Property::BackgroundPositionY => {
            edit(&mut style.background).y = each(values, |v| background_offset(v, c))?;
        }
        Property::BackgroundSize => edit(&mut style.background).size = each(values, |v| background_size(v, c))?,
        Property::BackgroundRepeat => edit(&mut style.background).repeat = each(values, background_repeat)?,
        Property::BackgroundOrigin => {
            let origins = paint_boxes(values);
            if style.background.origins != origins {
                edit(&mut style.background).origins = origins;
            }
        }
        Property::BackgroundClip => {
            let is_text = values.iter().any(|v| matches!(v, CssValue::Keyword(k) if *k == "text"));
            let clips = paint_boxes(values);
            if style.background.clips_text != is_text || style.background.clips != clips {
                let background = edit(&mut style.background);
                (background.clips_text, background.clips) = (is_text, clips);
            }
        }
        Property::MaskImage => {
            let found = images(values, style, c)?;
            edit(&mut style.mask).images = found;
        }
        Property::MaskSize => edit(&mut style.mask).size = each(values, |v| background_size(v, c))?,
        Property::MaskPositionX => edit(&mut style.mask).x = each(values, |v| background_offset(v, c))?,
        Property::MaskPositionY => edit(&mut style.mask).y = each(values, |v| background_offset(v, c))?,
        Property::MaskRepeat => edit(&mut style.mask).repeat = each(values, background_repeat)?,
        Property::FontSize if keyword == MONOSPACE_SIZE => {
            let shrinks = style.only_monospace && !parent.only_monospace;
            style.font_size = parent.font_size * if shrinks { MONOSPACE_SCALE } else { 1.0 };
        }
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
        Property::FontFamily => {
            style.mono = is_mono(values);
            style.only_monospace = matches!(values, [CssValue::Keyword(k)] if k.eq_ignore_ascii_case("monospace"));
            style.families = families(values);
        }
        Property::FontStretch => {
            style.stretch = match keyword {
                "ultra-condensed" => 50.0,
                "extra-condensed" => 62.5,
                "condensed" => 75.0,
                "semi-condensed" => 87.5,
                "normal" => 100.0,
                "semi-expanded" => 112.5,
                "expanded" => 125.0,
                "extra-expanded" => 150.0,
                "ultra-expanded" => 200.0,
                _ => measure(first, c)?.percent.clamp(10.0, 1000.0),
            }
        }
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
        Property::FlexBasis => {
            style.flex_basis = match first {
                CssValue::Percent(0.0) => Size::NONE_OF_WHOLE,
                value => size(value, c)?,
            }
        }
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
        Property::GridTemplateColumns => {
            style.grid_columns = tracks(values, c)?;
            style.subgrid_columns = values
                .iter()
                .any(|v| matches!(v, CssValue::Keyword(k) if k.as_str() == "subgrid"));
        }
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
        Property::Transform => edit(&mut style.transform).operations = operations(values, c)?,
        Property::Translate => {
            let at = |i: usize| values.get(i).map_or(Some(Extent::ZERO), |v| extent(v, c));
            edit(&mut style.transform).shift = match keyword {
                "none" => (Extent::ZERO, Extent::ZERO),
                _ => (at(0)?, at(1)?),
            }
        }
        Property::Rotate => {
            edit(&mut style.transform).turn = match keyword {
                "none" => 0.0,
                _ => values.iter().find_map(|v| angle(v, c))?,
            }
        }
        Property::Scale => {
            let at = |i: usize| {
                values
                    .get(i)
                    .and_then(|v| measure(v, c))
                    .map(|m| m.number + m.percent / 100.0)
            };
            edit(&mut style.transform).scale = match keyword {
                "none" => (1.0, 1.0),
                _ => (at(0)?, at(1).or(at(0))?),
            }
        }
        Property::TransformOrigin => {
            edit(&mut style.transform).origin = place(&values[..values.len().min(2)], c)?;
        }
        Property::Filter => {
            let blurs = values.iter().filter_map(|v| match v {
                CssValue::Function(name, args) if *name == "blur" => args.first().map_or(Some(0.0), |a| length(a, c)),
                _ => None,
            });
            style.blur = blurs.sum::<f32>().max(0.0);
        }
        Property::ContainerType => {
            style.is_container = values
                .iter()
                .any(|v| matches!(v, CssValue::Keyword(k) if matches!(k.as_str(), "inline-size" | "size")));
        }
        Property::Zoom => {
            let own = match keyword {
                "normal" | "reset" => 1.0,
                _ => measure(first, c).map(|m| m.number + m.percent / 100.0)?,
            };
            style.zoom = (parent.zoom * own).clamp(0.1, 10.0);
        }
        Property::ObjectPosition => style.object_place = place(values, c)?,
        Property::TextDecorationThickness => {
            style.decoration_thickness = match keyword {
                "auto" | "from-font" => None,
                _ => Some(extent(first, c)?.of(style.font_size)),
            }
        }
        Property::TextUnderlineOffset => {
            style.underline_offset = match keyword {
                "auto" => None,
                _ => Some(extent(first, c)?.of(style.font_size)),
            }
        }
        Property::TextShadow => {
            let parts = values.split(|v| *v == CssValue::Comma);
            style.text_shadow = parts.filter_map(|p| shadow(p, style, c)).collect();
        }
        Property::TextWrap => {
            style.balanced = keyword == "balance";
            match keyword {
                "nowrap" => style.white_space = WhiteSpace::NoWrap,
                "wrap" if style.white_space == WhiteSpace::NoWrap => style.white_space = WhiteSpace::Normal,
                _ => {}
            }
        }
        Property::OutlineWidth => style.outline.width = border_width(first, c)?,
        Property::OutlineStyle => {
            style.outline.style = match keyword {
                "auto" => LineStyle::Solid,
                name => LineStyle::named(name)?,
            }
        }
        Property::OutlineColor => style.outline.color = optional_color(first, style, c)?,
        Property::OutlineOffset => style.outline.offset = length(first, c)?,
        Property::Stroke => {
            let stroke = ink(first, style, c)?;
            edit(&mut style.drawing).stroke = stroke;
        }
        Property::StrokeWidth => edit(&mut style.drawing).width = user_length(first, c)?.max(0.0),
        Property::FillOpacity => edit(&mut style.drawing).fill_opacity = share(first, c)?,
        Property::StrokeOpacity => edit(&mut style.drawing).stroke_opacity = share(first, c)?,
        Property::FillRule => edit(&mut style.drawing).even_odd = keyword == "evenodd",
        Property::StrokeLinecap => {
            edit(&mut style.drawing).cap = match keyword {
                "round" => LineEnd::Round,
                "square" => LineEnd::Square,
                _ => LineEnd::Butt,
            }
        }
        Property::StrokeLinejoin => {
            edit(&mut style.drawing).join = match keyword {
                "round" => LineJoin::Round,
                "bevel" => LineJoin::Bevel,
                _ => LineJoin::Miter,
            }
        }
        Property::StrokeDasharray => {
            let dashes = values.iter().filter(|v| **v != CssValue::Comma);
            edit(&mut style.drawing).dashes = match keyword {
                "none" => Vec::new(),
                _ => dashes.map(|v| user_length(v, c)).collect::<Option<_>>()?,
            }
        }
        Property::StrokeDashoffset => edit(&mut style.drawing).dash_offset = user_length(first, c)?,
        Property::TextAnchor => {
            edit(&mut style.drawing).anchor = match keyword {
                "middle" => 0.5,
                "end" => 1.0,
                _ => 0.0,
            }
        }
        Property::VectorEffect => edit(&mut style.drawing).keeps_width = keyword == "non-scaling-stroke",
        Property::StopColor => {
            let stop = ink(first, style, c)?;
            edit(&mut style.drawing).stop = stop;
        }
        Property::StopOpacity => edit(&mut style.drawing).stop_opacity = share(first, c)?,
        Property::TransitionProperty => edit(&mut style.motion).moved = each(values, moved)?,
        Property::TransitionDuration => edit(&mut style.motion).durations = each(values, |v| quantity(v.first()?, c))?,
        Property::TransitionDelay => edit(&mut style.motion).delays = each(values, |v| quantity(v.first()?, c))?,
        Property::TransitionTimingFunction => edit(&mut style.motion).eases = each(values, |v| ease(v, c))?,
        Property::AnimationName => {
            let names = each(values, |v| match v.first()? {
                CssValue::Keyword(name) => Some(*name),
                CssValue::Text(name) => Some(Atom::new(name)),
                _ => None,
            })?;
            edit(&mut style.motion).names = names.into_iter().filter(|n| *n != "none").collect();
        }
        Property::AnimationDuration => {
            edit(&mut style.motion).lengths = each(values, |v| match v.first()? {
                CssValue::Keyword(_) => Some(0.0),
                value => quantity(value, c),
            })?;
        }
        Property::AnimationDelay => edit(&mut style.motion).waits = each(values, |v| quantity(v.first()?, c))?,
        Property::AnimationTimingFunction => edit(&mut style.motion).curves = each(values, |v| ease(v, c))?,
        Property::AnimationIterationCount => {
            edit(&mut style.motion).counts = each(values, |v| match v.first()? {
                CssValue::Keyword(k) if *k == "infinite" => Some(f32::INFINITY),
                value => number(value, c),
            })?;
        }
        Property::AnimationDirection => {
            edit(&mut style.motion).directions = each(values, |v| match v.first()? {
                CssValue::Keyword(k) => Some((k.contains("reverse"), k.starts_with("alternate"))),
                _ => None,
            })?;
        }
        Property::AnimationFillMode => {
            edit(&mut style.motion).fills = each(values, |v| match v.first()? {
                CssValue::Keyword(k) => Some((
                    matches!(k.as_str(), "backwards" | "both"),
                    matches!(k.as_str(), "forwards" | "both"),
                )),
                _ => None,
            })?;
        }
        Property::AnimationPlayState => {
            edit(&mut style.motion).paused = each(values, |v| {
                Some(matches!(v.first()?, CssValue::Keyword(k) if *k == "paused"))
            })?;
        }
        Property::AnimationTimeline => {
            let is_scrolled = !matches!(keyword, "auto" | "none") || matches!(first, CssValue::Function(..));
            edit(&mut style.motion).is_scrolled = is_scrolled;
        }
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
        Property::Fill => {
            let fill = ink(first, style, c)?;
            edit(&mut style.drawing).fill = fill;
        }
        Property::Appearance => style.bare = keyword == "none",
        Property::Isolation => style.isolated = keyword == "isolate",
        Property::ScrollSnapType => style.snaps = matches!(keyword, "y" | "block" | "both"),
        Property::ScrollSnapAlign => style.snap_align = SnapAlign::named(keyword)?,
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

pub fn ease_from_text(text: &str) -> Option<Ease> {
    let values = super::value::parse_values(&super::tokenize(text))?;
    ease(&values, &Context::plain((0.0, 0.0), false))
}
