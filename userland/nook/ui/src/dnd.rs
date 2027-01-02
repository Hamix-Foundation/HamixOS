use crate::ui::{NodeId, Response, Ui};

const PULL: i32 = 6;

#[derive(Clone, Copy)]
pub(crate) struct Held {
    source: NodeId,
    from: (i32, i32),
    is_dragged: bool,
    over: Option<NodeId>,
}

impl Ui {
    pub(crate) fn take_hold(&mut self, under: NodeId, at: (i32, i32)) {
        self.held = self.nearest(under, |node| node.spec.draggable).map(|source| Held {
            source,
            from: at,
            is_dragged: false,
            over: None,
        });
    }

    pub fn accept_drops(&mut self, id: NodeId) {
        if let Some(node) = self.nodes.get_mut(id) {
            node.spec.accepts_drops = true;
        }
    }

    pub fn is_carrying(&self) -> bool {
        self.held.is_some_and(|held| held.is_dragged)
    }

    pub(crate) fn carry(&mut self, x: i32, y: i32) -> bool {
        let Some(mut held) = self.held else {
            return false;
        };
        if !held.is_dragged {
            if (x - held.from.0).abs().max((y - held.from.1).abs()) <= PULL {
                return false;
            }
            held.is_dragged = true;
            self.set_class(held.source, "dragging", true);
        }
        let source = held.source;
        let over = self.node_at(x, y).and_then(|hit| {
            self.nearest(hit, |node| node.spec.accepts_drops)
                .filter(|&target| !self.contains(source, target))
        });
        if over != held.over {
            if let Some(old) = held.over {
                self.set_class(old, "drop-target", false);
            }
            if let Some(new) = over {
                self.set_class(new, "drop-target", true);
            }
            held.over = over;
        }
        self.held = Some(held);
        true
    }

    pub fn cancel_drag(&mut self) -> bool {
        let Some(held) = self.held.take().filter(|held| held.is_dragged) else {
            return false;
        };
        self.set_class(held.source, "dragging", false);
        if let Some(over) = held.over {
            self.set_class(over, "drop-target", false);
        }
        self.pressed = None;
        true
    }

    pub(crate) fn drop_held(&mut self) -> Option<Option<Response>> {
        let held = self.held?;
        if !self.cancel_drag() {
            return None;
        }
        let dropped = held
            .over
            .filter(|&target| self.exists(target) && self.exists(held.source))
            .map(|target| Response::Dropped(held.source, target));
        Some(dropped)
    }
}
