use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use hxdraw::Color;

use crate::css::{self, Combinator, Compound, Declaration, Pseudo, Selector};
use crate::style::Style;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State(u8);

impl State {
    pub const HOVER: Self = Self(1);
    pub const ACTIVE: Self = Self(2);
    pub const FOCUS: Self = Self(4);
    pub const FOCUS_VISIBLE: Self = Self(8);
    pub const DISABLED: Self = Self(16);
    pub const CHECKED: Self = Self(32);
    pub const BACKDROP: Self = Self(64);

    pub const fn empty() -> Self {
        Self(0)
    }

    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn with(self, other: Self, on: bool) -> Self {
        match on {
            true => Self(self.0 | other.0),
            false => Self(self.0 & !other.0),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Element<'a> {
    pub tag: &'a str,
    pub id: Option<&'a str>,
    pub classes: &'a [&'a str],
    pub state: State,
}

fn pseudo_matches(pseudo: Pseudo, element: &Element, is_root: bool) -> bool {
    let state = element.state;
    match pseudo {
        Pseudo::Hover => state.contains(State::HOVER),
        Pseudo::Active => state.contains(State::ACTIVE),
        Pseudo::Focus => state.contains(State::FOCUS),
        Pseudo::FocusVisible => state.contains(State::FOCUS_VISIBLE),
        Pseudo::Disabled => state.contains(State::DISABLED),
        Pseudo::Checked => state.contains(State::CHECKED),
        Pseudo::Backdrop => state.contains(State::BACKDROP),
        Pseudo::Root => is_root,
    }
}

fn compound_matches(compound: &Compound, path: &[Element], index: usize) -> bool {
    let element = &path[index];
    compound.tag.as_deref().is_none_or(|t| t == element.tag)
        && compound.id.as_deref().is_none_or(|id| Some(id) == element.id)
        && compound.classes.iter().all(|c| element.classes.contains(&c.as_str()))
        && compound.pseudos.iter().all(|&p| pseudo_matches(p, element, index == 0))
}

fn ancestors_match(rest: &[(Combinator, Compound)], path: &[Element], index: usize) -> bool {
    let Some(((combinator, compound), further)) = rest.split_first() else {
        return true;
    };
    match combinator {
        Combinator::Child => {
            index > 0 && compound_matches(compound, path, index - 1) && ancestors_match(further, path, index - 1)
        }
        Combinator::Descendant => (0..index)
            .rev()
            .any(|i| compound_matches(compound, path, i) && ancestors_match(further, path, i)),
    }
}

pub fn matches(selector: &Selector, path: &[Element]) -> bool {
    match path.len().checked_sub(1) {
        Some(subject) => {
            compound_matches(&selector.subject, path, subject) && ancestors_match(&selector.ancestors, path, subject)
        }
        None => false,
    }
}

struct Entry {
    selector: Selector,
    specificity: u32,
    declarations: Rc<Vec<Declaration>>,
}

#[derive(Default)]
pub struct Theme {
    entries: Vec<Entry>,
    icons: Vec<(String, String)>,
}

const PERCENT: u32 = 100;
const SCALE_RANGE: core::ops::RangeInclusive<u32> = 50..=200;

fn percent(style: &Style, name: &str) -> Option<u32> {
    let value = style.variables.get(name)?;
    let number = value.trim().trim_end_matches('%').parse::<u32>().ok()?;
    Some(number.clamp(*SCALE_RANGE.start(), *SCALE_RANGE.end()))
}

fn scaled(value: u32, by: u32) -> u32 {
    (u64::from(value) * u64::from(by) / u64::from(PERCENT)) as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeError {
    Unreadable,
    TooDeep,
}

const RGB_MASK: u32 = 0x00ff_ffff;
const IMPORT_DEPTH: usize = 8;
const VARIABLE_DEPTH: usize = 16;

fn directory(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..=i])
}

fn join(base: &str, target: &str) -> String {
    let mut parts: Vec<&str> = match target.starts_with('/') {
        true => Vec::new(),
        false => directory(base).split('/').filter(|p| !p.is_empty()).collect(),
    };
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    let mut out = String::new();
    if base.starts_with('/') || target.starts_with('/') {
        out.push('/');
    }
    out.push_str(&parts.join("/"));
    out
}

fn substitute(value: &str, style: &Style, depth: usize) -> Option<String> {
    let Some(start) = value.find("var(") else {
        return Some(value.to_string());
    };
    if depth == 0 {
        return None;
    }
    let inner_start = start + 4;
    let mut level = 1usize;
    let mut end = None;
    for (i, c) in value[inner_start..].char_indices() {
        match c {
            '(' => level += 1,
            ')' => {
                level -= 1;
                if level == 0 {
                    end = Some(inner_start + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    let inner = &value[inner_start..end];
    let (name, fallback) = match inner.split_once(',') {
        Some((n, f)) => (n.trim(), Some(f.trim())),
        None => (inner.trim(), None),
    };
    let replacement = match style.variables.get(name) {
        Some(v) => substitute(v, style, depth - 1)?,
        None => substitute(fallback?, style, depth - 1)?,
    };
    let mut out = String::from(&value[..start]);
    out.push_str(&replacement);
    out.push_str(&substitute(&value[end + 1..], style, depth - 1)?);
    Some(out)
}

impl Theme {
    pub fn parse(text: &str) -> Self {
        let mut theme = Self::default();
        theme.extend(css::parse(text));
        theme
    }

    fn extend(&mut self, sheet: css::Stylesheet) {
        for rule in sheet.rules {
            let declarations = Rc::new(rule.declarations);
            for selector in rule.selectors {
                self.entries.push(Entry {
                    specificity: selector.specificity(),
                    selector,
                    declarations: declarations.clone(),
                });
            }
        }
    }

    pub fn load(path: &str, read: &mut dyn FnMut(&str) -> Option<String>) -> Result<Self, ThemeError> {
        let mut theme = Self::default();
        theme.include(path, read, IMPORT_DEPTH)?;
        Ok(theme)
    }

    fn include(
        &mut self,
        path: &str,
        read: &mut dyn FnMut(&str) -> Option<String>,
        depth: usize,
    ) -> Result<(), ThemeError> {
        if depth == 0 {
            return Err(ThemeError::TooDeep);
        }
        let text = read(path).ok_or(ThemeError::Unreadable)?;
        let mut sheet = css::parse(&text);
        for import in core::mem::take(&mut sheet.imports) {
            self.include(&join(path, &import), read, depth - 1)?;
        }
        self.extend(sheet);
        Ok(())
    }

    pub fn set_accent(&mut self, accent: Color) {
        let digits = accent.0 & RGB_MASK;
        self.extend(css::parse(&alloc::format!(":root {{ --accent: #{digits:06x}; }}")));
    }

    pub fn add_icon(&mut self, name: &str, svg: String) {
        self.icons.retain(|(n, _)| n != name);
        self.icons.push((String::from(name), svg));
    }

    pub fn icon(&self, name: &str) -> Option<&str> {
        self.icons.iter().find(|(n, _)| n == name).map(|(_, svg)| svg.as_str())
    }

    pub fn rules(&self) -> usize {
        self.entries.len()
    }

    pub fn style(&self, path: &[Element], parent: &Style) -> Style {
        let mut found: Vec<(bool, u32, usize, &Declaration)> = Vec::new();
        for (order, entry) in self.entries.iter().enumerate() {
            if matches(&entry.selector, path) {
                found.extend(
                    entry
                        .declarations
                        .iter()
                        .map(|d| (d.important, entry.specificity, order, d)),
                );
            }
        }
        found.sort_by_key(|&(important, specificity, order, _)| (important, specificity, order));
        let mut style = Style::inherit(parent);
        let custom = found.iter().filter(|(.., d)| d.name.starts_with("--"));
        let mut changed = false;
        let mut variables = (*style.variables).clone();
        for (.., d) in custom {
            variables.insert(d.name.clone(), d.value.clone());
            changed = true;
        }
        if changed {
            style.variables = Rc::new(variables);
        }
        let resolved = |d: &Declaration, style: &Style| substitute(&d.value, style, VARIABLE_DEPTH);
        for (.., d) in found.iter().filter(|(.., d)| d.name == "color") {
            if let Some(v) = resolved(d, &style) {
                let _ = style.set_color(&v, parent);
            }
        }
        let mut sized = false;
        for (.., d) in found.iter().filter(|(.., d)| d.name.starts_with("font")) {
            if let Some(v) = resolved(d, &style) {
                sized |= style.set_font(&d.name, &v, parent).is_some() && d.name != "font-weight";
            }
        }
        if sized && let Some(by) = percent(&style, "--text-scale") {
            style.font_size = scaled(style.font_size, by).max(1);
        }
        for (.., d) in &found {
            if d.name.starts_with("--") || d.name == "color" || d.name.starts_with("font") {
                continue;
            }
            if let Some(v) = resolved(d, &style) {
                let _ = style.set(&d.name, &v);
            }
        }
        if let Some(by) = percent(&style, "--density") {
            let p = &mut style.padding;
            for side in [&mut p.top, &mut p.right, &mut p.bottom, &mut p.left] {
                *side = scaled(*side, by);
            }
            style.gap = scaled(style.gap, by);
            style.min_height = scaled(style.min_height, by);
        }
        style
    }
}
