use super::bytes::Bytes;

const SHARED_POINTS: u16 = 0x8000;
const TUPLES: u16 = 0x0fff;
const OWN_PEAK: u16 = 0x8000;
const HAS_REGION: u16 = 0x4000;
const OWN_POINTS: u16 = 0x2000;
const LONG_OFFSETS: u16 = 1;
const PHANTOMS: usize = 4;

pub struct Axis {
    pub tag: [u8; 4],
    least: f32,
    usual: f32,
    most: f32,
    bends: Vec<(f32, f32)>,
}

impl Axis {
    pub fn place(&self, value: f32) -> f32 {
        let value = value.clamp(self.least.min(self.most), self.most.max(self.least));
        let part = if value < self.usual {
            (value - self.usual) / (self.usual - self.least).max(1e-6)
        } else {
            (value - self.usual) / (self.most - self.usual).max(1e-6)
        };
        let part = part.clamp(-1.0, 1.0);
        let after = self.bends.iter().position(|(from, _)| *from >= part);
        match after {
            None => self.bends.last().map_or(part, |b| b.1),
            Some(0) => self.bends[0].1,
            Some(i) => {
                let ((a, b), (c, d)) = (self.bends[i - 1], self.bends[i]);
                b + (d - b) * (part - a) / (c - a).max(1e-6)
            }
        }
    }

    pub const fn usual(&self) -> f32 {
        self.usual
    }
}

pub fn axes(fvar: &[u8], avar: &[u8]) -> Option<Vec<Axis>> {
    let mut r = Bytes::from(fvar, 4);
    let start = usize::from(r.word()?);
    r.word()?;
    let (count, size) = (r.word()?, r.word()?);
    let mut bends = Bytes::from(avar, 8);
    let axes = (0..usize::from(count)).map(|i| {
        let mut r = Bytes::from(fvar, start + i * usize::from(size));
        let own = bends.word().and_then(|n| {
            let pairs = (0..n).map(|_| Some((bends.fraction()?, bends.fraction()?)));
            pairs.collect::<Option<Vec<_>>>()
        });
        Some(Axis {
            tag: r.tag()?,
            least: r.fixed()?,
            usual: r.fixed()?,
            most: r.fixed()?,
            bends: own.unwrap_or_default(),
        })
    });
    axes.collect()
}

fn point_numbers(r: &mut Bytes) -> Option<Option<Vec<u16>>> {
    let first = u16::from(r.byte()?);
    let count = match first & 0x80 != 0 {
        true => (first & 0x7f) << 8 | u16::from(r.byte()?),
        false => first,
    };
    if count == 0 {
        return Some(None);
    }
    let mut out = Vec::with_capacity(usize::from(count));
    let mut at = 0u16;
    while out.len() < usize::from(count) {
        let control = r.byte()?;
        for _ in 0..=control & 0x7f {
            let step = match control & 0x80 != 0 {
                true => r.word()?,
                false => u16::from(r.byte()?),
            };
            at = at.checked_add(step)?;
            out.push(at);
        }
    }
    out.truncate(usize::from(count));
    Some(Some(out))
}

fn deltas(r: &mut Bytes, count: usize) -> Option<Vec<f32>> {
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let control = r.byte()?;
        for _ in 0..=control & 0x3f {
            out.push(match control & 0xc0 {
                0x80 => 0.0,
                0x40 => f32::from(r.signed()?),
                0 => f32::from(r.byte()? as i8),
                _ => return None,
            });
        }
    }
    out.truncate(count);
    Some(out)
}

fn weight(place: &[f32], peak: &[f32], region: Option<(&[f32], &[f32])>) -> f32 {
    let mut all = 1.0;
    for (i, at) in place.iter().enumerate() {
        let peak = peak[i];
        if peak == 0.0 || *at == peak {
            continue;
        }
        let (start, end) = region.map_or((peak.min(0.0), peak.max(0.0)), |(s, e)| (s[i], e[i]));
        if *at <= start || *at >= end {
            return 0.0;
        }
        all *= match *at < peak {
            true => (at - start) / (peak - start),
            false => (end - at) / (end - peak),
        };
    }
    all
}

pub struct Shifts {
    pub all: Vec<(f32, f32)>,
}

impl Shifts {
    pub fn find(gvar: &[u8], glyph: u16, place: &[f32], places: &[(f32, f32)], ends: &[u16]) -> Option<Self> {
        let mut r = Bytes::from(gvar, 4);
        let axes = usize::from(r.word()?);
        r.word()?;
        let shared = r.long()? as usize;
        let (count, flags, base) = (r.word()?, r.word()?, r.long()? as usize);
        if glyph >= count || axes != place.len() {
            return None;
        }
        let glyph = usize::from(glyph);
        let (start, end) = match flags & LONG_OFFSETS != 0 {
            true => {
                let mut r = Bytes::from(gvar, r.at + 4 * glyph);
                (r.long()? as usize, r.long()? as usize)
            }
            false => {
                let mut r = Bytes::from(gvar, r.at + 2 * glyph);
                (usize::from(r.word()?) * 2, usize::from(r.word()?) * 2)
            }
        };
        if start >= end {
            return None;
        }
        let data = gvar.get(base.checked_add(start)?..base.checked_add(end)?)?;
        let mut head = Bytes::new(data);
        let tuples = head.word()?;
        let mut body = Bytes::from(data, usize::from(head.word()?));
        let common = match tuples & SHARED_POINTS != 0 {
            true => point_numbers(&mut body)?,
            false => None,
        };
        let total = places.len() + PHANTOMS;
        let mut all = vec![(0.0f32, 0.0f32); total];
        for _ in 0..tuples & TUPLES {
            let (size, index) = (usize::from(head.word()?), head.word()?);
            let row = |r: &mut Bytes| (0..axes).map(|_| r.fraction()).collect::<Option<Vec<f32>>>();
            let peak = match index & OWN_PEAK != 0 {
                true => row(&mut head)?,
                false => row(&mut Bytes::from(gvar, shared + usize::from(index & TUPLES) * 2 * axes))?,
            };
            let region = match index & HAS_REGION != 0 {
                true => Some((row(&mut head)?, row(&mut head)?)),
                false => None,
            };
            let mut own = Bytes::new(body.take(size)?);
            let part = weight(place, &peak, region.as_ref().map(|(s, e)| (&s[..], &e[..])));
            if part == 0.0 {
                continue;
            }
            let private = match index & OWN_POINTS != 0 {
                true => Some(point_numbers(&mut own)?),
                false => None,
            };
            match private.as_ref().unwrap_or(&common) {
                None => {
                    let (xs, ys) = (deltas(&mut own, total)?, deltas(&mut own, total)?);
                    for ((sum, x), y) in all.iter_mut().zip(xs).zip(ys) {
                        *sum = (sum.0 + x * part, sum.1 + y * part);
                    }
                }
                Some(points) => {
                    let (xs, ys) = (deltas(&mut own, points.len())?, deltas(&mut own, points.len())?);
                    let mut given: Vec<Option<(f32, f32)>> = vec![None; total];
                    for ((point, x), y) in points.iter().zip(xs).zip(ys) {
                        if let Some(slot) = given.get_mut(usize::from(*point)) {
                            *slot = Some((x * part, y * part));
                        }
                    }
                    spread(&mut given, places, ends);
                    for (sum, own) in all.iter_mut().zip(given) {
                        let (x, y) = own.unwrap_or_default();
                        *sum = (sum.0 + x, sum.1 + y);
                    }
                }
            }
        }
        Some(Self { all })
    }
}

fn spread(given: &mut [Option<(f32, f32)>], places: &[(f32, f32)], ends: &[u16]) {
    let mut first = 0;
    for end in ends {
        let end = usize::from(*end) + 1;
        let known: Vec<usize> = (first..end).filter(|i| given[*i].is_some()).collect();
        for (i, from) in known.iter().enumerate() {
            let to = known[(i + 1) % known.len()];
            let (Some(a), Some(b)) = (given[*from], given[to]) else {
                continue;
            };
            let mut at = *from;
            loop {
                at = if at + 1 == end { first } else { at + 1 };
                if at == to || at == *from {
                    break;
                }
                let x = between(places[at].0, (places[*from].0, a.0), (places[to].0, b.0));
                let y = between(places[at].1, (places[*from].1, a.1), (places[to].1, b.1));
                given[at] = Some((x, y));
            }
        }
        first = end;
    }
}

fn between(at: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (low, high) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    if low.0 == high.0 {
        return if low.1 == high.1 { low.1 } else { 0.0 };
    }
    if at <= low.0 {
        low.1
    } else if at >= high.0 {
        high.1
    } else {
        low.1 + (high.1 - low.1) * (at - low.0) / (high.0 - low.0)
    }
}
