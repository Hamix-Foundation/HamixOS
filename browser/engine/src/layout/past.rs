use std::rc::Rc;

use super::frame::{Frame, FrameId, Kind, Source};
use super::reuse::{inherited, rename};
use crate::atom::QuickSet;
use crate::css::Style;
use crate::dom::{Change, Document, NodeId, ROOT};
use crate::resources::Resources;
use crate::svg::Looks;

const NOWHERE: u32 = u32::MAX;

pub struct Past {
    pub frames: Vec<Frame>,
    pub looks: Looks,
    spots: Vec<u32>,
    stirred: QuickSet<NodeId>,
}

fn is_far_reaching(document: &Document, node: NodeId) -> bool {
    let is_drawn = document.flat_ancestors(node).any(|n| document.is(n, "svg"));
    is_drawn || matches!(document.tag(node), "base" | "slot" | "source")
}

impl Past {
    pub fn new(frames: Vec<Frame>, looks: Looks, document: &Document) -> Self {
        let mut spots = vec![NOWHERE; document.node_count()];
        for (index, frame) in frames.iter().enumerate() {
            let place = frame.reach.and(frame.node).and_then(|n| spots.get_mut(n.0 as usize));
            if let Some(place) = place {
                *place = index as u32;
            }
        }
        Self {
            frames,
            looks,
            spots,
            stirred: QuickSet::default(),
        }
    }

    pub fn stir(&mut self, document: &Document, node: NodeId) {
        for above in document.flat_ancestors(node) {
            if !self.stirred.insert(above) {
                break;
            }
        }
    }

    pub fn stir_changed(&mut self, document: &Document, changes: &[Change]) -> bool {
        for change in changes {
            let (node, other) = match change {
                Change::All => return false,
                Change::Container(node) | Change::Control(node) | Change::Text(node) => (*node, None),
                Change::Children(parent, child) => (*parent, Some(*child)),
                Change::Attribute(_, name, _) if *name == "slot" => return false,
                Change::Attribute(node, ..) => (*node, None),
            };
            if document.shadow(node).is_some() || is_far_reaching(document, node) {
                return false;
            }
            self.stir(document, node);
            if let Some(child) = other {
                let holds_slot = || document.descendants(child).any(|n| document.is(n, "slot"));
                if is_far_reaching(document, child) || (document.has_shadows() && holds_slot()) {
                    return false;
                }
                self.forget_detached(document, child);
                self.stir(document, child);
            }
        }
        true
    }

    fn forget_detached(&mut self, document: &Document, node: NodeId) {
        if document.flat_ancestors(node).any(|n| n == ROOT) {
            return;
        }
        let mut stack = vec![node];
        while let Some(node) = stack.pop() {
            self.looks.styles.remove(&node);
            self.looks.clones.remove(&node);
            stack.extend(document.children(node));
            stack.extend(document.shadow(node).map(|s| s.root));
        }
    }

    pub fn stir_pictures(&mut self, document: &Document, resources: &Resources) {
        let mut news = Vec::new();
        for frame in &self.frames {
            let Kind::Replaced(replaced) = &frame.kind else {
                continue;
            };
            let Source::Image(url) = &replaced.source else {
                continue;
            };
            let size = resources.size(url);
            let is_same = (replaced.width, replaced.height) == (size.map(|s| s.0), size.map(|s| s.1));
            if !is_same || resources.has_failed(url) {
                news.push(self.owner(frame));
            }
        }
        news.into_iter().flatten().for_each(|n| self.stir(document, n));
    }

    fn owner(&self, frame: &Frame) -> Option<NodeId> {
        let parent = |f: &&Frame| f.parent.map(|p| &self.frames[p.0 as usize]);
        std::iter::successors(Some(frame), parent).find_map(|f| f.node)
    }

    pub fn is_calm(&self, node: NodeId) -> bool {
        !self.stirred.contains(&node) && self.spots.get(node.0 as usize).is_some_and(|s| *s != NOWHERE)
    }

    pub fn move_into(&mut self, node: NodeId, fresh: &mut Vec<Frame>, blank: &Frame) -> Option<FrameId> {
        let index = *self.spots.get(node.0 as usize).filter(|s| **s != NOWHERE)?;
        let (before, after) = self.frames[index as usize].reach?;
        let start = index - before;
        let by = (fresh.len() as u32).wrapping_sub(start);
        for old in start..=index + after {
            let mut frame = std::mem::replace(&mut self.frames[old as usize], blank.clone());
            frame.kept_from = Some(FrameId(old));
            (frame.alone, frame.flowed) = (inherited(frame.alone), inherited(frame.flowed));
            if by != 0 {
                let shifted = |id: FrameId| FrameId(id.0.wrapping_add(by));
                frame.parent = frame.parent.map(shifted);
                frame.legend = frame.legend.map(shifted);
                frame.children.iter_mut().for_each(|c| *c = shifted(*c));
                rename(&mut frame, shifted);
            }
            fresh.push(frame);
        }
        self.spots[node.0 as usize] = NOWHERE;
        Some(FrameId(index.wrapping_add(by)))
    }
}

pub fn blank(style: &Rc<Style>) -> Frame {
    Frame::new(None, style.clone(), Kind::Break)
}
