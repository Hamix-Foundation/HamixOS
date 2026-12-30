use std::rc::Rc;

use crate::atom::{Atom, QuickMap, QuickSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub u32);

#[derive(Clone, Debug, Default)]
pub struct Control {
    pub value: Option<String>,
    pub checked: Option<bool>,
    pub caret: usize,
    pub shown: bool,
}

#[derive(Clone, Debug)]
pub struct Element {
    pub tag: Atom,
    pub foreign: bool,
    pub attributes: Vec<(Atom, Rc<str>)>,
    pub id: Option<Atom>,
    pub classes: Vec<Atom>,
    pub control: Control,
}

#[derive(Clone, Debug)]
pub enum Content {
    Document,
    Doctype(String),
    Element(Box<Element>),
    Text(String),
    Comment(String),
    Fragment,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub content: Content,
    pub parent: Option<NodeId>,
    pub first_child: Option<NodeId>,
    pub last_child: Option<NodeId>,
    pub previous: Option<NodeId>,
    pub next: Option<NodeId>,
}

#[derive(Clone, Debug)]
pub enum Change {
    All,
    Container(NodeId),
    Control(NodeId),
    Text(NodeId),
    Children(NodeId, NodeId),
    Attribute(NodeId, Atom, Option<Rc<str>>),
}

const MAX_CHANGES: usize = 20_000;

#[derive(Clone, Copy, Debug)]
pub struct Shadow {
    pub root: NodeId,
    pub is_open: bool,
    pub is_declared: bool,
}

#[derive(Clone, Debug)]
pub struct Document {
    nodes: Vec<Node>,
    shadows: QuickMap<NodeId, Shadow>,
    hosts: QuickMap<NodeId, NodeId>,
    defined: QuickSet<Atom>,
    sprites: QuickMap<Rc<str>, NodeId>,
    named: QuickMap<Atom, QuickSet<NodeId>>,
    pub quirks: bool,
    pub version: u64,
    changes: Vec<Change>,
}

pub const ROOT: NodeId = NodeId(0);

impl Element {
    pub fn is_modal(&self) -> bool {
        self.tag.as_str() == "dialog" && self.control.shown && self.has("open")
    }

    pub fn new(tag: Atom, foreign: bool, attributes: Vec<(Atom, Rc<str>)>) -> Self {
        let mut element = Self {
            tag,
            foreign,
            attributes,
            id: None,
            classes: Vec::new(),
            control: Control::default(),
        };
        element.refresh();
        element
    }

    fn refresh(&mut self) {
        self.id = self.get("id").filter(|v| !v.is_empty()).map(Atom::new);
        self.classes = self
            .get("class")
            .map(|v| v.split_ascii_whitespace().map(Atom::new).collect())
            .unwrap_or_default();
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.attributes.iter().find(|(n, _)| *n == name).map(|(_, v)| &**v)
    }

    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn set(&mut self, name: &str, value: &str) {
        let name = Atom::lower(name);
        match self.attributes.iter_mut().find(|(n, _)| *n == name) {
            Some((_, v)) => *v = value.into(),
            None => self.attributes.push((name, value.into())),
        }
        self.refresh();
    }

    pub fn remove(&mut self, name: &str) {
        self.attributes.retain(|(n, _)| *n != name);
        self.refresh();
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        let mut document = Self {
            nodes: Vec::new(),
            shadows: QuickMap::default(),
            hosts: QuickMap::default(),
            defined: QuickSet::default(),
            sprites: QuickMap::default(),
            named: QuickMap::default(),
            quirks: false,
            version: 0,
            changes: Vec::new(),
        };
        document.create(Content::Document);
        document
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.len() <= 1
    }

    pub const fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn create(&mut self, content: Content) -> NodeId {
        let id = NodeId(self.nodes.len() as u32);
        self.nodes.push(Node {
            content,
            parent: None,
            first_child: None,
            last_child: None,
            previous: None,
            next: None,
        });
        self.note_name(id);
        id
    }

    pub fn merge_attributes(&mut self, node: NodeId, attributes: Vec<(Atom, Rc<str>)>) {
        if let Some(element) = self.element_mut(node) {
            for (name, value) in attributes {
                if !element.has(&name) {
                    element.set(&name, &value);
                }
            }
        }
        self.note_name(node);
    }

    fn note_name(&mut self, node: NodeId) {
        if let Some(name) = self.element(node).and_then(|e| e.id) {
            self.named.entry(name).or_default().insert(node);
        }
    }

    pub fn create_element(&mut self, tag: &str) -> NodeId {
        self.create(Content::Element(Box::new(Element::new(
            Atom::lower(tag),
            false,
            Vec::new(),
        ))))
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.0 as usize]
    }

    pub fn holds_element(&self, id: NodeId) -> bool {
        self.nodes
            .get(id.0 as usize)
            .is_some_and(|n| matches!(n.content, Content::Element(_)))
    }

    pub fn element(&self, id: NodeId) -> Option<&Element> {
        match &self.node(id).content {
            Content::Element(element) => Some(element),
            _ => None,
        }
    }

    fn changed(&mut self, at: NodeId, change: impl FnOnce() -> Change) {
        if !self.is_connected(at) {
            return;
        }
        self.version += 1;
        if self.changes.len() < MAX_CHANGES {
            self.changes.push(change());
        } else {
            self.changes = vec![Change::All];
        }
    }

    pub const fn touch(&mut self) {
        self.version += 1;
    }

    pub fn restyle(&mut self) {
        self.version += 1;
        self.changes = vec![Change::All];
    }

    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    pub fn set_attribute(&mut self, id: NodeId, name: &str, value: Option<&str>) {
        let kept = Atom::lower(name);
        let old = self
            .element(id)
            .and_then(|e| e.attributes.iter().find(|(n, _)| *n == kept));
        let old = old.map(|(_, v)| v.clone());
        self.changed(id, || Change::Attribute(id, kept, old));
        if let Content::Element(element) = &mut self.node_mut(id).content {
            match value {
                Some(value) => element.set(name, value),
                None => element.remove(name),
            }
        }
        if kept == "id" {
            self.note_name(id);
        }
    }

    pub fn element_mut(&mut self, id: NodeId) -> Option<&mut Element> {
        self.changed(id, || Change::Control(id));
        match &mut self.node_mut(id).content {
            Content::Element(element) => Some(element),
            _ => None,
        }
    }

    pub fn text(&self, id: NodeId) -> Option<&str> {
        match &self.node(id).content {
            Content::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn text_mut(&mut self, id: NodeId) -> Option<&mut String> {
        let parent = self.parent(id).unwrap_or(id);
        self.changed(id, || Change::Text(parent));
        match &mut self.node_mut(id).content {
            Content::Text(text) | Content::Comment(text) => Some(text),
            _ => None,
        }
    }

    pub fn tag(&self, id: NodeId) -> &'static str {
        self.element(id).map_or("", |e| e.tag.as_str())
    }

    pub fn is(&self, id: NodeId, tag: &str) -> bool {
        self.tag(id) == tag
    }

    pub fn attribute(&self, id: NodeId, name: &str) -> Option<&str> {
        self.element(id).and_then(|e| e.get(name))
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.node(id).parent
    }

    pub fn detach(&mut self, id: NodeId) {
        if let Some(parent) = self.parent(id) {
            self.changed(parent, || Change::Children(parent, id));
        }
        let node = self.node_mut(id);
        let (parent, previous, next) = (node.parent.take(), node.previous.take(), node.next.take());
        if let Some(previous) = previous {
            self.node_mut(previous).next = next;
        }
        if let Some(next) = next {
            self.node_mut(next).previous = previous;
        }
        if let Some(parent) = parent {
            let parent = self.node_mut(parent);
            if parent.first_child == Some(id) {
                parent.first_child = next;
            }
            if parent.last_child == Some(id) {
                parent.last_child = previous;
            }
        }
    }

    pub fn append(&mut self, parent: NodeId, child: NodeId) -> bool {
        self.insert_before(parent, child, None)
    }

    pub fn insert_before(&mut self, parent: NodeId, child: NodeId, before: Option<NodeId>) -> bool {
        if self.composed_contains(child, parent) || before.is_some_and(|b| self.parent(b) != Some(parent)) {
            return false;
        }
        if before == Some(child) {
            return true;
        }
        if matches!(self.node(child).content, Content::Fragment) {
            let children: Vec<NodeId> = self.children(child).collect();
            children.into_iter().for_each(|c| {
                self.insert_before(parent, c, before);
            });
            return true;
        }
        self.detach(child);
        let previous = match before {
            Some(before) => self.node(before).previous,
            None => self.node(parent).last_child,
        };
        let node = self.node_mut(child);
        node.parent = Some(parent);
        node.previous = previous;
        node.next = before;
        match previous {
            Some(previous) => self.node_mut(previous).next = Some(child),
            None => self.node_mut(parent).first_child = Some(child),
        }
        match before {
            Some(before) => self.node_mut(before).previous = Some(child),
            None => self.node_mut(parent).last_child = Some(child),
        }
        self.changed(parent, || Change::Children(parent, child));
        true
    }

    pub fn append_text(&mut self, parent: NodeId, text: &str) {
        self.changed(parent, || Change::Text(parent));
        if let Some(last) = self.node(parent).last_child
            && let Content::Text(existing) = &mut self.node_mut(last).content
        {
            existing.push_str(text);
            return;
        }
        let node = self.create(Content::Text(text.into()));
        self.append(parent, node);
    }

    pub fn clear_children(&mut self, id: NodeId) {
        while let Some(child) = self.node(id).first_child {
            self.detach(child);
        }
    }

    pub fn contains(&self, ancestor: NodeId, node: NodeId) -> bool {
        self.ancestors(node).any(|a| a == ancestor)
    }

    pub fn is_connected(&self, id: NodeId) -> bool {
        self.composed_contains(ROOT, id)
    }

    pub fn attach_shadow(&mut self, host: NodeId, is_open: bool, is_declared: bool) -> NodeId {
        self.changed(host, || Change::Children(host, host));
        let root = self.create(Content::Fragment);
        self.shadows.insert(
            host,
            Shadow {
                root,
                is_open,
                is_declared,
            },
        );
        self.hosts.insert(root, host);
        root
    }

    pub fn claim_shadow(&mut self, host: NodeId) -> Option<NodeId> {
        let shadow = self.shadows.get_mut(&host).filter(|s| s.is_declared)?;
        shadow.is_declared = false;
        Some(shadow.root)
    }

    pub fn has_shadows(&self) -> bool {
        !self.shadows.is_empty()
    }

    pub fn shadow(&self, host: NodeId) -> Option<Shadow> {
        self.shadows.get(&host).copied()
    }

    pub fn host(&self, root: NodeId) -> Option<NodeId> {
        self.hosts.get(&root).copied()
    }

    pub fn shadow_roots(&self) -> Vec<NodeId> {
        let mut roots: Vec<NodeId> = self.hosts.keys().copied().filter(|r| self.is_connected(*r)).collect();
        roots.sort_unstable();
        roots
    }

    pub fn define(&mut self, tag: &str) {
        self.restyle();
        self.defined.insert(Atom::new(tag));
    }

    pub fn is_custom(&self, element: &Element) -> bool {
        !element.foreign && element.tag.as_str().contains('-') && self.defined.contains(&element.tag)
    }

    pub fn is_defined(&self, element: &Element) -> bool {
        element.foreign || !element.tag.as_str().contains('-') || self.defined.contains(&element.tag)
    }

    pub fn tree_root(&self, id: NodeId) -> NodeId {
        self.ancestors(id).last().unwrap_or(id)
    }

    pub fn composed_ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(id), |id| self.parent(*id).or_else(|| self.host(*id)))
    }

    pub fn composed_contains(&self, ancestor: NodeId, node: NodeId) -> bool {
        self.composed_ancestors(node).any(|a| a == ancestor)
    }

    pub fn composed_descendants(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut pending = vec![id];
        while let Some(top) = pending.pop() {
            pending.extend(self.shadow(top).map(|s| s.root));
            for node in self.descendants(top) {
                out.push(node);
                pending.extend(self.shadow(node).map(|s| s.root));
            }
        }
        out
    }

    fn slot_name(&self, node: NodeId) -> Option<&str> {
        match &self.node(node).content {
            Content::Element(element) => Some(element.get("slot").unwrap_or("")),
            Content::Text(_) => Some(""),
            _ => None,
        }
    }

    fn slot_named(&self, root: NodeId, name: &str) -> Option<NodeId> {
        self.descendants(root)
            .find(|n| self.is(*n, "slot") && self.attribute(*n, "name").unwrap_or("") == name)
    }

    pub fn assigned_slot(&self, node: NodeId) -> Option<NodeId> {
        let shadow = self.shadow(self.parent(node)?)?;
        self.slot_named(shadow.root, self.slot_name(node)?)
    }

    pub fn assigned(&self, slot: NodeId) -> Vec<NodeId> {
        let root = self.tree_root(slot);
        let Some(host) = self.host(root) else {
            return Vec::new();
        };
        let name = self.attribute(slot, "name").unwrap_or("");
        if self.slot_named(root, name) != Some(slot) {
            return Vec::new();
        }
        self.children(host)
            .filter(|c| self.slot_name(*c) == Some(name))
            .collect()
    }

    fn flat_parent(&self, node: NodeId) -> Option<NodeId> {
        let parent = self.parent(node).or_else(|| self.host(node))?;
        match self.shadows.contains_key(&parent) {
            true => self.assigned_slot(node).or(Some(parent)),
            false => Some(parent),
        }
    }

    pub fn flat_ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(id), |id| self.flat_parent(*id))
    }

    pub fn flat_contains(&self, ancestor: NodeId, node: NodeId) -> bool {
        self.flat_ancestors(node).any(|a| a == ancestor)
    }

    pub fn flat_children(&self, id: NodeId) -> Vec<NodeId> {
        if let Some(shadow) = self.shadow(id) {
            return self.children(shadow.root).collect();
        }
        let assigned = match self.has_shadows() && self.is(id, "slot") {
            true => self.assigned(id),
            false => Vec::new(),
        };
        match assigned.is_empty() {
            true => self.children(id).collect(),
            false => assigned,
        }
    }

    pub fn children(&self, id: NodeId) -> impl DoubleEndedIterator<Item = NodeId> + '_ {
        Children {
            document: self,
            front: self.node(id).first_child,
            back: self.node(id).last_child,
        }
    }

    pub fn child_elements(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.children(id).filter(|c| self.element(*c).is_some())
    }

    pub fn ancestors(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(id), |id| self.parent(*id))
    }

    pub fn next_in_tree(&self, id: NodeId, within: NodeId) -> Option<NodeId> {
        if let Some(child) = self.node(id).first_child {
            return Some(child);
        }
        let mut at = id;
        while at != within {
            if let Some(next) = self.node(at).next {
                return Some(next);
            }
            at = self.parent(at)?;
        }
        None
    }

    pub fn descendants(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.next_in_tree(id, id), move |at| self.next_in_tree(*at, id))
    }

    pub fn find(&self, within: NodeId, tag: &str) -> Option<NodeId> {
        self.descendants(within).find(|id| self.is(*id, tag))
    }

    pub fn by_id(&self, id: &str) -> Option<NodeId> {
        self.by_id_within(ROOT, id)
    }

    pub fn by_id_within(&self, root: NodeId, id: &str) -> Option<NodeId> {
        let name = Atom::new(id);
        let is_bearer = |n: &NodeId| self.element(*n).is_some_and(|e| e.id == Some(name));
        let is_inside = |n: &NodeId| *n != root && self.ancestors(*n).any(|a| a == root);
        let bearers = self.named.get(&name)?;
        let mut found = bearers.iter().filter(|n| is_bearer(n) && is_inside(n));
        let first = found.next()?;
        match found.next() {
            None => Some(*first),
            Some(_) => self.descendants(root).find(is_bearer),
        }
    }

    pub fn root_element(&self) -> Option<NodeId> {
        self.child_elements(ROOT).next()
    }

    pub fn body(&self) -> Option<NodeId> {
        let root = self.root_element()?;
        self.child_elements(root).find(|c| self.is(*c, "body"))
    }

    pub fn head(&self) -> Option<NodeId> {
        let root = self.root_element()?;
        self.child_elements(root).find(|c| self.is(*c, "head"))
    }

    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        if let Some(text) = self.text(id) {
            out.push_str(text);
        }
        for node in self.descendants(id) {
            if let Some(text) = self.text(node) {
                out.push_str(text);
            }
        }
        out
    }

    pub fn title(&self) -> Option<String> {
        let title = self.find(ROOT, "title")?;
        let text = self.text_content(title);
        let words: Vec<&str> = text.split_whitespace().collect();
        (!words.is_empty()).then(|| words.join(" "))
    }

    pub fn has_sprite(&self, address: &str) -> bool {
        self.sprites.contains_key(address)
    }

    pub fn add_sprite(&mut self, address: Rc<str>, other: &Self) {
        let root = self.import(other, ROOT);
        self.sprites.insert(address, root);
    }

    fn import(&mut self, other: &Self, id: NodeId) -> NodeId {
        let content = match &other.node(id).content {
            Content::Document => Content::Fragment,
            content => content.clone(),
        };
        let copy = self.create(content);
        for child in other.children(id) {
            let child = self.import(other, child);
            self.append(copy, child);
        }
        copy
    }

    pub fn used(&self, node: NodeId) -> Result<NodeId, Option<&str>> {
        let element = self.element(node).ok_or(None)?;
        let href = element.get("href").or(element.get("xlink:href")).ok_or(None)?;
        let (address, id) = href.trim().split_once('#').ok_or(None)?;
        if address.is_empty() {
            let near = self.by_id_within(self.tree_root(node), id);
            return near.or_else(|| self.by_id(id)).ok_or(None);
        }
        match self.sprites.get(address) {
            Some(root) => self.by_id_within(*root, id).ok_or(None),
            None => Err(Some(address)),
        }
    }

    pub fn copy(&mut self, id: NodeId, deep: bool) -> NodeId {
        let content = self.node(id).content.clone();
        let copy = self.create(content);
        if deep {
            let children: Vec<NodeId> = self.children(id).collect();
            for child in children {
                let child = self.copy(child, true);
                self.append(copy, child);
            }
        }
        copy
    }
}

struct Children<'a> {
    document: &'a Document,
    front: Option<NodeId>,
    back: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<NodeId> {
        let id = self.front?;
        match self.back == Some(id) {
            true => (self.front, self.back) = (None, None),
            false => self.front = self.document.node(id).next,
        }
        Some(id)
    }
}

impl DoubleEndedIterator for Children<'_> {
    fn next_back(&mut self) -> Option<NodeId> {
        let id = self.back?;
        match self.front == Some(id) {
            true => (self.front, self.back) = (None, None),
            false => self.back = self.document.node(id).previous,
        }
        Some(id)
    }
}
