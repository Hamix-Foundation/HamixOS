use std::rc::Rc;

use super::cascade::{Cascade, Scopes, Touched};
use super::property::Declaration;
use super::selector::{Combinator, ElementState, PseudoElement, Reach, Selector, Simple, fits};
use super::style::{Display, Style};
use crate::atom::{Atom, QuickMap, QuickSet};
use crate::dom::{Change, Content, Document, Element, NodeId, ROOT};

const MAX_SHARED: usize = 20_000;
const MAX_DIRTY: usize = 4_000;

#[derive(Default)]
pub struct Names {
    ids: QuickSet<Atom>,
    classes: QuickSet<Atom>,
    tags: QuickSet<Atom>,
    attributes: QuickSet<Atom>,
}

impl Names {
    fn note(&mut self, simple: &Simple) -> bool {
        match simple {
            Simple::Id(name) => self.ids.insert(*name),
            Simple::Class(name) => self.classes.insert(*name),
            Simple::Tag(name) => self.tags.insert(*name),
            Simple::Attribute { name, .. } => self.attributes.insert(*name),
            _ => return false,
        };
        true
    }

    fn note_all(&mut self, simples: &[Simple]) -> bool {
        let mut is_named = false;
        for simple in simples {
            is_named |= self.note(simple);
            if let Simple::Is(list) | Simple::Not(list) | Simple::Host(list) | Simple::HostContext(list) = simple {
                for selector in list {
                    for (_, simples) in &selector.compounds {
                        is_named |= self.note_all(simples);
                    }
                }
            }
        }
        is_named
    }

    fn describe(&self, element: &Element) -> bool {
        self.tags.contains(&element.tag)
            || element.id.is_some_and(|i| self.ids.contains(&i))
            || element.classes.iter().any(|c| self.classes.contains(c))
            || element.attributes.iter().any(|(n, _)| self.attributes.contains(n))
    }
}

struct Anchor {
    compound: Vec<Simple>,
    within: Names,
    subjects: Names,
    is_loose: bool,
    looks_beside: bool,
    is_host: bool,
}

impl Anchor {
    fn new(compound: &[Simple]) -> Self {
        let mut anchor = Self {
            compound: compound.to_vec(),
            within: Names::default(),
            subjects: Names::default(),
            is_loose: false,
            looks_beside: false,
            is_host: compound
                .iter()
                .any(|s| matches!(s, Simple::Host(_) | Simple::HostContext(_))),
        };
        for simple in compound {
            let Simple::Has(list) = simple else {
                continue;
            };
            for (combinator, selector) in list {
                anchor.looks_beside |= matches!(combinator, Combinator::Next | Combinator::Later);
                for (_, simples) in &selector.compounds {
                    anchor.is_loose |= !anchor.within.note_all(simples);
                }
                anchor.note_subject(selector);
            }
        }
        anchor
    }

    fn note_subject(&mut self, selector: &Selector) {
        let is_beside =
            |(combinator, _): &(Combinator, Vec<Simple>)| matches!(combinator, Combinator::Next | Combinator::Later);
        let is_positional = selector.uses(&|s| matches!(s, Simple::Nth { .. } | Simple::Empty));
        let is_downward = !is_positional && !selector.compounds.iter().any(is_beside);
        let has_name = is_downward && selector.compounds[0].1.iter().any(|s| self.subjects.note(s));
        if !has_name {
            for (_, simples) in &selector.compounds {
                self.subjects.note_all(simples);
            }
        }
    }

    fn is_cheaply_ruled_out(&self, document: &Document, node: NodeId, state: &ElementState) -> bool {
        let mut plain = self.compound.iter().filter(|s| !matches!(s, Simple::Has(_)));
        !plain.all(|s| fits(document, node, std::slice::from_ref(s), state))
    }
}

#[derive(Default)]
pub struct Traces {
    all: Names,
    before: Names,
    anchors: Vec<Anchor>,
    within_has_pointer: bool,
    within_has_focus: bool,
    within_has_target: bool,
    sees_empty: bool,
}

impl Traces {
    pub fn note(&mut self, selector: &Selector) {
        if let Some(Reach::Slotted(list)) = &selector.reach {
            list.iter().for_each(|s| self.note(s));
        }
        for (combinator, simples) in &selector.compounds {
            if matches!(combinator, Combinator::Next | Combinator::Later) {
                self.before.note_all(simples);
            }
            if simples.iter().any(|s| matches!(s, Simple::Has(_))) {
                self.anchors.push(Anchor::new(simples));
            }
            for simple in simples {
                self.note_simple(simple);
            }
        }
    }

    fn note_simple(&mut self, simple: &Simple) {
        self.all.note(simple);
        match simple {
            Simple::Is(list) | Simple::Not(list) | Simple::Host(list) | Simple::HostContext(list) => {
                list.iter().for_each(|s| self.note(s));
            }
            Simple::Has(list) => {
                for (_, selector) in list {
                    self.note(selector);
                    self.within_has_pointer |= selector.uses(&|s| matches!(s, Simple::Hover | Simple::Active));
                    self.within_has_focus |= selector.uses(&|s| matches!(s, Simple::Focus | Simple::FocusWithin));
                    self.within_has_target |= selector.uses(&|s| matches!(s, Simple::Target));
                }
            }
            Simple::Empty => self.sees_empty = true,
            _ => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Derived {
    Text,
    Inside(Display),
    Turned(Display),
}

type Key = (
    *const Style,
    Vec<*const Declaration>,
    Option<Rc<str>>,
    Option<(u32, u32)>,
);

struct Known {
    parent: Rc<Style>,
    style: Rc<Style>,
}

struct KnownPseudo {
    own: Rc<Style>,
    style: Option<Rc<Style>>,
}

#[derive(Default)]
pub struct StyleStore {
    cascade: Option<Rc<Scopes>>,
    state: ElementState,
    known: QuickMap<NodeId, Known>,
    pseudos: QuickMap<(NodeId, PseudoElement), KnownPseudo>,
    shared: QuickMap<Key, Known>,
    derived: QuickMap<(*const Style, Derived), Known>,
    branches: QuickSet<NodeId>,
    singles: QuickSet<NodeId>,
    is_whole: bool,
    anchored: QuickMap<(NodeId, u32, u32), bool>,
    pub(super) containers: QuickMap<NodeId, (f32, f32)>,
}

fn words(text: Option<&str>) -> QuickSet<&str> {
    text.unwrap_or("").split_ascii_whitespace().collect()
}

impl StyleStore {
    pub fn prepare(&mut self, scopes: &Rc<Scopes>, document: &Document, changes: &[Change], state: ElementState) {
        let is_same = self.cascade.as_ref().is_some_and(|c| Rc::ptr_eq(c, scopes));
        self.branches.clear();
        self.singles.clear();
        self.is_whole = !is_same;
        if !is_same || self.shared.len() > MAX_SHARED {
            self.shared.clear();
        }
        if !is_same || self.derived.len() > MAX_SHARED {
            self.derived.clear();
        }
        if !is_same {
            self.known.clear();
            self.pseudos.clear();
            self.anchored.clear();
            self.cascade = Some(scopes.clone());
        }
        let before = std::mem::replace(&mut self.state, state);
        if !self.is_whole {
            self.note_changes(scopes, document, changes, &before);
        }
    }

    fn note_changes(&mut self, scopes: &Scopes, document: &Document, changes: &[Change], before: &ElementState) {
        let cascades = scopes.each();
        for change in changes {
            self.note(document, &cascades, change);
        }
        self.is_whole |= self.branches.len() > MAX_DIRTY;
        let state = self.state;
        if *before != state {
            self.note_state(document, &cascades, before, &state);
        }
    }

    fn note_anchors(
        &mut self,
        document: &Document,
        cascades: &[&Cascade],
        node: NodeId,
        concerns: &dyn Fn(&Anchor) -> bool,
    ) {
        for (sheet, cascade) in cascades.iter().enumerate() {
            for (index, anchor) in cascade.traces.anchors.iter().enumerate() {
                if !anchor.is_loose && !concerns(anchor) {
                    continue;
                }
                if anchor.is_host {
                    self.is_whole = true;
                    return;
                }
                for above in document.ancestors(node) {
                    self.check_anchor(document, anchor, (above, sheet as u32, index as u32));
                    if anchor.looks_beside {
                        for child in document.child_elements(above) {
                            self.check_anchor(document, anchor, (child, sheet as u32, index as u32));
                        }
                    }
                }
            }
        }
    }

    fn check_anchor(&mut self, document: &Document, anchor: &Anchor, place: (NodeId, u32, u32)) {
        let node = place.0;
        if anchor.is_cheaply_ruled_out(document, node, &self.state) {
            self.anchored.remove(&place);
            return;
        }
        let is_match = fits(document, node, &anchor.compound, &self.state);
        if self.anchored.insert(place, is_match) != Some(is_match) {
            self.mark_around(document, node);
        }
    }

    fn mark(&mut self, document: &Document, node: NodeId) {
        self.is_whole |= node == ROOT;
        let branch = document
            .element(node)
            .map_or_else(|| document.host(node), |_| Some(node));
        self.branches.extend(branch);
    }

    fn mark_around(&mut self, document: &Document, node: NodeId) {
        if let Some(parent) = document.parent(node) {
            self.mark(document, parent);
        }
    }

    fn note(&mut self, document: &Document, cascades: &[&Cascade], change: &Change) {
        match change {
            Change::All => self.is_whole = true,
            Change::Container(node) => self.mark(document, *node),
            Change::Control(node) => {
                self.note_anchors(document, cascades, *node, &|_| true);
                self.mark_around(document, *node);
            }
            Change::Text(_) => {}
            Change::Children(parent, child) => {
                let describes = |names: &Names| {
                    std::iter::once(*child)
                        .chain(document.descendants(*child))
                        .filter_map(|n| document.element(n))
                        .any(|e| names.describe(e))
                };
                if matches!(document.node(*child).content, Content::Comment(_)) {
                    return;
                }
                if document.element(*child).is_some() {
                    self.note_anchors(document, cascades, *parent, &|anchor| describes(&anchor.subjects));
                }
                self.mark(document, *parent);
                let is_beside_others = || {
                    let others = document.children(*parent).filter(|n| n != child);
                    let mut others = others.map(|n| &document.node(n).content);
                    others.any(|content| !matches!(content, Content::Comment(_)))
                };
                let sees_empty = cascades.iter().any(|c| c.traces.sees_empty);
                if sees_empty && document.element(*parent).is_some() && !is_beside_others() {
                    self.mark_around(document, *parent);
                }
            }
            Change::Attribute(node, name, old) => {
                self.note_attribute(document, cascades, (*node, *name, old.as_deref()));
            }
        }
    }

    fn note_attribute(&mut self, document: &Document, cascades: &[&Cascade], change: (NodeId, Atom, Option<&str>)) {
        let (node, name, old) = change;
        let is_seen = |pick: fn(&Traces) -> &Names| cascades.iter().any(|c| pick(&c.traces).attributes.contains(&name));
        let new = document.attribute(node, name.as_str());
        if name == "style" && !is_seen(|t| &t.all) {
            self.singles.insert(node);
            return;
        }
        self.note_anchors(document, cascades, node, &|a| a.within.attributes.contains(&name));
        let is_name = name == "class" || name == "id";
        if !is_name || is_seen(|t| &t.all) {
            let is_quiet = name.as_str().starts_with("data-") || name.as_str().starts_with("aria-");
            if !is_quiet || is_seen(|t| &t.all) {
                self.mark_around(document, node);
            }
            return;
        }
        let (old, new) = (words(old), words(new));
        let changed: Vec<Atom> = old.symmetric_difference(&new).map(|w| Atom::new(w)).collect();
        let known = |names: &Names| {
            let list = if name == "id" { &names.ids } else { &names.classes };
            changed.iter().any(|c| list.contains(c))
        };
        self.note_anchors(document, cascades, node, &|a| known(&a.within));
        if cascades.iter().any(|c| known(&c.traces.before)) || document.host(document.tree_root(node)).is_some() {
            self.mark_around(document, node);
        } else if cascades.iter().any(|c| known(&c.traces.all)) {
            self.mark(document, node);
        }
    }

    fn note_state(&mut self, document: &Document, cascades: &[&Cascade], before: &ElementState, after: &ElementState) {
        let is_pointed = before.hovered != after.hovered || before.pressed != after.pressed;
        let is_refocused = before.focused != after.focused;
        let is_retargeted = before.target != after.target;
        let asks_within = |t: &Traces| {
            is_pointed && t.within_has_pointer
                || is_refocused && t.within_has_focus
                || is_retargeted && t.within_has_target
        };
        if cascades.iter().any(|c| asks_within(&c.traces)) || before.scope != after.scope {
            self.anchored.clear();
            self.is_whole = true;
            return;
        }
        let chain = |node: Option<NodeId>| -> Vec<NodeId> {
            node.map_or_else(Vec::new, |n| document.flat_ancestors(n).collect())
        };
        for (old, new) in [(before.hovered, after.hovered), (before.pressed, after.pressed)] {
            if old == new {
                continue;
            }
            let (old, new) = (chain(old), chain(new));
            for (own, other) in [(&old, &new), (&new, &old)] {
                for node in own.iter().filter(|n| !other.contains(n)) {
                    self.mark_touched(document, cascades, *node);
                }
            }
        }
        for (old, new) in [(before.focused, after.focused), (before.target, after.target)] {
            if old == new {
                continue;
            }
            let (old, new) = (chain(old), chain(new));
            for (own, other) in [(&old, &new), (&new, &old)] {
                if let Some(top) = own.iter().rev().find(|n| !other.contains(n)) {
                    self.mark_around(document, *top);
                }
            }
        }
    }

    fn mark_touched(&mut self, document: &Document, cascades: &[&Cascade], node: NodeId) {
        let touched = cascades.iter().map(|c| c.touched_by_state(document, node)).max();
        match touched.unwrap_or(Touched::Nothing) {
            Touched::Nothing => {}
            Touched::Itself => {
                self.singles.insert(node);
            }
            Touched::Branch => self.mark(document, node),
            Touched::Around => self.mark_around(document, node),
        }
    }

    pub fn resize_container(&mut self, node: NodeId, size: (f32, f32)) -> bool {
        self.containers.insert(node, size) != Some(size)
    }

    pub fn disturbed(&self) -> Option<Vec<NodeId>> {
        (!self.is_whole).then(|| self.branches.union(&self.singles).copied().collect())
    }

    pub fn is_branch_dirty(&self, node: NodeId) -> bool {
        self.is_whole || self.branches.contains(&node)
    }

    pub(super) fn reuse(&self, node: NodeId, parent: &Rc<Style>) -> Option<Rc<Style>> {
        let known = self.known.get(&node).filter(|_| !self.singles.contains(&node))?;
        Rc::ptr_eq(&known.parent, parent).then(|| known.style.clone())
    }

    pub(super) fn reuse_pseudo(
        &self,
        node: NodeId,
        pseudo: PseudoElement,
        own: &Rc<Style>,
    ) -> Option<Option<Rc<Style>>> {
        let known = self.pseudos.get(&(node, pseudo))?;
        Rc::ptr_eq(&known.own, own).then(|| known.style.clone())
    }

    pub(super) fn keep_pseudo(
        &mut self,
        node: NodeId,
        pseudo: PseudoElement,
        own: &Rc<Style>,
        style: &Option<Rc<Style>>,
    ) {
        let known = KnownPseudo {
            own: own.clone(),
            style: style.clone(),
        };
        self.pseudos.insert((node, pseudo), known);
    }

    pub(super) fn derived(&mut self, from: &Rc<Style>, how: Derived, make: impl FnOnce() -> Style) -> Rc<Style> {
        let known = self.derived.entry((Rc::as_ptr(from), how)).or_insert_with(|| Known {
            parent: from.clone(),
            style: Rc::new(make()),
        });
        known.style.clone()
    }

    pub(super) fn shared(&self, key: &Key) -> Option<Rc<Style>> {
        self.shared.get(key).map(|k| k.style.clone())
    }

    pub(super) fn share(&mut self, key: Key, parent: &Rc<Style>, style: &Rc<Style>) {
        let known = Known {
            parent: parent.clone(),
            style: style.clone(),
        };
        self.shared.insert(key, known);
    }

    pub(super) fn keep(&mut self, node: NodeId, parent: &Rc<Style>, style: Rc<Style>) -> Rc<Style> {
        let style = match self.known.get(&node) {
            Some(known) if *known.style == *style => known.style.clone(),
            _ => style,
        };
        let known = Known {
            parent: parent.clone(),
            style: style.clone(),
        };
        self.known.insert(node, known);
        style
    }

    pub fn forget_hidden(&mut self, shown: &QuickMap<NodeId, Rc<Style>>) {
        self.known.retain(|node, _| shown.contains_key(node));
        self.pseudos.retain(|(node, _), _| shown.contains_key(node));
    }
}
