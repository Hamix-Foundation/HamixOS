use std::rc::Rc;

use super::longhand::Property;
use super::media::Medium;
use super::media::matches as fits;
use super::parser::{Condition, FaceRule, Keyframe, Stylesheet, parse_inline};
use super::property::{Declaration, Given, Target, Wide, resolve_variables};
use super::restyle::{Derived, StyleStore, Traces};
use super::selector::{
    Combinator, ElementState, PseudoElement, Reach, Selector, Simple, matches, matches_host, matches_part,
    matches_slotted,
};
use super::style::{Display, Float, LineHeight, LineStyle, Overflow, Style, TextAlign, Transform};
use super::value::Context;
use crate::atom::{Atom, QuickMap};
use crate::dom::{Document, Element, NodeId, ROOT};
use crate::fonts::Fonts;
use crate::hints::presentational;
use crate::layout::font_style;

const UNLAYERED: u32 = 0xfff;
const FILTER_SIZE: usize = 4096;
const MAX_NEEDS: usize = 4;

pub struct Ancestors {
    counts: Box<[u16; FILTER_SIZE]>,
}

impl Ancestors {
    fn new() -> Self {
        Self {
            counts: Box::new([0; FILTER_SIZE]),
        }
    }

    const fn slots(digest: u32) -> [usize; 2] {
        [digest as usize % FILTER_SIZE, (digest >> 14) as usize % FILTER_SIZE]
    }

    fn change(&mut self, element: &Element, by: impl Fn(u16) -> u16) {
        let names = element.id.iter().chain(&element.classes).chain([&element.tag]);
        for slot in names.flat_map(|n| Self::slots(n.digest())) {
            self.counts[slot] = by(self.counts[slot]);
        }
    }

    fn may_hold(&self, needs: &[u32; MAX_NEEDS]) -> bool {
        needs
            .iter()
            .all(|n| *n == 0 || Self::slots(*n).iter().all(|s| self.counts[*s] > 0))
    }
}

fn needs_of(selector: &Selector) -> [u32; MAX_NEEDS] {
    let mut out = [0; MAX_NEEDS];
    let mut used = 0;
    for (combinator, simples) in selector.compounds.iter().skip(1) {
        if matches!(combinator, Combinator::Descendant | Combinator::Child) {
            for simple in simples {
                let name = match simple {
                    Simple::Id(name) | Simple::Class(name) | Simple::Tag(name) => name,
                    _ => continue,
                };
                if used < MAX_NEEDS {
                    out[used] = name.digest();
                    used += 1;
                }
            }
        }
    }
    out
}

pub type Pseudo = PseudoElement;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sheet {
    Browser,
    Page,
}

struct Entry {
    selector: Selector,
    declarations: Rc<[Declaration]>,
    order: u64,
    needs: [u32; MAX_NEEDS],
    containers: Rc<[Condition]>,
}

impl Entry {
    fn fits(&self, container: Option<(f32, f32)>) -> bool {
        let Some((width, height)) = container else {
            return false;
        };
        let medium = Medium {
            width,
            height,
            dark: false,
        };
        self.containers.iter().all(|c| fits(c, &medium))
    }
}

#[derive(Default)]
struct Index {
    entries: Vec<Entry>,
    ids: QuickMap<Atom, Vec<u32>>,
    classes: QuickMap<Atom, Vec<u32>>,
    tags: QuickMap<Atom, Vec<u32>>,
    others: Vec<u32>,
}

pub struct Cascade {
    normal: Index,
    before: Index,
    after: Index,
    placeholder: Index,
    marker: Index,
    backdrop: Index,
    hosts: Vec<Entry>,
    slotted: Vec<Entry>,
    parts: Vec<Entry>,
    hovering: Vec<Selector>,
    pub(super) traces: Traces,
    keyframes: QuickMap<Atom, Rc<[Keyframe]>>,
    pub faces: Vec<FaceRule>,
    medium: Medium,
    layers: u32,
    order: u64,
}

pub struct Scopes {
    pub document: Rc<Cascade>,
    pub browser: Rc<Cascade>,
    pub shadows: QuickMap<NodeId, Rc<Cascade>>,
}

type Found<'a> = Vec<(u64, &'a Rc<[Declaration]>)>;

pub struct Matcher<'a> {
    pub scopes: &'a Scopes,
    pub document: &'a Document,
    pub state: ElementState,
    store: &'a mut StyleStore,
    dirty: usize,
    root_font_size: f32,
    ancestors: Ancestors,
    containers: Vec<(f32, f32)>,
    pub fonts: &'a Fonts,
}

fn bucket(simples: &[Simple]) -> (Option<Atom>, Option<Atom>, Option<Atom>) {
    let (mut id, mut class, mut tag) = (None, None, None);
    for simple in simples {
        match simple {
            Simple::Id(name) => id = Some(*name),
            Simple::Class(name) => class = Some(*name),
            Simple::Tag(name) => tag = Some(*name),
            Simple::Is(list) => {
                if let [only] = list.as_slice() {
                    let (i, c, t) = bucket(&only.compounds[0].1);
                    (id, class, tag) = (id.or(i), class.or(c), tag.or(t));
                }
            }
            _ => {}
        }
    }
    (id, class, tag)
}

impl Index {
    fn add(&mut self, entry: Entry) {
        let at = self.entries.len() as u32;
        let list = match bucket(&entry.selector.compounds[0].1) {
            (Some(id), ..) => self.ids.entry(id).or_default(),
            (_, Some(class), _) => self.classes.entry(class).or_default(),
            (_, _, Some(tag)) => self.tags.entry(tag).or_default(),
            _ => &mut self.others,
        };
        list.push(at);
        self.entries.push(entry);
    }

    fn matching<'a>(
        &'a self,
        document: &Document,
        id: NodeId,
        element: &Element,
        state: &ElementState,
        ancestors: &Ancestors,
        container: Option<(f32, f32)>,
        out: &mut Found<'a>,
    ) {
        let lists = element
            .id
            .iter()
            .filter_map(|i| self.ids.get(i))
            .chain(element.classes.iter().filter_map(|c| self.classes.get(c)))
            .chain(self.tags.get(&element.tag))
            .chain([&self.others]);
        for at in lists.flatten() {
            let entry = &self.entries[*at as usize];
            let is_fitting = entry.containers.is_empty() || entry.fits(container);
            if is_fitting && ancestors.may_hold(&entry.needs) && matches(document, id, &entry.selector, state) {
                out.push((entry.order, &entry.declarations));
            }
        }
        out.sort_by_key(|(order, _)| *order);
        out.dedup_by_key(|(order, _)| *order);
    }
}

impl Cascade {
    pub fn new(medium: Medium) -> Self {
        Self {
            normal: Index::default(),
            before: Index::default(),
            after: Index::default(),
            placeholder: Index::default(),
            marker: Index::default(),
            backdrop: Index::default(),
            hosts: Vec::new(),
            slotted: Vec::new(),
            parts: Vec::new(),
            hovering: Vec::new(),
            traces: Traces::default(),
            keyframes: QuickMap::default(),
            faces: Vec::new(),
            medium,
            layers: 0,
            order: 0,
        }
    }

    pub fn add(&mut self, sheet: &Stylesheet, origin: Sheet) {
        for rule in sheet.rules.iter().filter(|r| r.applies(&self.medium)) {
            for selector in &rule.selectors {
                let layer = match rule.layer {
                    Some(layer) => (self.layers + layer as u32).min(UNLAYERED - 1),
                    None => UNLAYERED,
                };
                self.order += 1;
                let order = u64::from(origin == Sheet::Page) << 63
                    | u64::from(layer) << 51
                    | u64::from(selector.specificity.min((1 << 27) - 1)) << 24
                    | self.order & 0xff_ffff;
                if selector.uses(&|s| matches!(s, Simple::Hover | Simple::Active)) {
                    self.hovering.push(selector.clone());
                }
                self.traces.note(selector);
                let entry = Entry {
                    containers: rule.containers.clone().into(),
                    needs: needs_of(selector),
                    selector: selector.clone(),
                    declarations: rule.declarations.clone(),
                    order,
                };
                match (&selector.reach, selector.pseudo) {
                    (_, Some(PseudoElement::Other)) => {}
                    (Some(Reach::Slotted(_)), _) => self.slotted.push(entry),
                    (Some(Reach::Part(_)), _) => self.parts.push(entry),
                    (None, _) if selector.is_for_host() => self.hosts.push(entry),
                    (None, None) => self.normal.add(entry),
                    (None, Some(PseudoElement::Before)) => self.before.add(entry),
                    (None, Some(PseudoElement::After)) => self.after.add(entry),
                    (None, Some(PseudoElement::Placeholder)) => self.placeholder.add(entry),
                    (None, Some(PseudoElement::Backdrop)) => self.backdrop.add(entry),
                    (None, Some(PseudoElement::Marker)) => self.marker.add(entry),
                }
            }
        }
        self.keyframes.extend(sheet.keyframes.iter().cloned());
        self.faces.extend(sheet.faces.iter().cloned());
        self.layers += sheet.layers.len() as u32;
    }

    fn index(&self, pseudo: Option<Pseudo>) -> Option<&Index> {
        match pseudo {
            None => Some(&self.normal),
            Some(PseudoElement::Before) => Some(&self.before),
            Some(PseudoElement::After) => Some(&self.after),
            Some(PseudoElement::Placeholder) => Some(&self.placeholder),
            Some(PseudoElement::Backdrop) => Some(&self.backdrop),
            Some(PseudoElement::Marker) => Some(&self.marker),
            Some(PseudoElement::Other) => None,
        }
    }

    pub(super) fn touched_by_state(&self, document: &Document, node: NodeId) -> Touched {
        let feels = |s: &Simple| matches!(s, Simple::Hover | Simple::Active);
        let mut touched = Touched::Nothing;
        for selector in &self.hovering {
            if let Some(Reach::Slotted(list)) = &selector.reach
                && list
                    .iter()
                    .any(|s| s.uses(&feels) && could_match(document, node, &s.compounds[0].1))
            {
                return Touched::Around;
            }
            for (at, (_, simples)) in selector.compounds.iter().enumerate() {
                let is_plain = simples.iter().any(|s| matches!(s, Simple::Hover | Simple::Active));
                let is_nested = simples.iter().any(|s| match s {
                    Simple::Is(list) | Simple::Not(list) | Simple::Host(list) | Simple::HostContext(list) => {
                        list.iter().any(|s| s.uses(&feels))
                    }
                    _ => false,
                });
                if !(is_plain || is_nested) || !could_match(document, node, simples) {
                    continue;
                }
                let is_beside = selector.compounds[1..=at]
                    .iter()
                    .any(|(c, _)| matches!(c, Combinator::Next | Combinator::Later));
                touched = touched.max(if is_nested || is_beside {
                    Touched::Around
                } else if at > 0 || selector.pseudo.is_some() {
                    Touched::Branch
                } else {
                    Touched::Itself
                });
            }
        }
        touched
    }

    fn reacts_to(&self, document: &Document, before: &ElementState, after: &ElementState) -> bool {
        let chain = |state: &ElementState| -> Vec<NodeId> {
            let nodes = [state.hovered, state.pressed].into_iter().flatten();
            nodes
                .flat_map(|n| document.flat_ancestors(n).collect::<Vec<_>>())
                .collect()
        };
        let (old, new) = (chain(before), chain(after));
        let pressed_changed = before.pressed != after.pressed;
        let changed: Vec<NodeId> = old
            .iter()
            .filter(|n| pressed_changed || !new.contains(n))
            .chain(new.iter().filter(|n| pressed_changed || !old.contains(n)))
            .copied()
            .collect();
        self.hovering.iter().any(|selector| {
            let is_slotted = match &selector.reach {
                Some(Reach::Slotted(list)) => list.iter().any(|s| {
                    s.uses(&|s| matches!(s, Simple::Hover | Simple::Active))
                        && changed.iter().any(|n| could_match(document, *n, &s.compounds[0].1))
                }),
                _ => false,
            };
            is_slotted
                || selector.compounds.iter().any(|(_, simples)| {
                    let sensitive = simples.iter().any(|s| match s {
                        Simple::Hover | Simple::Active => true,
                        Simple::Is(list) | Simple::Not(list) | Simple::Host(list) | Simple::HostContext(list) => list
                            .iter()
                            .any(|s| s.uses(&|s| matches!(s, Simple::Hover | Simple::Active))),
                        _ => false,
                    });
                    sensitive && changed.iter().any(|n| could_match(document, *n, simples))
                })
        })
    }

    pub fn medium(&self) -> &Medium {
        &self.medium
    }
}

impl Scopes {
    pub(super) fn each(&self) -> Vec<&Cascade> {
        let mut all: Vec<&Cascade> = vec![&self.document];
        for cascade in self.shadows.values().map(|c| &**c) {
            if !all.iter().any(|c| std::ptr::eq(*c, cascade)) {
                all.push(cascade);
            }
        }
        all
    }

    pub fn reacts_to(&self, document: &Document, before: &ElementState, after: &ElementState) -> bool {
        let mut seen: Vec<*const Cascade> = Vec::new();
        std::iter::once(&self.document).chain(self.shadows.values()).any(|c| {
            let is_new = !seen.contains(&Rc::as_ptr(c));
            seen.push(Rc::as_ptr(c));
            is_new && c.reacts_to(document, before, after)
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Touched {
    Nothing,
    Itself,
    Branch,
    Around,
}

fn select<'a>(entries: &'a [Entry], pseudo: Option<Pseudo>, fits: impl Fn(&Selector) -> bool, out: &mut Found<'a>) {
    let start = out.len();
    let fitting = entries
        .iter()
        .filter(|e| e.selector.pseudo == pseudo && fits(&e.selector));
    out.extend(fitting.map(|e| (e.order, &e.declarations)));
    out[start..].sort_by_key(|(order, _)| *order);
}

fn could_match(document: &Document, id: NodeId, simples: &[Simple]) -> bool {
    let Some(element) = document.element(id) else {
        return false;
    };
    simples.iter().all(|s| match s {
        Simple::Tag(tag) => element.tag == *tag,
        Simple::Id(wanted) => element.id == Some(*wanted),
        Simple::Class(class) => element.classes.contains(class),
        Simple::Host(_) => document.shadow(id).is_some(),
        _ => true,
    })
}

impl<'a> Matcher<'a> {
    pub fn new(
        scopes: &'a Scopes,
        document: &'a Document,
        state: ElementState,
        store: &'a mut StyleStore,
        fonts: &'a Fonts,
    ) -> Self {
        Self {
            scopes,
            document,
            state,
            store,
            dirty: 0,
            root_font_size: 16.0,
            ancestors: Ancestors::new(),
            containers: Vec::new(),
            fonts,
        }
    }

    pub fn medium(&self) -> &'a Medium {
        &self.scopes.document.medium
    }

    fn gather(&self, id: NodeId, element: &Element, pseudo: Option<Pseudo>) -> Found<'a> {
        let (document, state) = (self.document, &self.state);
        let mut found = Vec::new();
        let is_scoped = document.has_shadows();
        let root = if is_scoped { document.tree_root(id) } else { ROOT };
        let base: &'a Cascade = match document.host(root) {
            Some(_) => &self.scopes.browser,
            None => &self.scopes.document,
        };
        let add = |cascade: &'a Cascade, found: &mut Found<'a>| {
            if let Some(index) = cascade.index(pseudo) {
                let container = self.containers.last().copied();
                index.matching(document, id, element, state, &self.ancestors, container, found);
            }
        };
        add(base, &mut found);
        if !is_scoped {
            return found;
        }
        let shadows = &self.scopes.shadows;
        let page = found.split_off(found.partition_point(|(order, _)| order >> 63 == 0));
        let inner = document.shadow(id).and_then(|s| shadows.get(&s.root));
        if let Some(inner) = inner {
            select(
                &inner.hosts,
                pseudo,
                |s| matches_host(document, id, s, state),
                &mut found,
            );
        }
        let around = document.parent(id).and_then(|p| document.shadow(p));
        if let Some(around) = around.and_then(|s| shadows.get(&s.root)) {
            select(
                &around.slotted,
                pseudo,
                |s| matches_slotted(document, id, s, state),
                &mut found,
            );
        }
        found.extend(page);
        if let Some(own) = shadows.get(&root) {
            let mut scoped = Vec::new();
            add(own, &mut scoped);
            found.append(&mut scoped);
        }
        if let Some(host) = document.host(root).filter(|_| element.has("part")) {
            let outer = document.tree_root(host);
            let outer: Option<&'a Cascade> = match document.host(outer) {
                Some(_) => shadows.get(&outer).map(|c| &**c),
                None => Some(&self.scopes.document),
            };
            if let Some(outer) = outer {
                select(
                    &outer.parts,
                    pseudo,
                    |s| matches_part(document, id, host, s, state),
                    &mut found,
                );
            }
        }
        found
    }

    pub fn open(&mut self, node: NodeId) {
        if self.dirty > 0 || self.store.is_branch_dirty(node) {
            self.dirty += 1;
        }
    }

    pub const fn close(&mut self) {
        self.dirty = self.dirty.saturating_sub(1);
    }

    pub fn enter(&mut self, element: &Element) {
        self.ancestors.change(element, |n| n.saturating_add(1));
    }

    pub fn enter_container(&mut self, node: NodeId, style: &Style) -> bool {
        if style.is_container {
            let medium = self.medium();
            let size = self.store.containers.get(&node).copied();
            self.containers.push(size.unwrap_or((medium.width, medium.height)));
        }
        style.is_container
    }

    pub fn leave_container(&mut self) {
        self.containers.pop();
    }

    pub fn keyframes(&self, node: NodeId, name: Atom) -> Option<&'a Rc<[Keyframe]>> {
        let scopes = self.scopes;
        let own = scopes.shadows.get(&self.document.tree_root(node));
        own.and_then(|c| c.keyframes.get(&name))
            .or_else(|| scopes.document.keyframes.get(&name))
    }

    pub fn applied(&self, base: &Style, parent: &Style, declarations: &[Declaration]) -> (Style, Vec<Property>) {
        let mut style = base.clone();
        let context = self.context(&style, base.line_height_px());
        let mut touched = Vec::new();
        for declaration in declarations {
            declaration.apply(&mut style, parent, &context);
            declaration.touch(&style, &mut touched);
        }
        (style, touched)
    }

    pub fn leave(&mut self, element: &Element) {
        self.ancestors.change(element, |n| n.saturating_sub(1));
    }

    fn context(&self, style: &Style, line_height: f32) -> Context<'_> {
        let medium = self.medium();
        Context {
            font_size: style.font_size,
            root_font_size: self.root_font_size,
            line_height,
            viewport: (medium.width, medium.height),
            container: self.containers.last().copied(),
            zoom: style.zoom,
            dark: medium.dark,
            face: Some((self.fonts, font_style(style))),
        }
    }

    fn compute<'d>(&self, parent: &Style, lists: &[&'d [Declaration]], first_page: usize, is_vector: bool) -> Style {
        let mut style = Style::inherit(parent);
        if is_vector {
            style.transform = Transform::from_corner();
        }
        let ordered = |important: bool| {
            let (browser, page) = lists.split_at(first_page.min(lists.len()));
            let (first, second) = if important { (page, browser) } else { (browser, page) };
            first
                .iter()
                .chain(second)
                .flat_map(|l| l.iter())
                .filter(move |d| d.important == important)
        };
        let mut all: Vec<&'d Declaration> = ordered(false).chain(ordered(true)).collect();
        if all.iter().any(|d| d.is_custom()) {
            let mut variables = (*style.variables).clone();
            for declaration in &all {
                match (&declaration.target, &declaration.given) {
                    (Target::Custom(name), Given::Tokens(tokens)) => {
                        variables.insert(*name, tokens.clone());
                    }
                    (Target::Custom(name), Given::Wide(_)) => match parent.variables.get(name) {
                        Some(value) => {
                            variables.insert(*name, value.clone());
                        }
                        None => {
                            variables.remove(name);
                        }
                    },
                    _ => {}
                }
            }
            let own: Vec<Atom> = all
                .iter()
                .filter_map(|d| match d.target {
                    Target::Custom(name) => Some(name),
                    _ => None,
                })
                .collect();
            for name in own {
                let resolved = variables.get(&name).map(|t| resolve_variables(t, &variables));
                match resolved {
                    Some(Some(tokens)) => {
                        variables.insert(name, tokens.into());
                    }
                    Some(None) => {
                        variables.remove(&name);
                    }
                    None => {}
                }
            }
            if variables != *parent.variables {
                style.variables = Rc::new(variables);
            }
        }
        let reset = all
            .iter()
            .enumerate()
            .rev()
            .find_map(|(at, d)| d.resets_everything().map(|wide| (at, wide)));
        if let Some((at, wide)) = reset {
            let browser = lists[..first_page.min(lists.len())].iter().flat_map(|l| l.iter());
            let kept = match wide {
                Wide::Revert => browser.filter(|d| !d.important).count().min(at),
                Wide::Inherit | Wide::Initial | Wide::Unset => 0,
            };
            all.drain(kept..=at);
            if wide == Wide::Initial {
                style = Style {
                    variables: style.variables,
                    zoom: style.zoom,
                    ..Style::initial()
                };
            }
        }
        let is_zoom = |d: &&&Declaration| matches!(d.target, Target::Longhand(Property::Zoom));
        for declaration in all.iter().filter(is_zoom) {
            declaration.apply(&mut style, parent, &self.context(parent, parent.line_height_px()));
        }
        let zoomed = style.zoom / parent.zoom;
        if zoomed != 1.0 {
            style.font_size *= zoomed;
            if let LineHeight::Px(px) = &mut style.line_height {
                *px *= zoomed;
            }
        }
        let context = Context {
            font_size: parent.font_size,
            ..self.context(&style, parent.line_height_px())
        };
        let is_family = |d: &&&Declaration| matches!(d.target, Target::Longhand(Property::FontFamily));
        for declaration in all.iter().filter(is_family) {
            declaration.apply(&mut style, parent, &context);
        }
        for declaration in all.iter().filter(|d| d.is_font()) {
            declaration.apply(&mut style, parent, &context);
        }
        let context = self.context(&style, style.line_height_px());
        let size = style.font_size;
        for declaration in all.iter().filter(|d| !d.is_custom() && !is_zoom(d)) {
            declaration.apply(&mut style, parent, &context);
        }
        style.font_size = size;
        if style.display == Display::Table
            && style.text_align == TextAlign::LegacyCenter
            && !all
                .iter()
                .any(|d| matches!(d.target, Target::Longhand(Property::TextAlign)))
        {
            style.text_align = TextAlign::Start;
        }
        if style.outline.color.is_none() && style.outline.style == LineStyle::None {
            style.outline.width = 0.0;
        }
        if !style.families.is_empty() {
            style.face = self.fonts.choose(&style);
        }
        if style.line_clamp.is_some() && style.display == Display::Flex {
            style.display = Display::Block;
        }
        blockify(&mut style, parent);
        pair_overflow(&mut style);
        style
    }

    pub fn style(&mut self, id: NodeId, parent: &Rc<Style>) -> Rc<Style> {
        let Some(element) = self.document.element(id) else {
            return parent.clone();
        };
        let is_root = self.document.root_element() == Some(id);
        if self.dirty == 0
            && let Some(style) = self.store.reuse(id, parent)
        {
            if is_root {
                self.root_font_size = style.font_size;
            }
            return style;
        }
        let found = self.gather(id, element, None);
        let hints = presentational(self.document, id, element);
        let first_page = found.partition_point(|(order, _)| order >> 63 == 0);
        let sharable = hints.is_empty();
        let written = element
            .attributes
            .iter()
            .find(|(n, _)| *n == "style")
            .map(|(_, v)| v.clone());
        let key = (
            Rc::as_ptr(parent),
            found.iter().map(|(_, d)| d.as_ptr()).collect::<Vec<_>>(),
            written,
            self.containers.last().map(|(w, h)| (w.to_bits(), h.to_bits())),
        );
        if sharable && let Some(style) = self.store.shared(&key) {
            if is_root {
                self.root_font_size = style.font_size;
            }
            return self.store.keep(id, parent, style);
        }
        let inline = key.2.as_deref().map(parse_inline);
        let mut lists: Vec<&[Declaration]> = found.iter().map(|(_, d)| &***d).collect();
        lists.insert(first_page, &hints);
        lists.extend(inline.as_deref());
        let style = Rc::new(self.compute(parent, &lists, first_page, element.foreign && element.tag != "svg"));
        if is_root {
            self.root_font_size = style.font_size;
        }
        if sharable {
            self.store.share(key, parent, &style);
        }
        self.store.keep(id, parent, style)
    }

    pub fn text_style(&mut self, parent: &Rc<Style>, make: fn(&Style) -> Style) -> Rc<Style> {
        self.store.derived(parent, Derived::Text, || make(parent))
    }

    pub fn inside(&mut self, parent: &Rc<Style>, display: Display) -> Rc<Style> {
        self.store.derived(parent, Derived::Inside(display), || Style {
            display,
            ..Style::inherit(parent)
        })
    }

    pub fn turned(&mut self, style: &Rc<Style>, display: Display) -> Rc<Style> {
        self.store.derived(style, Derived::Turned(display), || Style {
            display,
            ..(**style).clone()
        })
    }

    pub fn pseudo(&mut self, id: NodeId, parent: &Rc<Style>, pseudo: Pseudo) -> Option<Rc<Style>> {
        if self.dirty == 0
            && let Some(known) = self.store.reuse_pseudo(id, pseudo, parent)
        {
            return known;
        }
        let style = self.fresh_pseudo(id, parent, pseudo);
        self.store.keep_pseudo(id, pseudo, parent, &style);
        style
    }

    fn fresh_pseudo(&self, id: NodeId, parent: &Rc<Style>, pseudo: Pseudo) -> Option<Rc<Style>> {
        let element = self.document.element(id)?;
        let found = self.gather(id, element, Some(pseudo));
        if found.is_empty() {
            return None;
        }
        let first_page = found.partition_point(|(order, _)| order >> 63 == 0);
        let lists: Vec<&[Declaration]> = found.iter().map(|(_, d)| &***d).collect();
        let style = self.compute(parent, &lists, first_page, false);
        let needs_content = matches!(pseudo, PseudoElement::Before | PseudoElement::After);
        let shown = !needs_content || style.content.is_some();
        (shown && (style.display != Display::None || pseudo == PseudoElement::Marker)).then(|| Rc::new(style))
    }
}

fn pair_overflow(style: &mut Style) {
    let scrolls = |axis: Overflow| !matches!(axis, Overflow::Visible | Overflow::Clip);
    let paired = |axis: Overflow| match axis {
        Overflow::Visible => Overflow::Auto,
        Overflow::Clip => Overflow::Hidden,
        other => other,
    };
    if scrolls(style.overflow_x) != scrolls(style.overflow_y) {
        style.overflow_x = paired(style.overflow_x);
        style.overflow_y = paired(style.overflow_y);
    }
}

fn blockify(style: &mut Style, parent: &Style) {
    let in_items = matches!(
        parent.display,
        Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid
    );
    if in_items {
        style.float = Float::None;
    }
    style.block_level = !matches!(
        style.display,
        Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable
    );
    if in_items || style.is_out_of_flow() || style.float != Float::None {
        style.display = match style.display {
            Display::Inline
            | Display::InlineBlock
            | Display::TableRow
            | Display::TableCell
            | Display::RowGroup
            | Display::HeaderGroup
            | Display::FooterGroup
            | Display::Caption => Display::Block,
            Display::InlineFlex => Display::Flex,
            Display::InlineGrid => Display::Grid,
            Display::InlineTable => Display::Table,
            other => other,
        };
    }
}
