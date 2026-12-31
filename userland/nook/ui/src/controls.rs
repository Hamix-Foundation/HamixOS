use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::icons;
use crate::ui::{NodeId, Part, Response, Role, Spec, Ui};

#[derive(Default)]
pub(crate) struct Choices {
    labels: Vec<String>,
    chosen: usize,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Span {
    lowest: u32,
    step: u32,
}

impl Ui {
    pub fn add_dropdown(&mut self, parent: NodeId, labels: &[&str], chosen: usize) -> NodeId {
        let id = self.add(parent, Spec::new("dropdown").row().role(Role::Dropdown));
        let label = self.add(id, Spec::label("").grow(1).shrink());
        self.add(id, Spec::image(&icons::NEXT_LEVEL));
        if let Some(node) = self.nodes.get_mut(id) {
            node.choices = Some(Box::new(Choices {
                labels: labels.iter().map(|&l| String::from(l)).collect(),
                chosen: 0,
            }));
            self.set_text(label, labels.first().copied().unwrap_or(""));
            self.choose(id, chosen);
        }
        id
    }

    pub fn is_dropdown(&self, id: NodeId) -> bool {
        self.nodes.get(id).is_some_and(|node| node.choices.is_some())
    }

    pub fn choices(&self, id: NodeId) -> &[String] {
        self.nodes
            .get(id)
            .and_then(|node| node.choices.as_ref())
            .map_or(&[], |choices| &choices.labels)
    }

    pub fn chosen(&self, id: NodeId) -> Option<usize> {
        let choices = self.nodes.get(id)?.choices.as_ref()?;
        (!choices.labels.is_empty()).then_some(choices.chosen)
    }

    pub fn choose(&mut self, id: NodeId, index: usize) -> bool {
        let Some(choices) = self.nodes.get_mut(id).and_then(|node| node.choices.as_mut()) else {
            return false;
        };
        let Some(text) = choices.labels.get(index).cloned() else {
            return false;
        };
        let changed = choices.chosen != index;
        choices.chosen = index;
        if let Some(&label) = self.children(id).first() {
            self.set_text(label, &text);
        }
        changed
    }

    pub(crate) fn step_choice(&mut self, id: NodeId, forward: bool) -> Option<Response> {
        let current = self.chosen(id)?;
        let next = match forward {
            true => current + 1,
            false => current.checked_sub(1)?,
        };
        self.choose(id, next).then_some(Response::Changed(id))
    }

    pub fn add_spinbox(&mut self, parent: NodeId, value: u32, lowest: u32, highest: u32, step: u32) -> NodeId {
        let id = self.add(parent, Spec::new("spinbox").row().role(Role::Spin));
        let less = Spec::button("−").class("spin").part(Part::Less);
        self.add(id, less);
        self.add(id, Spec::label("").class("spin-value").grow(1));
        let more = Spec::button("+").class("spin").part(Part::More);
        self.add(id, more);
        if let Some(node) = self.nodes.get_mut(id) {
            node.span = Span {
                lowest: lowest.min(highest),
                step: step.max(1),
            };
            node.spec.level.max = highest;
        }
        self.set_value(id, value);
        id
    }

    pub fn set_value(&mut self, id: NodeId, value: u32) {
        let Some(node) = self.nodes.get_mut(id).filter(|node| node.spec.role == Role::Spin) else {
            return;
        };
        let value = value.clamp(node.span.lowest, node.spec.level.max);
        node.spec.level.value = value;
        if let Some(&label) = self.children(id).get(1) {
            self.set_text(label, &value.to_string());
        }
    }

    pub(crate) fn spin(&mut self, id: NodeId, more: bool) -> Option<Response> {
        let node = self.nodes.get(id)?;
        let (value, step) = (node.spec.level.value, node.span.step);
        let next = match more {
            true => value.saturating_add(step),
            false => value.saturating_sub(step),
        };
        self.set_value(id, next);
        (self.level(id) != value).then_some(Response::Changed(id))
    }
}
