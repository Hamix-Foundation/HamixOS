use std::collections::HashSet;
use std::rc::Rc;

use super::cascade::{Cascade, Scopes};
use super::property::Declaration;
use super::selector::{Combinator, ElementState, Reach, Selector, Simple};
use super::style::Style;
use crate::atom::{Atom, QuickMap};
use crate::dom::{Change, Content, Document, Element, NodeId, ROOT};

const MAX_SHARED: usize = 20_000;
const MAX_DIRTY: usize = 4_000;

#[derive(Default)]
pub struct Names {
    ids: HashSet<Atom>,
    classes: HashSet<Atom>,
    tags: HashSet<Atom>,
    attributes: HashSet<Atom>,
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

#[derive(Default)]
pub struct Traces {
    all: Names,
    within: Names,
    before: Names,
    looks_within: bool,
    within_is_loose: bool,
    within_has_state: bool,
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
                self.looks_within = true;
                for (_, selector) in list {
                    self.note(selector);
                    let sees_state = |s: &Simple| {
                        matches!(
                            s,
                            Simple::Hover | Simple::Active | Simple::Focus | Simple::FocusWithin | Simple::Target
                        )
                    };
                    self.within_has_state |= selector.uses(&sees_state);
                    for (_, simples) in &selector.compounds {
                        self.within_is_loose |= !self.within.note_all(simples);
                    }
                }
            }
            Simple::Empty => self.sees_empty = true,
            _ => {}
        }
    }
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

#[derive(Default)]
pub struct StyleStore {
    cascade: Option<Rc<Scopes>>,
    state: ElementState,
    known: QuickMap<NodeId, Known>,
    shared: QuickMap<Key, Known>,
    branches: HashSet<NodeId>,
    singles: HashSet<NodeId>,
    is_whole: bool,
    pub(super) containers: QuickMap<NodeId, (f32, f32)>,
}

fn words(text: Option<&str>) -> HashSet<&str> {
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
        if !is_same {
            self.known.clear();
            self.cascade = Some(scopes.clone());
        }
        let before = std::mem::replace(&mut self.state, state);
        if self.is_whole {
            return;
        }
        let cascades = scopes.each();
        for change in changes {
            self.note(document, &cascades, change);
            if self.is_whole || self.branches.len() > MAX_DIRTY {
                self.is_whole = true;
                return;
            }
        }
        if before != state {
            self.note_state(document, &cascades, &before, &state);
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
        let looks_within = |test: &dyn Fn(&Names) -> bool| {
            cascades
                .iter()
                .any(|c| c.traces.looks_within && (c.traces.within_is_loose || test(&c.traces.within)))
        };
        match change {
            Change::All => self.is_whole = true,
            Change::Container(node) => self.mark(document, *node),
            Change::Control(node) => match looks_within(&|_| true) {
                true => self.is_whole = true,
                false => self.mark_around(document, *node),
            },
            Change::Text(parent) => {
                if cascades.iter().any(|c| c.traces.sees_empty) {
                    self.mark_around(document, *parent);
                }
            }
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
                if document.element(*child).is_some() && looks_within(&describes) {
                    self.is_whole = true;
                    return;
                }
                self.mark(document, *parent);
                if cascades.iter().any(|c| c.traces.sees_empty) && document.element(*parent).is_some() {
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
        let looks_within = cascades.iter().any(|c| c.traces.looks_within);
        if looks_within && is_seen(|t| &t.within) {
            self.is_whole = true;
            return;
        }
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
        if cascades
            .iter()
            .any(|c| c.traces.looks_within && known(&c.traces.within))
        {
            self.is_whole = true;
        } else if cascades.iter().any(|c| known(&c.traces.before)) || document.host(document.tree_root(node)).is_some()
        {
            self.mark_around(document, node);
        } else if cascades.iter().any(|c| known(&c.traces.all)) {
            self.mark(document, node);
        }
    }

    fn note_state(&mut self, document: &Document, cascades: &[&Cascade], before: &ElementState, after: &ElementState) {
        if cascades.iter().any(|c| c.traces.within_has_state) || before.scope != after.scope {
            self.is_whole = true;
            return;
        }
        let pairs = [
            (before.hovered, after.hovered),
            (before.pressed, after.pressed),
            (before.focused, after.focused),
            (before.target, after.target),
        ];
        for (old, new) in pairs.into_iter().filter(|(old, new)| old != new) {
            let chain = |node: Option<NodeId>| -> Vec<NodeId> {
                node.map_or_else(Vec::new, |n| document.flat_ancestors(n).collect())
            };
            let (old, new) = (chain(old), chain(new));
            for (own, other) in [(&old, &new), (&new, &old)] {
                if let Some(top) = own.iter().rev().find(|n| !other.contains(n)) {
                    self.mark_around(document, *top);
                }
            }
        }
    }

    pub fn resize_container(&mut self, node: NodeId, size: (f32, f32)) -> bool {
        self.containers.insert(node, size) != Some(size)
    }

    pub fn is_branch_dirty(&self, node: NodeId) -> bool {
        self.is_whole || self.branches.contains(&node)
    }

    pub(super) fn reuse(&self, node: NodeId, parent: &Rc<Style>) -> Option<Rc<Style>> {
        let known = self.known.get(&node).filter(|_| !self.singles.contains(&node))?;
        Rc::ptr_eq(&known.parent, parent).then(|| known.style.clone())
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
    }
}
