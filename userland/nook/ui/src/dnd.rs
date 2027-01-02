use crate::ui::{NodeId, Response, Ui};

const PULL: i32 = 6;

#[derive(Clone, Copy)]
pub(crate) struct Held {
    source: Option<NodeId>,
    from: (i32, i32),
    is_dragged: bool,
    is_away: bool,
    over: Option<NodeId>,
}

impl Ui {
    pub(crate) fn take_hold(&mut self, under: NodeId, at: (i32, i32)) {
        self.held = self.nearest(under, |node| node.spec.draggable).map(|source| Held {
            source: Some(source),
            from: at,
            is_dragged: false,
            is_away: false,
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
            if let Some(source) = held.source {
                self.set_class(source, "dragging", true);
            }
        }
        let is_own = |target: NodeId| held.source.is_some_and(|source| self.contains(source, target));
        let under = self.node_at(x, y).filter(|_| !held.is_away);
        let over = under.and_then(|hit| {
            self.nearest(hit, |node| node.spec.accepts_drops)
                .filter(|&target| !is_own(target))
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
        if let Some(source) = held.source {
            self.set_class(source, "dragging", false);
        }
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
        let ends = held.source.zip(held.over);
        let dropped = ends.filter(|&(source, target)| self.exists(target) && self.exists(source));
        Some(dropped.map(|(source, target)| Response::Dropped(source, target)))
    }

    pub fn carried_node(&self) -> Option<NodeId> {
        self.held.filter(|held| held.is_dragged)?.source
    }

    pub fn carry_away(&mut self, is_away: bool) {
        if let Some(held) = &mut self.held {
            held.is_away = is_away;
        }
    }

    pub fn carry_from_outside(&mut self, x: i32, y: i32) {
        self.held.get_or_insert(Held {
            source: None,
            from: (x, y),
            is_dragged: true,
            is_away: false,
            over: None,
        });
        self.carry(x, y);
    }

    pub fn receive(&mut self) -> Option<NodeId> {
        let held = self.held?;
        self.cancel_drag();
        held.over.filter(|&target| self.exists(target))
    }
}
