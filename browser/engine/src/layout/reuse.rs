use std::rc::Rc;

use super::frame::{Frame, FrameId, Kind, Laid};
use super::inline::{Line, Piece, Pieces};
use crate::atom::QuickMap;
use crate::dom::Document;

fn holds_the_same(a: &Kind, b: &Kind) -> bool {
    match (a, b) {
        (Kind::Block, Kind::Block) | (Kind::Inline, Kind::Inline) | (Kind::Break, Kind::Break) => true,
        (Kind::Text(a), Kind::Text(b)) => a == b,
        (Kind::Replaced(a), Kind::Replaced(b)) => (&a.source, a.width, a.height) == (&b.source, b.width, b.height),
        _ => false,
    }
}

fn takes_the_same_room(laid: &Frame, fresh: &Frame) -> bool {
    (laid.node, laid.anonymous, laid.slot, laid.parent, laid.span)
        == (fresh.node, fresh.anonymous, fresh.slot, fresh.parent, fresh.span)
        && laid.children == fresh.children
        && laid.marker == fresh.marker
        && holds_the_same(&laid.kind, &fresh.kind)
        && laid.style.lays_out_like(&fresh.style)
}

pub fn repaint_only(laid: &mut [Frame], fresh: &[Frame]) -> bool {
    let is_same_shape = laid.len() == fresh.len() && laid.iter().zip(fresh).all(|(a, b)| takes_the_same_room(a, b));
    if is_same_shape {
        laid.iter_mut().zip(fresh).for_each(|(a, b)| a.style = b.style.clone());
    }
    is_same_shape
}

struct Heir<'a> {
    laid: &'a mut [Frame],
    fresh: &'a mut [Frame],
    document: &'a Document,
    moved: Vec<(FrameId, FrameId)>,
}

fn is_counterpart(laid: &Frame, fresh: &Frame) -> bool {
    (laid.node, laid.anonymous, laid.slot) == (fresh.node, fresh.anonymous, fresh.slot)
}

fn new_name(id: FrameId, names: &[(FrameId, FrameId)]) -> FrameId {
    let at = names.binary_search_by_key(&id, |(old, _)| *old);
    at.map_or(id, |at| names[at].1)
}

fn renamed_piece(piece: Piece, name: impl Fn(FrameId) -> FrameId) -> Piece {
    match piece {
        Piece::Word {
            owner,
            start,
            end,
            width,
            breaks,
        } => Piece::Word {
            owner: name(owner),
            start,
            end,
            width,
            breaks,
        },
        Piece::Space {
            owner,
            at,
            width,
            kept,
            breaks,
        } => Piece::Space {
            owner: name(owner),
            at,
            width,
            kept,
            breaks,
        },
        Piece::Newline(id) => Piece::Newline(name(id)),
        Piece::Open(id) => Piece::Open(name(id)),
        Piece::Close(id) => Piece::Close(name(id)),
        Piece::Atomic(id) => Piece::Atomic(name(id)),
        Piece::Out(id) => Piece::Out(name(id)),
    }
}

fn rename(frame: &mut Frame, name: impl Fn(FrameId) -> FrameId + Copy) {
    if let Some(pieces) = &mut frame.pieces {
        let Pieces { text, list } = std::mem::take(Rc::make_mut(pieces));
        let list = list.into_iter().map(|p| renamed_piece(p, name)).collect();
        *pieces = Rc::new(Pieces { text, list });
    }
    for Line { parts, ellipsis, .. } in &mut frame.lines {
        parts.iter_mut().for_each(|p| p.owner = name(p.owner));
        if let Some((owner, _)) = ellipsis {
            *owner = name(*owner);
        }
    }
}

fn inherited(laid: Option<Laid>) -> Option<Laid> {
    laid.map(|laid| Laid {
        is_inherited: true,
        ..laid
    })
}

impl Heir<'_> {
    fn reads_document(&self, frame: &Frame) -> bool {
        let tag = frame.node.map(|n| self.document.tag(n));
        matches!(tag, Some("select" | "textarea"))
    }

    fn is_unchanged(&self, old: FrameId, new: FrameId) -> bool {
        let (laid, fresh) = (&self.laid[old.0 as usize], &self.fresh[new.0 as usize]);
        is_counterpart(laid, fresh)
            && laid.span == fresh.span
            && laid.holds_inline == fresh.holds_inline
            && laid.children.len() == fresh.children.len()
            && laid.legend.is_none()
            && fresh.legend.is_none()
            && laid.marker == fresh.marker
            && !fresh.style.subgrid_columns
            && holds_the_same(&laid.kind, &fresh.kind)
            && laid.style.lays_out_like(&fresh.style)
            && !self.reads_document(fresh)
    }

    fn clamps_differently(&self, old: FrameId, new: FrameId) -> bool {
        let limit = |frame: &Frame| (frame.style.line_clamp, frame.style.wraps());
        limit(&self.laid[old.0 as usize]) != limit(&self.fresh[new.0 as usize])
    }

    fn pairs(&self, old: FrameId, new: FrameId) -> Vec<(FrameId, FrameId)> {
        let laid = &self.laid[old.0 as usize].children;
        let fresh = &self.fresh[new.0 as usize].children;
        let matches = |a: &FrameId, b: &FrameId| is_counterpart(&self.laid[a.0 as usize], &self.fresh[b.0 as usize]);
        let head = laid.iter().zip(fresh).take_while(|(a, b)| matches(a, b)).count();
        let (old_rest, new_rest) = (&laid[head..], &fresh[head..]);
        let ends = old_rest.iter().rev().zip(new_rest.iter().rev());
        let tail = ends.take_while(|(a, b)| matches(a, b)).count();
        let (old_middle, new_middle) = (&old_rest[..old_rest.len() - tail], &new_rest[..new_rest.len() - tail]);
        let mut pairs: Vec<_> = laid.iter().copied().zip(fresh.iter().copied()).take(head).collect();
        let known: QuickMap<_, FrameId> = old_middle
            .iter()
            .filter_map(|id| {
                let frame = &self.laid[id.0 as usize];
                Some(((frame.node?, frame.slot, frame.anonymous), *id))
            })
            .collect();
        pairs.extend(new_middle.iter().filter_map(|id| {
            let frame = &self.fresh[id.0 as usize];
            let old = known.get(&(frame.node?, frame.slot, frame.anonymous))?;
            Some((*old, *id))
        }));
        let last = old_rest[old_rest.len() - tail..].iter().copied();
        pairs.extend(last.zip(new_rest[new_rest.len() - tail..].iter().copied()));
        pairs
    }

    fn compare(&mut self, old: FrameId, new: FrameId) -> bool {
        if self.clamps_differently(old, new) {
            return false;
        }
        let start = self.moved.len();
        self.moved.push((old, new));
        let pairs = self.pairs(old, new);
        let mut is_same = self.is_unchanged(old, new) && pairs.len() == self.fresh[new.0 as usize].children.len();
        for (old, new) in pairs {
            is_same &= self.compare(old, new);
        }
        if is_same {
            self.pass_on(old, new, start);
        }
        is_same
    }

    fn pass_on(&mut self, old: FrameId, new: FrameId, start: usize) {
        let laid = &mut self.laid[old.0 as usize];
        let fresh = &mut self.fresh[new.0 as usize];
        (fresh.x, fresh.y, fresh.width, fresh.height) = (laid.x, laid.y, laid.width, laid.height);
        (fresh.sink, fresh.baseline, fresh.content_height) = (laid.sink, laid.baseline, laid.content_height);
        (fresh.intrinsic, fresh.hollow, fresh.opening) = (laid.intrinsic, laid.hollow, laid.opening);
        (fresh.alone, fresh.flowed) = (inherited(laid.alone), inherited(laid.flowed));
        fresh.lines = std::mem::take(&mut laid.lines);
        fresh.pieces = laid.pieces.take();
        fresh.grid = laid.grid.take();
        let holds_names = fresh.pieces.is_some() || !fresh.lines.is_empty();
        if holds_names && self.moved[start..].iter().any(|(old, new)| old != new) {
            let mut names = self.moved[start..].to_vec();
            names.sort_unstable();
            rename(fresh, |id| new_name(id, &names));
        }
    }
}

pub fn inherit(laid: &mut [Frame], fresh: &mut [Frame], document: &Document, root: FrameId) {
    if laid.is_empty() || fresh.is_empty() {
        return;
    }
    let mut heir = Heir {
        laid,
        fresh,
        document,
        moved: Vec::new(),
    };
    heir.compare(root, root);
}
