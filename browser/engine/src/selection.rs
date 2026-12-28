use std::time::{Duration, Instant};

use crate::dom::NodeId;
use crate::fonts::is_joined;
use crate::layout::{Bounds, Frame, FrameId};

const AGAIN: Duration = Duration::from_millis(450);
const STILL: i32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Page,
    Typed(NodeId),
}

#[derive(Clone, Copy, Default)]
pub struct Marking {
    pub drag: Option<Drag>,
    pub has_dragged: bool,
    last: Option<(Instant, (i32, i32), u8)>,
}

impl Marking {
    pub fn press(&mut self, now: Instant, place: (i32, i32)) -> u8 {
        let again = self
            .last
            .filter(|(at, was, _)| now.duration_since(*at) < AGAIN && is_near(*was, place));
        let clicks = again.map_or(1, |(_, _, clicks)| clicks % 3 + 1);
        self.last = Some((now, place, clicks));
        self.has_dragged = false;
        self.drag = None;
        clicks
    }

    pub fn moves_to(&mut self, place: (i32, i32)) -> bool {
        let is_far = self.last.is_some_and(|(_, was, _)| !is_near(was, place));
        self.has_dragged |= is_far && self.drag.is_some();
        self.has_dragged
    }
}

fn is_near(one: (i32, i32), other: (i32, i32)) -> bool {
    (one.0 - other.0).abs() <= STILL && (one.1 - other.1).abs() <= STILL
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Caret {
    pub frame: FrameId,
    pub at: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Caret,
    pub focus: Caret,
}

impl Selection {
    pub fn range(self) -> (Caret, Caret) {
        (self.anchor.min(self.focus), self.anchor.max(self.focus))
    }

    pub fn is_empty(self) -> bool {
        self.anchor == self.focus
    }

    pub fn is_within(self, frames: &[Frame]) -> bool {
        [self.anchor, self.focus].iter().all(|caret| {
            let frame = frames.get(caret.frame.0 as usize);
            frame.is_some_and(|f| f.text().is_char_boundary(caret.at))
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Spot {
    pub frame: FrameId,
    pub owner: FrameId,
    pub start: usize,
    pub end: usize,
    pub area: Bounds,
    pub space: usize,
}

pub fn covered((from, to): (Caret, Caret), frame: FrameId, start: usize, end: usize) -> Option<(usize, usize)> {
    if frame < from.frame || frame > to.frame {
        return None;
    }
    let low = if frame == from.frame { from.at.max(start) } else { start };
    let high = if frame == to.frame { to.at.min(end) } else { end };
    (low < high).then_some((low, high))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '\'' || c == '’'
}

pub fn word_around(text: &str, at: usize) -> (usize, usize) {
    let Some(before) = text.get(..at) else {
        return (0, 0);
    };
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(at, |(i, _)| i);
    let after = text[at..].char_indices().find(|(_, c)| !is_word(*c));
    let end = after.map_or(text.len(), |(i, _)| at + i);
    match start == end {
        true => (at, at + text[at..].chars().next().map_or(0, char::len_utf8)),
        false => (start, end),
    }
}

pub fn text_of(range: (Caret, Caret), frames: &[Frame], spots: &[Spot]) -> String {
    let mut ordered: Vec<&Spot> = spots.iter().collect();
    ordered.sort_by_key(|s| (s.frame, s.start, s.end));
    ordered.dedup_by_key(|s| (s.frame, s.start, s.end));
    let mut out = String::new();
    let mut last: Option<(&Spot, usize)> = None;
    for spot in ordered {
        let Some((low, high)) = covered(range, spot.frame, spot.start, spot.end) else {
            continue;
        };
        let text = frames[spot.frame.0 as usize].text();
        if let Some((before, end)) = last {
            let lines = ((spot.area.y - before.area.y) / before.area.height.max(1.0)).round();
            let is_level = (spot.area.y - before.area.y).abs() < before.area.height / 2.0;
            let gap = text.get(end..low).filter(|_| before.frame == spot.frame).unwrap_or("");
            match (before.frame == spot.frame, is_level) {
                (true, true) => out.push_str(gap),
                (true, false) if !gap.is_empty() && lines < 2.0 => out.push_str(gap),
                (false, true) => out.push('\t'),
                _ => (0..lines.clamp(1.0, 2.0) as usize).for_each(|_| out.push('\n')),
            }
        }
        out.push_str(text.get(low..high).unwrap_or(""));
        last = Some((spot, high));
    }
    out.retain(|c| !is_joined(c));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_presses_in_one_place_count_up_to_three() {
        let (mut marking, start) = (Marking::default(), Instant::now());
        let soon = start + AGAIN / 2;
        assert_eq!(marking.press(start, (10, 10)), 1);
        assert_eq!(marking.press(soon, (11, 10)), 2);
        assert_eq!(marking.press(soon, (11, 10)), 3);
        assert_eq!(marking.press(soon, (11, 10)), 1);
        assert_eq!(marking.press(soon, (80, 10)), 1);
        assert_eq!(marking.press(soon + AGAIN, (80, 10)), 1);
    }

    #[test]
    fn a_double_click_takes_the_word_or_the_sign_under_it() {
        let text = "Hello, світ!";
        assert_eq!(word_around(text, 2), (0, 5));
        assert_eq!(word_around(text, 9), (7, 15));
        assert_eq!(word_around(text, 6), (6, 7));
        assert_eq!(word_around(text, text.len()), (text.len(), text.len()));
    }
}
