use crate::color::Color;
use crate::lanes::{Four, LANES, Pixels};

const OPAQUE: u32 = 0xff00_0000;

#[inline(always)]
fn lay(target: &mut Pixels, source: Four) {
    let below = Four::load(target).scale(source.openness());
    source.plus(below).store(target);
}

pub fn blend(target: &mut [u32], source: &[u32]) {
    let (targets, target_rest) = target.as_chunks_mut::<LANES>();
    let (sources, source_rest) = source.as_chunks::<LANES>();
    for (target, source) in targets.iter_mut().zip(sources) {
        let [a, b, c, d] = *source;
        if a & b & c & d >= OPAQUE {
            *target = *source;
        } else if a | b | c | d != 0 {
            lay(target, Four::load(source));
        }
    }
    for (target, source) in target_rest.iter_mut().zip(source_rest) {
        *target = Color(*source).over(Color(*target)).0;
    }
}

pub fn blend_faded(target: &mut [u32], source: &[u32], cover: u32) {
    if cover >= 255 {
        return blend(target, source);
    }
    let covers = Four::covers([cover as u8; LANES]);
    let (targets, target_rest) = target.as_chunks_mut::<LANES>();
    let (sources, source_rest) = source.as_chunks::<LANES>();
    let weight = (cover + (cover >> 7)) as u16;
    for (target, source) in targets.iter_mut().zip(sources) {
        let [a, b, c, d] = *source;
        if a & b & c & d >= OPAQUE {
            Four::load(target).mix(Four::load(source), weight).store(target);
        } else if a | b | c | d != 0 {
            lay(target, Four::load(source).scale(covers));
        }
    }
    for (target, source) in target_rest.iter_mut().zip(source_rest) {
        *target = Color(*source).fade(cover).over(Color(*target)).0;
    }
}

pub fn blend_covered(target: &mut [u32], source: &[u32], covers: &[u8]) {
    let (targets, target_rest) = target.as_chunks_mut::<LANES>();
    let (sources, source_rest) = source.as_chunks::<LANES>();
    let (masks, mask_rest) = covers.as_chunks::<LANES>();
    for ((target, source), covers) in targets.iter_mut().zip(sources).zip(masks) {
        if u32::from_le_bytes(*covers) != 0 {
            lay(target, Four::load(source).scale(Four::covers(*covers)));
        }
    }
    for ((target, source), cover) in target_rest.iter_mut().zip(source_rest).zip(mask_rest) {
        *target = Color(*source).fade((*cover).into()).over(Color(*target)).0;
    }
}

pub fn tint(target: &mut [u32], color: Color) {
    if color.is_opaque() {
        return target.fill(color.0);
    }
    if color.alpha() == 0 {
        return;
    }
    let source = Four::all(color.0);
    let open = source.openness();
    let (targets, rest) = target.as_chunks_mut::<LANES>();
    for target in targets {
        source.plus(Four::load(target).scale(open)).store(target);
    }
    rest.iter_mut().for_each(|p| *p = color.over(Color(*p)).0);
}

pub fn tint_covered(target: &mut [u32], color: Color, covers: &[u8]) {
    let source = Four::all(color.0);
    let (targets, target_rest) = target.as_chunks_mut::<LANES>();
    let (masks, mask_rest) = covers.as_chunks::<LANES>();
    for (target, covers) in targets.iter_mut().zip(masks) {
        if u32::from_le_bytes(*covers) != 0 {
            lay(target, source.scale(Four::covers(*covers)));
        }
    }
    for (target, cover) in target_rest.iter_mut().zip(mask_rest) {
        *target = color.fade((*cover).into()).over(Color(*target)).0;
    }
}

pub fn mix(target: &mut [u32], first: &[u32], second: &[u32], weight: u32) {
    let weight = weight.min(256);
    let (targets, target_rest) = target.as_chunks_mut::<LANES>();
    let (firsts, first_rest) = first.as_chunks::<LANES>();
    let (seconds, second_rest) = second.as_chunks::<LANES>();
    for ((target, first), second) in targets.iter_mut().zip(firsts).zip(seconds) {
        Four::load(first).mix(Four::load(second), weight as u16).store(target);
    }
    for ((target, first), second) in target_rest.iter_mut().zip(first_rest).zip(second_rest) {
        *target = Color(*first).mix(Color(*second), weight).0;
    }
}
