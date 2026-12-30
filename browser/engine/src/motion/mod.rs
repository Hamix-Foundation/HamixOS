mod mix;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use crate::atom::{Atom, QuickMap};
use crate::css::{Ease, Keyframe, Matcher, Property, Style};
use crate::dom::NodeId;
use crate::svg::Adjust;
use mix::{MOVABLE, is_drawn, is_painted, is_same, is_tinted, mix};

const MAX_EVENTS: usize = 1000;
const MAX_SCRIPTED: usize = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Own,
    Before,
    After,
}

pub type Spot = (NodeId, Slot);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub wait: f64,
    pub length: f64,
    pub count: f64,
    pub reversed: bool,
    pub alternates: bool,
    pub fills_before: bool,
    pub fills_after: bool,
    pub ease: Ease,
    pub pace: Ease,
    pub paused: bool,
}

struct Move {
    property: Property,
    from: Rc<Style>,
    to: Rc<Style>,
    start: f64,
    wait: f64,
    length: f64,
    ease: Ease,
    has_begun: bool,
}

struct Step {
    at: f32,
    style: Style,
    touched: Vec<Property>,
    ease: Ease,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Waiting,
    Running(u64),
    Over,
}

struct Clip {
    name: Atom,
    script: Option<u32>,
    frames: Rc<[Keyframe]>,
    timing: Timing,
    start: f64,
    held: Option<f64>,
    steps: Option<(Rc<Style>, Rc<Vec<Step>>)>,
    phase: Phase,
}

struct Track {
    base: Rc<Style>,
    shown: Rc<Style>,
    moves: Vec<Move>,
    clips: Vec<Clip>,
    round: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Happening {
    pub node: NodeId,
    pub slot: Slot,
    pub kind: &'static str,
    pub name: String,
    pub elapsed: f64,
}

#[derive(Clone, Debug)]
pub struct Shown {
    pub style: Rc<Style>,
    pub heir: Rc<Style>,
}

pub struct Fresh {
    pub spot: Spot,
    pub style: Rc<Style>,
    pub old: Rc<Style>,
    pub is_drawn: bool,
}

#[derive(Default)]
pub struct Tick {
    pub painted: Vec<Fresh>,
    pub laid: Vec<NodeId>,
}

#[derive(Default)]
pub struct Motions {
    pub now: f64,
    round: u64,
    tracks: QuickMap<Spot, Track>,
    scripted: QuickMap<Spot, Vec<Clip>>,
    happenings: Vec<Happening>,
}

fn nth<T: Clone>(list: &[T], i: usize, default: T) -> T {
    match list.is_empty() {
        true => default,
        false => list[i % list.len()].clone(),
    }
}

impl Timing {
    fn whole(&self) -> f64 {
        if self.length <= 0.0 {
            0.0
        } else {
            self.length * self.count
        }
    }

    fn of(style: &Style, i: usize) -> Self {
        let motion = &style.motion;
        let (reversed, alternates) = nth(&motion.directions, i, (false, false));
        let (fills_before, fills_after) = nth(&motion.fills, i, (false, false));
        Self {
            wait: f64::from(nth(&motion.waits, i, 0.0)),
            length: f64::from(nth(&motion.lengths, i, 0.0)),
            count: f64::from(nth(&motion.counts, i, 1.0)),
            reversed,
            alternates,
            fills_before,
            fills_after,
            ease: nth(&motion.curves, i, Ease::EASE),
            pace: Ease::Linear,
            paused: nth(&motion.paused, i, false),
        }
    }
}

impl Clip {
    fn local(&self, now: f64) -> f64 {
        self.held.unwrap_or(now - self.start) - self.timing.wait
    }

    fn phase_at(&self, now: f64) -> Phase {
        let local = self.local(now);
        if local < 0.0 {
            Phase::Waiting
        } else if local >= self.timing.whole() {
            Phase::Over
        } else {
            Phase::Running((local / self.timing.length) as u64)
        }
    }

    fn progress(&self, now: f64) -> Option<f32> {
        let timing = &self.timing;
        let (turn, part) = match self.phase_at(now) {
            Phase::Waiting if timing.fills_before => (0, 0.0),
            Phase::Over if timing.fills_after => {
                let rest = timing.count.fract();
                match rest == 0.0 {
                    true => ((timing.count.max(1.0) - 1.0) as u64, 1.0),
                    false => (timing.count as u64, rest),
                }
            }
            Phase::Running(turn) => (turn, (self.local(now) / timing.length).fract()),
            _ => return None,
        };
        let is_back = timing.reversed != (timing.alternates && turn % 2 == 1);
        Some(timing.pace.at(if is_back { 1.0 - part as f32 } else { part as f32 }))
    }

    fn prepare(&mut self, base: &Rc<Style>, parent: &Style, matcher: &Matcher) {
        let is_known = self.steps.as_ref().is_some_and(|(known, _)| Rc::ptr_eq(known, base));
        if is_known {
            return;
        }
        let steps = self.frames.iter().map(|frame| {
            let (style, touched) = matcher.applied(base, parent, &frame.declarations);
            let has_ease = touched.contains(&Property::AnimationTimingFunction);
            Step {
                at: frame.at,
                ease: match has_ease {
                    true => nth(&style.motion.curves, 0, self.timing.ease),
                    false => self.timing.ease,
                },
                style,
                touched,
            }
        });
        self.steps = Some((base.clone(), Rc::new(steps.collect())));
    }

    fn apply(&self, now: f64, out: &mut Style) {
        let (Some(progress), Some((base, steps))) = (self.progress(now), &self.steps) else {
            return;
        };
        let mut done: Vec<Property> = Vec::new();
        for property in steps.iter().flat_map(|s| &s.touched) {
            if done.contains(property) || *property == Property::AnimationTimingFunction {
                continue;
            }
            done.push(*property);
            let own = steps.iter().filter(|s| s.touched.contains(property));
            let before = own.clone().rfind(|s| s.at <= progress);
            let after = own.clone().find(|s| s.at > progress);
            let (start, from, ease) = before.map_or((0.0, &**base, self.timing.ease), |s| (s.at, &s.style, s.ease));
            let (end, to) = match (after, before) {
                (Some(step), _) => (step.at, &step.style),
                (None, Some(step)) if step.at >= 1.0 => (1.0, &step.style),
                _ => (1.0, &**base),
            };
            let part = if end > start {
                (progress - start) / (end - start)
            } else {
                1.0
            };
            let part = ease.at(part);
            if !mix(*property, from, to, part, out) {
                property.copy(if part < 0.5 { from } else { to }, out);
            }
        }
    }

    fn touches(&self) -> impl Iterator<Item = Property> + '_ {
        let steps = self.steps.iter().flat_map(|(_, s)| s.iter());
        steps.flat_map(|s| s.touched.iter().copied())
    }
}

impl Track {
    fn compose(&self, now: f64, scripted: &[Clip]) -> Rc<Style> {
        let is_quiet = self.moves.is_empty() && self.clips.is_empty() && scripted.is_empty();
        if is_quiet {
            return self.base.clone();
        }
        let mut out = (*self.base).clone();
        for own in &self.moves {
            let part = (now - own.start - own.wait) / own.length;
            let part = own.ease.at(part.clamp(0.0, 1.0) as f32);
            mix(own.property, &own.from, &own.to, part, &mut out);
        }
        for clip in self.clips.iter().chain(scripted) {
            clip.apply(now, &mut out);
        }
        Rc::new(out)
    }

    fn touched<'a>(&'a self, scripted: &'a [Clip]) -> impl Iterator<Item = Property> + 'a {
        let clips = self.clips.iter().chain(scripted);
        self.moves
            .iter()
            .map(|m| m.property)
            .chain(clips.flat_map(Clip::touches))
    }

    fn change(&mut self, now: f64, base: &Rc<Style>) -> Vec<(Property, &'static str)> {
        let motion = &base.motion;
        let mut news = Vec::new();
        for property in MOVABLE {
            if is_same(property, &self.base, base) {
                continue;
            }
            let index = motion.moved.iter().rposition(|m| m.covers(property));
            let index = index.or(motion.moved.is_empty().then_some(0));
            let old = self.moves.iter().position(|m| m.property == property);
            if old.is_some() {
                news.push((property, "transitioncancel"));
            }
            let from = self.shown.clone();
            self.moves.retain(|m| m.property != property);
            let Some(index) = index else {
                continue;
            };
            let length = f64::from(nth(&motion.durations, index, 0.0));
            let wait = f64::from(nth(&motion.delays, index, 0.0));
            let mut probe = (*from).clone();
            if length <= 0.0 || length + wait <= 0.0 || !mix(property, &from, base, 0.5, &mut probe) {
                continue;
            }
            if is_same(property, &from, base) {
                continue;
            }
            self.moves.push(Move {
                property,
                from,
                to: base.clone(),
                start: now,
                wait,
                length,
                ease: nth(&motion.eases, index, Ease::EASE),
                has_begun: false,
            });
            news.push((property, "transitionrun"));
        }
        news
    }
}

impl Adjust for Motions {
    fn adjust(&mut self, matcher: &Matcher, node: NodeId, parent: &Style, style: Rc<Style>) -> Shown {
        Self::adjust(self, matcher, (node, Slot::Own), parent, style)
    }
}

impl Motions {
    pub fn begin(&mut self, now: f64) {
        self.now = now;
        self.round += 1;
    }

    pub fn end(&mut self, is_kept: impl Fn(NodeId) -> bool) {
        let round = self.round;
        self.tracks.retain(|(node, _), t| t.round == round || is_kept(*node));
    }

    pub fn moving(&self) -> impl Iterator<Item = NodeId> + '_ {
        let tracks = self
            .tracks
            .iter()
            .filter(|(_, t)| !t.moves.is_empty() || !t.clips.is_empty());
        tracks
            .map(|((node, _), _)| *node)
            .chain(self.scripted.keys().map(|(node, _)| *node))
    }

    pub fn is_idle(&self) -> bool {
        self.tracks.is_empty() && self.scripted.is_empty()
    }

    fn note(&mut self, (node, slot): Spot, kind: &'static str, name: &str, elapsed: f64) {
        if self.happenings.len() < MAX_EVENTS {
            self.happenings.push(Happening {
                node,
                slot,
                kind,
                name: name.into(),
                elapsed: elapsed / 1000.0,
            });
        }
    }

    pub fn adjust(&mut self, matcher: &Matcher, spot: Spot, parent: &Style, base: Rc<Style>) -> Shown {
        let is_quiet = base.motion.names.is_empty() && base.motion.durations.iter().all(|d| *d <= 0.0);
        let is_scripted = self.scripted.contains_key(&spot);
        if is_quiet && !is_scripted && !self.tracks.contains_key(&spot) {
            return Shown {
                style: base.clone(),
                heir: base,
            };
        }
        let (now, round) = (self.now, self.round);
        let track = self.tracks.entry(spot).or_insert_with(|| Track {
            base: base.clone(),
            shown: base.clone(),
            moves: Vec::new(),
            clips: Vec::new(),
            round: 0,
        });
        let mut news = Vec::new();
        if track.round == round {
            track.moves.iter_mut().for_each(|m| m.to = base.clone());
            track.base = base.clone();
        } else if !Rc::ptr_eq(&track.base, &base) {
            news = track.change(now, &base);
            track.base = base.clone();
        }
        track.round = round;
        let mut old = std::mem::take(&mut track.clips);
        for (i, name) in base.motion.names.iter().enumerate() {
            let timing = Timing::of(&base, i);
            let known = old.iter().position(|c| c.name == *name);
            let mut clip = match known {
                Some(at) => old.swap_remove(at),
                None => {
                    let Some(frames) = matcher.keyframes(spot.0, *name).filter(|_| !base.motion.is_scrolled) else {
                        continue;
                    };
                    Clip {
                        name: *name,
                        script: None,
                        frames: frames.clone(),
                        timing,
                        start: now,
                        held: None,
                        steps: None,
                        phase: Phase::Waiting,
                    }
                }
            };
            clip.timing = timing;
            match (timing.paused, clip.held) {
                (true, None) => clip.held = Some(now - clip.start),
                (false, Some(held)) => (clip.start, clip.held) = (now - held, None),
                _ => {}
            }
            clip.prepare(&base, parent, matcher);
            track.clips.push(clip);
        }
        let mut none = Vec::new();
        let scripted = self.scripted.get_mut(&spot).unwrap_or(&mut none);
        scripted.iter_mut().for_each(|c| c.prepare(&base, parent, matcher));
        track.shown = track.compose(now, scripted);
        let is_inherited = track.touched(scripted).any(|p| !is_painted(p));
        let style = track.shown.clone();
        for (property, kind) in news {
            self.note(spot, kind, property.name(), 0.0);
        }
        Shown {
            heir: if is_inherited { style.clone() } else { base },
            style,
        }
    }

    pub fn next(&self) -> Option<f64> {
        let now = self.now;
        let moves = self.tracks.values().flat_map(|t| &t.moves);
        let moves = moves.map(|m| (m.start + m.wait).max(now));
        let clips = self.tracks.values().flat_map(|t| &t.clips);
        let clips = clips.chain(self.scripted.values().flatten()).filter_map(|c| {
            if c.held.is_some() {
                return None;
            }
            match c.phase_at(now) {
                Phase::Waiting => Some(c.start + c.timing.wait),
                Phase::Running(_) => Some(now),
                Phase::Over => (c.phase != Phase::Over).then_some(now),
            }
        });
        moves.chain(clips).min_by(f64::total_cmp)
    }

    fn follow(clip: &mut Clip, now: f64) -> Vec<(&'static str, f64)> {
        let next = clip.phase_at(now);
        let (before, whole) = (std::mem::replace(&mut clip.phase, next), clip.timing.whole());
        match (before, next) {
            (Phase::Waiting, Phase::Running(_)) => vec![("animationstart", 0.0)],
            (Phase::Waiting, Phase::Over) => vec![("animationstart", 0.0), ("animationend", whole)],
            (Phase::Running(_), Phase::Over) => vec![("animationend", whole)],
            (Phase::Running(a), Phase::Running(b)) if a != b => {
                vec![("animationiteration", b as f64 * clip.timing.length)]
            }
            _ => Vec::new(),
        }
    }

    pub fn tick(&mut self, now: f64) -> Tick {
        self.now = now;
        let mut tick = Tick::default();
        let mut news: Vec<(Spot, &'static str, String, f64)> = Vec::new();
        for (spot, track) in &mut self.tracks {
            let mut none = Vec::new();
            let scripted = self.scripted.get_mut(spot).unwrap_or(&mut none);
            let is_still = |c: &Clip| c.held.is_some() || (c.phase == Phase::Over && c.phase_at(now) == Phase::Over);
            let is_active = !track.moves.is_empty() || !track.clips.iter().chain(&*scripted).all(is_still);
            if !is_active {
                continue;
            }
            let kinds: Vec<Property> = track.touched(scripted).collect();
            for own in &mut track.moves {
                let local = now - own.start - own.wait;
                let name = own.property.name();
                if local >= 0.0 && !own.has_begun {
                    own.has_begun = true;
                    news.push((*spot, "transitionstart", name.into(), 0.0));
                }
                if local >= own.length {
                    news.push((*spot, "transitionend", name.into(), own.length));
                }
            }
            track.moves.retain(|m| now - m.start - m.wait < m.length);
            for clip in &mut track.clips {
                let happened = Self::follow(clip, now);
                let name = clip.name.as_str();
                news.extend(happened.into_iter().map(|(kind, at)| (*spot, kind, name.into(), at)));
            }
            for clip in scripted.iter_mut() {
                clip.phase = clip.phase_at(now);
            }
            scripted.retain(|c| c.phase != Phase::Over || c.timing.fills_after);
            let old = std::mem::replace(&mut track.shown, track.base.clone());
            track.shown = track.compose(now, scripted);
            let is_quick = kinds.iter().all(|p| is_painted(*p) || is_drawn(*p) || is_tinted(*p));
            match is_quick {
                true => tick.painted.push(Fresh {
                    spot: *spot,
                    style: track.shown.clone(),
                    old,
                    is_drawn: kinds.iter().any(|p| is_drawn(*p)),
                }),
                false => tick.laid.push(spot.0),
            }
        }
        self.scripted.retain(|_, clips| !clips.is_empty());
        for (spot, kind, name, elapsed) in news {
            self.note(spot, kind, &name, elapsed);
        }
        tick
    }

    pub fn take_happenings(&mut self) -> Vec<Happening> {
        std::mem::take(&mut self.happenings)
    }

    pub fn play(&mut self, spot: Spot, id: u32, frames: Rc<[Keyframe]>, timing: Timing, local: f64) -> bool {
        self.stop(id);
        if self.scripted.values().map(Vec::len).sum::<usize>() >= MAX_SCRIPTED {
            return false;
        }
        self.scripted.entry(spot).or_default().push(Clip {
            name: Atom::new(""),
            script: Some(id),
            frames,
            timing,
            start: self.now - local,
            held: timing.paused.then_some(local),
            steps: None,
            phase: Phase::Waiting,
        });
        true
    }

    pub fn stop(&mut self, id: u32) -> bool {
        let count = |all: &QuickMap<Spot, Vec<Clip>>| all.values().map(Vec::len).sum::<usize>();
        let before = count(&self.scripted);
        for clips in self.scripted.values_mut() {
            clips.retain(|c| c.script != Some(id));
        }
        self.scripted.retain(|_, clips| !clips.is_empty());
        count(&self.scripted) != before
    }
}
