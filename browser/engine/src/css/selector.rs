use super::token::Token;
use crate::atom::Atom;
use crate::dom::{Content, Document, Element, NodeId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
    Next,
    Later,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PseudoElement {
    Before,
    After,
    Placeholder,
    Backdrop,
    Marker,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Present,
    Equal,
    Word,
    Dash,
    Start,
    End,
    Part,
}

#[derive(Clone, Debug)]
pub enum Simple {
    Tag(Atom),
    Id(Atom),
    Class(Atom),
    Attribute {
        name: Atom,
        operator: Operator,
        value: Box<str>,
        loose: bool,
    },
    Is(Vec<Selector>),
    Not(Vec<Selector>),
    Has(Vec<(Combinator, Selector)>),
    Nth {
        step: i32,
        offset: i32,
        from_end: bool,
        of_type: bool,
    },
    Root,
    Empty,
    Link,
    Hover,
    Active,
    Focus,
    FocusWithin,
    Checked,
    Disabled,
    Enabled,
    Required,
    PlaceholderShown,
    PopoverOpen,
    Modal,
    Target,
    Defined,
    Always,
    Host(Vec<Selector>),
    HostContext(Vec<Selector>),
    Scope,
    Lang(Box<str>),
    Never,
}

#[derive(Clone, Debug)]
pub struct Selector {
    pub compounds: Vec<(Combinator, Vec<Simple>)>,
    pub specificity: u32,
    pub pseudo: Option<PseudoElement>,
    pub reach: Option<Reach>,
}

#[derive(Clone, Debug)]
pub enum Reach {
    Slotted(Vec<Selector>),
    Part(Vec<Box<str>>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ElementState {
    pub hovered: Option<NodeId>,
    pub pressed: Option<NodeId>,
    pub focused: Option<NodeId>,
    pub target: Option<NodeId>,
    pub scope: Option<NodeId>,
}

const ID: u32 = 1 << 20;
const CLASS: u32 = 1 << 10;
const MAX_DEPTH: usize = 12;

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    parent: Option<&'a [Selector]>,
    depth: usize,
    reach: Option<Reach>,
}

fn split_commas(tokens: &[Token]) -> Vec<&[Token]> {
    let (mut parts, mut start, mut level) = (Vec::new(), 0, 0);
    for (i, token) in tokens.iter().enumerate() {
        match token {
            Token::Function(_) | Token::Open(_) => level += 1,
            Token::Close(_) => level -= 1,
            Token::Comma if level == 0 => {
                parts.push(&tokens[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&tokens[start..]);
    parts
}

fn nth(tokens: &[Token]) -> Option<(i32, i32)> {
    let mut text = String::new();
    for token in tokens {
        match token {
            Token::Space => {}
            Token::Ident(name) if &**name == "of" => break,
            Token::Ident(name) => text.push_str(name),
            Token::Number(n) => {
                if *n >= 0.0 && text.ends_with('n') {
                    text.push('+');
                }
                text.push_str(&n.to_string());
            }
            Token::Dimension(n, unit) => {
                text.push_str(&n.to_string());
                text.push_str(unit);
            }
            Token::Delim(c) => text.push(*c),
            _ => return None,
        }
    }
    let text = text.to_ascii_lowercase();
    match text.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    match text.split_once('n') {
        None => text.parse().ok().map(|offset| (0, offset)),
        Some((step, offset)) => {
            let step = match step {
                "" | "+" => 1,
                "-" => -1,
                step => step.parse().ok()?,
            };
            let offset = match offset.trim_start_matches("+-").trim_start_matches('+') {
                "" => 0,
                _ if offset.starts_with("+-") => offset[1..].parse().ok()?,
                offset => offset.parse().ok()?,
            };
            Some((step, offset))
        }
    }
}

pub fn parse_list(tokens: &[Token], parent: Option<&[Selector]>, depth: usize) -> Option<Vec<Selector>> {
    if depth > MAX_DEPTH {
        return None;
    }
    split_commas(tokens)
        .into_iter()
        .map(|tokens| {
            Parser {
                tokens,
                at: 0,
                parent,
                depth,
                reach: None,
            }
            .selector()
        })
        .collect()
}

fn forgiving(tokens: &[Token], parent: Option<&[Selector]>, depth: usize) -> Vec<Selector> {
    split_commas(tokens)
        .into_iter()
        .filter_map(|part| parse_list(part, parent, depth))
        .flatten()
        .collect()
}

fn highest(list: &[Selector]) -> u32 {
    list.iter().map(|s| s.specificity).max().unwrap_or(0)
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.at)
    }

    fn skip_spaces(&mut self) -> bool {
        let start = self.at;
        while self.peek() == Some(&Token::Space) {
            self.at += 1;
        }
        self.at > start
    }

    fn combinator(&mut self) -> Option<Combinator> {
        let spaced = self.skip_spaces();
        let found = match self.peek()? {
            Token::Delim('>') => Combinator::Child,
            Token::Delim('+') => Combinator::Next,
            Token::Delim('~') => Combinator::Later,
            _ => return spaced.then_some(Combinator::Descendant),
        };
        self.at += 1;
        self.skip_spaces();
        Some(found)
    }

    fn selector(mut self) -> Option<Selector> {
        let mut compounds = Vec::new();
        let (mut specificity, mut pseudo) = (0, None);
        let mut combinator = Combinator::Descendant;
        self.skip_spaces();
        let nests = self.tokens.contains(&Token::Delim('&'));
        if let Some(parent) = self.parent
            && !nests
        {
            combinator = match self.peek()? {
                Token::Delim('>' | '+' | '~') => self.combinator()?,
                _ => Combinator::Descendant,
            };
            compounds.push((Combinator::Descendant, vec![Simple::Is(parent.to_vec())]));
            specificity += highest(parent);
        }
        loop {
            let mut simples = Vec::new();
            while let Some((simple, weight)) = self.simple(&mut pseudo) {
                specificity += weight;
                simples.extend(simple);
            }
            if simples.is_empty() && pseudo.is_none() && self.reach.is_none() && !self.consumed_universal() {
                return None;
            }
            compounds.push((combinator, simples));
            match self.combinator() {
                Some(next) if self.peek().is_some() => combinator = next,
                _ => break,
            }
        }
        if self.peek().is_some() {
            return None;
        }
        for i in 0..compounds.len() {
            compounds[i].0 = compounds.get(i + 1).map_or(Combinator::Descendant, |c| c.0);
        }
        compounds.reverse();
        Some(Selector {
            compounds,
            specificity,
            pseudo,
            reach: self.reach,
        })
    }

    fn consumed_universal(&self) -> bool {
        self.at > 0 && matches!(self.tokens[self.at - 1], Token::Delim('*'))
    }

    fn arguments(&mut self) -> &'a [Token] {
        let start = self.at;
        let mut depth = 1;
        while let Some(token) = self.peek() {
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
        &self.tokens[start..]
    }

    fn simple(&mut self, pseudo: &mut Option<PseudoElement>) -> Option<(Option<Simple>, u32)> {
        let start = self.at;
        let token = self.peek()?;
        self.at += 1;
        let found = match token {
            Token::Ident(name) => Some((Some(Simple::Tag(Atom::lower(name))), 1)),
            Token::Hash(name) => Some((Some(Simple::Id(Atom::new(name))), ID)),
            Token::Delim('*') => Some((None, 0)),
            Token::Delim('&') => Some(match self.parent {
                Some(parent) => (Some(Simple::Is(parent.to_vec())), highest(parent)),
                None => (Some(Simple::Scope), CLASS),
            }),
            Token::Delim('.') => match self.peek() {
                Some(Token::Ident(name)) => {
                    self.at += 1;
                    Some((Some(Simple::Class(Atom::new(name))), CLASS))
                }
                _ => None,
            },
            Token::Open('[') => {
                let arguments = self.arguments();
                attribute(arguments).map(|a| (Some(a), CLASS))
            }
            Token::Colon => self.pseudo(pseudo),
            _ => None,
        };
        if found.is_none() {
            self.at = start;
        }
        found
    }

    fn pseudo(&mut self, pseudo: &mut Option<PseudoElement>) -> Option<(Option<Simple>, u32)> {
        let double = self.peek() == Some(&Token::Colon);
        self.at += usize::from(double);
        let token = self.peek()?;
        self.at += 1;
        let name = match token {
            Token::Ident(name) | Token::Function(name) => name.to_ascii_lowercase(),
            _ => return None,
        };
        let arguments = match token {
            Token::Function(_) => self.arguments(),
            _ => &[],
        };
        let element = match name.as_str() {
            "before" => Some(PseudoElement::Before),
            "after" => Some(PseudoElement::After),
            "placeholder" | "-webkit-input-placeholder" | "-moz-placeholder" => Some(PseudoElement::Placeholder),
            "backdrop" => Some(PseudoElement::Backdrop),
            "marker" | "-webkit-details-marker" => Some(PseudoElement::Marker),
            "slotted" => {
                let list = parse_list(arguments, None, self.depth + 1)?;
                let weight = highest(&list);
                self.reach = Some(Reach::Slotted(list));
                return Some((None, weight + 1));
            }
            "part" => {
                let names = arguments.iter().filter_map(|t| match t {
                    Token::Ident(name) => Some((&**name).into()),
                    _ => None,
                });
                self.reach = Some(Reach::Part(names.collect()));
                return Some((None, 1));
            }
            _ if double => Some(PseudoElement::Other),
            _ => None,
        };
        if element.is_some() {
            *pseudo = element;
            return Some((None, 1));
        }
        let depth = self.depth + 1;
        let position = |from_end, of_type| {
            nth(arguments).map(|(step, offset)| {
                let simple = Simple::Nth {
                    step,
                    offset,
                    from_end,
                    of_type,
                };
                (Some(simple), CLASS)
            })
        };
        let edge = |from_end, of_type| Simple::Nth {
            step: 0,
            offset: 1,
            from_end,
            of_type,
        };
        let simple = match name.as_str() {
            "is" | "matches" | "-webkit-any" | "where" => {
                let list = forgiving(arguments, self.parent, depth);
                let weight = if name == "where" { 0 } else { highest(&list) };
                return Some((Some(Simple::Is(list)), weight));
            }
            "not" => {
                let list = parse_list(arguments, None, depth)?;
                let weight = highest(&list);
                return Some((Some(Simple::Not(list)), weight));
            }
            "has" => {
                let mut list = Vec::new();
                for tokens in split_commas(arguments) {
                    let mut inner = Parser {
                        tokens,
                        at: 0,
                        parent: None,
                        depth,
                        reach: None,
                    };
                    inner.skip_spaces();
                    let combinator = match inner.peek()? {
                        Token::Delim('>' | '+' | '~') => inner.combinator()?,
                        _ => Combinator::Descendant,
                    };
                    let rest = &tokens[inner.at..];
                    list.push((combinator, parse_list(rest, None, depth)?.pop()?));
                }
                let weight = list.iter().map(|(_, s)| s.specificity).max().unwrap_or(0);
                return Some((Some(Simple::Has(list)), weight));
            }
            "nth-child" => return position(false, false),
            "nth-last-child" => return position(true, false),
            "nth-of-type" => return position(false, true),
            "nth-last-of-type" => return position(true, true),
            "only-child" => {
                let single = Simple::Not(vec![Selector {
                    compounds: vec![(Combinator::Descendant, vec![edge(true, false)])],
                    specificity: 0,
                    pseudo: None,
                    reach: None,
                }]);
                let last = Selector {
                    compounds: vec![(Combinator::Descendant, vec![single])],
                    specificity: 0,
                    pseudo: None,
                    reach: None,
                };
                let first = Selector {
                    compounds: vec![(
                        Combinator::Descendant,
                        vec![Simple::Not(vec![Selector {
                            compounds: vec![(Combinator::Descendant, vec![edge(false, false)])],
                            specificity: 0,
                            pseudo: None,
                            reach: None,
                        }])],
                    )],
                    specificity: 0,
                    pseudo: None,
                    reach: None,
                };
                Simple::Not(vec![last, first])
            }
            "first-child" => edge(false, false),
            "last-child" => edge(true, false),
            "first-of-type" => edge(false, true),
            "last-of-type" => edge(true, true),
            "root" => Simple::Root,
            "scope" => Simple::Scope,
            "host" | "host-context" => {
                let list = match arguments.is_empty() {
                    true => Vec::new(),
                    false => parse_list(arguments, None, depth)?,
                };
                let weight = CLASS + highest(&list);
                let simple = match name.as_str() {
                    "host" => Simple::Host(list),
                    _ => Simple::HostContext(list),
                };
                return Some((Some(simple), weight));
            }
            "empty" => Simple::Empty,
            "link" | "any-link" => Simple::Link,
            "visited" => Simple::Never,
            "hover" => Simple::Hover,
            "active" => Simple::Active,
            "focus" | "focus-visible" => Simple::Focus,
            "focus-within" => Simple::FocusWithin,
            "checked" => Simple::Checked,
            "disabled" => Simple::Disabled,
            "enabled" => Simple::Enabled,
            "required" => Simple::Required,
            "placeholder-shown" => Simple::PlaceholderShown,
            "target" => Simple::Target,
            "popover-open" => Simple::PopoverOpen,
            "modal" => Simple::Modal,
            "defined" => Simple::Defined,
            "read-write" | "valid" | "optional" => Simple::Always,
            "lang" => match arguments.first() {
                Some(Token::Ident(lang) | Token::Text(lang)) => Simple::Lang(lang.to_ascii_lowercase().into()),
                _ => return None,
            },
            "dir" => match arguments.first() {
                Some(Token::Ident(way)) if way.eq_ignore_ascii_case("ltr") => Simple::Always,
                Some(Token::Ident(_)) => Simple::Never,
                _ => return None,
            },
            "indeterminate" | "invalid" | "user-invalid" | "fullscreen" | "open" | "autofill" | "-webkit-autofill"
            | "default" | "read-only" | "out-of-range" | "in-range" | "current" | "past" | "future" | "playing"
            | "paused" | "state" | "picture-in-picture" => Simple::Never,
            _ => return None,
        };
        Some((Some(simple), CLASS))
    }
}

fn attribute(tokens: &[Token]) -> Option<Simple> {
    let tokens: Vec<&Token> = tokens.iter().filter(|t| **t != Token::Space).collect();
    let (Token::Ident(name), rest) = (*tokens.first()?, &tokens[1..]) else {
        return None;
    };
    let name = Atom::lower(name);
    let (operator, rest) = match rest {
        [] => {
            return Some(Simple::Attribute {
                name,
                operator: Operator::Present,
                value: "".into(),
                loose: false,
            });
        }
        [Token::Delim('='), rest @ ..] => (Operator::Equal, rest),
        [Token::Delim(c), Token::Delim('='), rest @ ..] => {
            let operator = match c {
                '~' => Operator::Word,
                '|' => Operator::Dash,
                '^' => Operator::Start,
                '$' => Operator::End,
                '*' => Operator::Part,
                _ => return None,
            };
            (operator, rest)
        }
        _ => return None,
    };
    let value: Box<str> = match rest.first()? {
        Token::Ident(v) | Token::Text(v) => (&**v).into(),
        Token::Number(n) => n.to_string().into(),
        _ => return None,
    };
    let flag = matches!(rest.get(1), Some(Token::Ident(f)) if f.eq_ignore_ascii_case("i"));
    Some(Simple::Attribute {
        name,
        operator,
        value,
        loose: flag || matches!(name.as_str(), "type" | "dir" | "lang" | "rel" | "method" | "align"),
    })
}

fn attribute_matches(actual: &str, operator: Operator, wanted: &str) -> bool {
    match operator {
        Operator::Present => true,
        Operator::Equal => actual == wanted,
        Operator::Word => !wanted.is_empty() && actual.split_ascii_whitespace().any(|w| w == wanted),
        Operator::Dash => actual
            .strip_prefix(wanted)
            .is_some_and(|r| r.is_empty() || r.starts_with('-')),
        Operator::Start => !wanted.is_empty() && actual.starts_with(wanted),
        Operator::End => !wanted.is_empty() && actual.ends_with(wanted),
        Operator::Part => !wanted.is_empty() && actual.contains(wanted),
    }
}

fn position(document: &Document, id: NodeId, from_end: bool, tag: Option<Atom>) -> i32 {
    let step = |n: NodeId| match from_end {
        true => document.node(n).next,
        false => document.node(n).previous,
    };
    let others = std::iter::successors(step(id), |n| step(*n));
    let counted = others.filter(|n| document.element(*n).is_some_and(|e| tag.is_none_or(|tag| e.tag == tag)));
    counted.count() as i32 + 1
}

fn is_focus_shown(element: &Element) -> bool {
    matches!(element.tag.as_str(), "input" | "textarea" | "select" | "button" | "a")
}

fn simple_matches(document: &Document, id: NodeId, element: &Element, simple: &Simple, state: &ElementState) -> bool {
    let holds = |node: Option<NodeId>| node.is_some_and(|n| document.flat_contains(id, n));
    let can_disable = matches!(
        element.tag.as_str(),
        "input" | "button" | "select" | "textarea" | "option" | "optgroup" | "fieldset"
    );
    match simple {
        Simple::Tag(tag) => element.tag == *tag,
        Simple::Id(wanted) => element.id == Some(*wanted),
        Simple::Class(class) => element.classes.contains(class),
        Simple::Attribute {
            name,
            operator,
            value,
            loose,
        } => {
            let Some((_, actual)) = element.attributes.iter().find(|(n, _)| n == name) else {
                return false;
            };
            match loose {
                true => attribute_matches(&actual.to_ascii_lowercase(), *operator, &value.to_ascii_lowercase()),
                false => attribute_matches(actual, *operator, value),
            }
        }
        Simple::Is(list) => list.iter().any(|s| matches(document, id, s, state)),
        Simple::Not(list) => !list.iter().any(|s| matches(document, id, s, state)),
        Simple::Has(list) => list.iter().any(|(combinator, s)| match combinator {
            Combinator::Descendant => document
                .descendants(id)
                .any(|d| document.element(d).is_some() && matches(document, d, s, state)),
            Combinator::Child => document.child_elements(id).any(|d| matches(document, d, s, state)),
            Combinator::Next => next_elements(document, id)
                .next()
                .is_some_and(|d| matches(document, d, s, state)),
            Combinator::Later => next_elements(document, id).any(|d| matches(document, d, s, state)),
        }),
        Simple::Nth {
            step,
            offset,
            from_end,
            of_type,
        } => {
            let at = position(document, id, *from_end, of_type.then_some(element.tag)) - offset;
            match step {
                0 => at == 0,
                step => at % step == 0 && at / step >= 0,
            }
        }
        Simple::Root => document.root_element() == Some(id) || heads_a_parsed_document(document, id),
        Simple::Scope => state.scope.or_else(|| document.root_element()) == Some(id),
        Simple::Empty => document
            .children(id)
            .all(|c| matches!(document.node(c).content, Content::Comment(_))),
        Simple::Link => matches!(element.tag.as_str(), "a" | "area") && element.has("href"),
        Simple::Hover => holds(state.hovered),
        Simple::Active => holds(state.pressed),
        Simple::Focus => state.focused == Some(id) && is_focus_shown(element),
        Simple::FocusWithin => holds(state.focused),
        Simple::Checked => match element.tag.as_str() {
            "option" => element.has("selected"),
            "input" => element.control.checked.unwrap_or_else(|| element.has("checked")),
            _ => false,
        },
        Simple::Disabled => can_disable && element.has("disabled"),
        Simple::Enabled => can_disable && !element.has("disabled"),
        Simple::Required => element.has("required"),
        Simple::PlaceholderShown => {
            let value = element.control.value.as_deref().or(element.get("value"));
            element.has("placeholder") && value.unwrap_or("").is_empty()
        }
        Simple::Target => state.target == Some(id),
        Simple::PopoverOpen => element.control.shown && element.has("popover"),
        Simple::Modal => element.is_modal(),
        Simple::Defined => document.is_defined(element),
        Simple::Always => true,
        Simple::Host(_) | Simple::HostContext(_) => false,
        Simple::Lang(wanted) => {
            let lang = document.ancestors(id).find_map(|a| document.attribute(a, "lang"));
            lang.is_some_and(|l| attribute_matches(&l.to_ascii_lowercase(), Operator::Dash, wanted))
        }
        Simple::Never => false,
    }
}

fn heads_a_parsed_document(document: &Document, id: NodeId) -> bool {
    document.parent(id).is_some_and(|parent| {
        matches!(document.node(parent).content, Content::Fragment)
            && document.parent(parent).is_none()
            && document.child_elements(parent).next() == Some(id)
    })
}

fn next_elements(document: &Document, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::successors(document.node(id).next, |n| document.node(*n).next).filter(|n| document.element(*n).is_some())
}

fn previous_elements(document: &Document, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::successors(document.node(id).previous, |n| document.node(*n).previous)
        .filter(|n| document.element(*n).is_some())
}

fn matches_from(document: &Document, id: NodeId, selector: &Selector, index: usize, state: &ElementState) -> bool {
    let Some(element) = document.element(id) else {
        return false;
    };
    let (_, simples) = &selector.compounds[index];
    if !simples.iter().all(|s| simple_matches(document, id, element, s, state)) {
        return false;
    }
    let Some((combinator, _)) = selector.compounds.get(index + 1) else {
        return true;
    };
    let next = index + 1;
    match combinator {
        Combinator::Child => document.parent(id).is_some_and(|p| match document.host(p) {
            Some(host) => host_fits(document, host, selector, next, state),
            None => matches_from(document, p, selector, next, state),
        }),
        Combinator::Descendant => document.ancestors(id).skip(1).any(|a| match document.host(a) {
            Some(host) => host_fits(document, host, selector, next, state),
            None => matches_from(document, a, selector, next, state),
        }),
        Combinator::Next => previous_elements(document, id)
            .next()
            .is_some_and(|p| matches_from(document, p, selector, next, state)),
        Combinator::Later => previous_elements(document, id).any(|p| matches_from(document, p, selector, next, state)),
    }
}

fn names_host(simples: &[Simple]) -> bool {
    simples.iter().any(|s| match s {
        Simple::Host(_) | Simple::HostContext(_) => true,
        Simple::Is(list) => list.iter().any(Selector::is_for_host),
        _ => false,
    })
}

fn host_fits(document: &Document, host: NodeId, selector: &Selector, index: usize, state: &ElementState) -> bool {
    let Some(element) = document.element(host) else {
        return false;
    };
    let (_, simples) = &selector.compounds[index];
    let holds = |s: &Simple| match s {
        Simple::Host(list) => list.is_empty() || list.iter().any(|s| matches(document, host, s, state)),
        Simple::HostContext(list) => document
            .composed_ancestors(host)
            .any(|a| list.iter().any(|s| matches(document, a, s, state))),
        Simple::Is(list) if names_host(simples) => list.iter().any(|s| host_fits(document, host, s, 0, state)),
        s => simple_matches(document, host, element, s, state),
    };
    index + 1 == selector.compounds.len() && names_host(simples) && simples.iter().all(holds)
}

pub fn matches_host(document: &Document, host: NodeId, selector: &Selector, state: &ElementState) -> bool {
    host_fits(document, host, selector, 0, state)
}

pub fn matches_slotted(document: &Document, id: NodeId, selector: &Selector, state: &ElementState) -> bool {
    let Some(Reach::Slotted(list)) = &selector.reach else {
        return false;
    };
    let slot = document.assigned_slot(id);
    slot.is_some_and(|slot| {
        list.iter().any(|s| matches(document, id, s, state)) && matches(document, slot, selector, state)
    })
}

pub fn matches_part(document: &Document, id: NodeId, host: NodeId, selector: &Selector, state: &ElementState) -> bool {
    let Some(Reach::Part(names)) = &selector.reach else {
        return false;
    };
    let parts = document.attribute(id, "part").unwrap_or("");
    let has = |name: &str| parts.split_ascii_whitespace().any(|p| p == name);
    let is_named = !names.is_empty() && names.iter().all(|n| has(n));
    is_named && (matches(document, host, selector, state) || matches_host(document, host, selector, state))
}

pub fn fits(document: &Document, id: NodeId, compound: &[Simple], state: &ElementState) -> bool {
    let element = document.element(id);
    element.is_some_and(|e| compound.iter().all(|s| simple_matches(document, id, e, s, state)))
}

pub fn matches(document: &Document, id: NodeId, selector: &Selector, state: &ElementState) -> bool {
    matches_from(document, id, selector, 0, state)
}

fn uses(simples: &[Simple], wanted: &dyn Fn(&Simple) -> bool) -> bool {
    simples.iter().any(|s| {
        wanted(s)
            || match s {
                Simple::Is(list) | Simple::Not(list) | Simple::Host(list) | Simple::HostContext(list) => {
                    list.iter().any(|s| s.uses(wanted))
                }
                Simple::Has(list) => list.iter().any(|(_, s)| s.uses(wanted)),
                _ => false,
            }
    })
}

impl Selector {
    pub fn is_for_host(&self) -> bool {
        self.reach.is_none() && names_host(&self.compounds[0].1)
    }

    pub fn uses(&self, wanted: &dyn Fn(&Simple) -> bool) -> bool {
        let reaches = match &self.reach {
            Some(Reach::Slotted(list)) => list.iter().any(|s| s.uses(wanted)),
            _ => false,
        };
        reaches || self.compounds.iter().any(|(_, simples)| uses(simples, wanted))
    }
}
