use super::frame::{Frame, Kind};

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
