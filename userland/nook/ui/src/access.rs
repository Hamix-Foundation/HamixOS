use alloc::string::String;
use alloc::vec::Vec;

use hxdraw::Rect;

use crate::ui::{NodeId, Role, Ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Window,
    Group,
    Label,
    Image,
    Button,
    ListItem,
    List,
    TextField,
    Password,
    CheckBox,
    RadioButton,
    Slider,
    DropDown,
    SpinBox,
    Progress,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accessible {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub kind: Kind,
    pub name: String,
    pub value: String,
    pub frame: Rect,
    pub is_focused: bool,
    pub is_checked: bool,
    pub is_disabled: bool,
}

impl Ui {
    fn kind_of(&self, id: NodeId) -> Kind {
        let spec = &self.nodes[id].spec;
        match spec.role {
            Role::Button => Kind::Button,
            Role::Item => Kind::ListItem,
            Role::Scroll => Kind::List,
            Role::Editor if spec.masked => Kind::Password,
            Role::Editor => Kind::TextField,
            Role::Toggle => Kind::CheckBox,
            Role::Radio => Kind::RadioButton,
            Role::Slider | Role::Field => Kind::Slider,
            Role::Dropdown => Kind::DropDown,
            Role::Spin => Kind::SpinBox,
            Role::Plain if self.nodes[id].parent.is_none() => Kind::Window,
            Role::Plain if spec.tag == "progressbar" => Kind::Progress,
            Role::Plain if !spec.text.is_empty() => Kind::Label,
            Role::Plain if spec.icon.is_some() => Kind::Image,
            Role::Plain => Kind::Group,
        }
    }

    fn words_in(&self, id: NodeId, words: &mut String) {
        let node = &self.nodes[id];
        if node.spec.hidden {
            return;
        }
        if !node.spec.text.is_empty() && node.spec.role != Role::Editor {
            if !words.is_empty() {
                words.push(' ');
            }
            words.push_str(&node.spec.text);
        }
        for &child in &node.children {
            self.words_in(child, words);
        }
    }

    fn name_of(&self, id: NodeId, kind: Kind) -> String {
        let spec = &self.nodes[id].spec;
        let mut name = String::new();
        match kind {
            Kind::Window | Kind::Group | Kind::List => {}
            Kind::TextField | Kind::Password => {
                name.extend(spec.placeholder.as_deref());
            }
            Kind::SpinBox | Kind::DropDown => {}
            _ => self.words_in(id, &mut name),
        }
        if name.is_empty() {
            name.extend(spec.tooltip.as_deref());
        }
        name
    }

    fn value_of(&self, id: NodeId, kind: Kind) -> String {
        let spec = &self.nodes[id].spec;
        match kind {
            Kind::TextField => spec.text.clone(),
            Kind::Slider | Kind::Progress | Kind::SpinBox => alloc::format!("{}/{}", spec.level.value, spec.level.max),
            Kind::DropDown => self
                .chosen(id)
                .and_then(|i| self.choices(id).get(i).cloned())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    pub fn describe(&self) -> Vec<Accessible> {
        let mut told = Vec::new();
        let mut stack = alloc::vec![(crate::ui::ROOT, None)];
        while let Some((id, parent)) = stack.pop() {
            let node = &self.nodes[id];
            if self.style(id).map_or(node.spec.hidden, |style| style.hidden) {
                continue;
            }
            let kind = self.kind_of(id);
            let is_whole = !matches!(kind, Kind::Window | Kind::Group | Kind::List);
            if kind != Kind::Group {
                told.push(Accessible {
                    id,
                    parent,
                    kind,
                    name: self.name_of(id, kind),
                    value: self.value_of(id, kind),
                    frame: node.frame,
                    is_focused: self.focused() == Some(id),
                    is_checked: node.spec.checked,
                    is_disabled: node.spec.disabled,
                });
            }
            if !is_whole {
                let parent = if kind == Kind::Group { parent } else { Some(id) };
                stack.extend(node.children.iter().rev().map(|&child| (child, parent)));
            }
        }
        told
    }
}
