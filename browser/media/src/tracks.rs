use std::collections::BTreeMap;
use std::ops::Bound::{Excluded, Unbounded};
use std::sync::Arc;

use crate::libav::{Packet, Params};

const GAP: i64 = 200_000;
pub const SECOND: i64 = 1_000_000;

pub struct Sample {
    pub packet: Packet,
    pub params: Arc<Params>,
    pub part: u32,
}

impl Sample {
    pub fn end(&self) -> i64 {
        self.packet.pts + self.packet.duration
    }
}

#[derive(Default)]
pub struct Track {
    samples: BTreeMap<i64, Arc<Sample>>,
    pub bytes: usize,
}

pub type Span = (i64, i64);

impl Track {
    fn take(&mut self, dts: i64) {
        if let Some(old) = self.samples.remove(&dts) {
            self.bytes -= old.packet.bytes;
        }
    }

    pub fn insert(&mut self, sample: Sample) {
        let dts = sample.packet.dts;
        let covered: Vec<i64> = self
            .samples
            .range(dts..=dts + (sample.packet.duration - 1).max(0))
            .map(|(k, _)| *k)
            .collect();
        covered.into_iter().for_each(|k| self.take(k));
        self.bytes += sample.packet.bytes;
        self.samples.insert(dts, Arc::new(sample));
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.bytes = 0;
    }

    pub fn cut(&mut self, from: i64, to: i64) {
        let mut is_cutting = false;
        let mut gone = Vec::new();
        for (dts, sample) in &self.samples {
            let is_inside = (from..to).contains(&sample.packet.pts);
            is_cutting = is_inside || is_cutting && !sample.packet.is_key;
            if is_cutting {
                gone.push(*dts);
            }
        }
        gone.into_iter().for_each(|k| self.take(k));
    }

    pub fn forget_before(&mut self, time: i64) {
        let key = self
            .samples
            .iter()
            .rfind(|(_, s)| s.packet.is_key && s.packet.pts <= time)
            .map(|(k, _)| *k);
        let Some(key) = key else {
            return;
        };
        let kept = self.samples.split_off(&key);
        self.samples = kept;
        self.bytes = self.samples.values().map(|s| s.packet.bytes).sum();
    }

    pub fn key_for(&self, time: i64) -> Option<Arc<Sample>> {
        let is_before = |s: &&Arc<Sample>| s.packet.is_key && s.packet.pts <= time;
        let key = self.samples.values().rfind(is_before)?;
        self.covers(time).then(|| key.clone())
    }

    pub fn first_key_near(&self, time: i64) -> Option<Arc<Sample>> {
        let mut keys = self.samples.values().filter(|s| s.packet.is_key);
        keys.find(|s| s.packet.pts > time && s.packet.pts - time <= GAP)
            .cloned()
    }

    pub fn after(&self, last: &Sample) -> Option<Arc<Sample>> {
        let (_, next) = self.samples.range((Excluded(last.packet.dts), Unbounded)).next()?;
        let reach = last.packet.dts + last.packet.duration + GAP;
        (next.packet.dts <= reach).then(|| next.clone())
    }

    pub fn spans(&self, part: Option<u32>) -> Vec<Span> {
        let mut spans: Vec<Span> = Vec::new();
        for sample in self.samples.values().filter(|s| part.is_none_or(|p| s.part == p)) {
            let (from, to) = (sample.packet.pts, sample.end());
            match spans.last_mut() {
                Some(last) if from <= last.1 + GAP => {
                    last.0 = last.0.min(from);
                    last.1 = last.1.max(to);
                }
                _ => spans.push((from, to)),
            }
        }
        spans
    }

    pub fn covers(&self, time: i64) -> bool {
        self.span_at(time).is_some()
    }

    pub fn span_at(&self, time: i64) -> Option<Span> {
        self.spans(None)
            .into_iter()
            .find(|(from, to)| *from <= time + GAP && time < *to)
    }

    pub fn end(&self) -> i64 {
        let last = self.samples.values().rev().take(32);
        last.map(|s| s.end()).max().unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}

pub fn common(a: &[Span], b: &[Span]) -> Vec<Span> {
    let mut out = Vec::new();
    for (from, to) in a {
        for (start, end) in b {
            let span = (*from.max(start), *to.min(end));
            if span.0 < span.1 {
                out.push(span);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shared_time_is_loaded() {
        assert_eq!(common(&[(0, 10), (20, 30)], &[(5, 25)]), [(5, 10), (20, 25)]);
        assert!(common(&[(0, 10)], &[(10, 20)]).is_empty());
    }
}
