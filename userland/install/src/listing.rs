use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use hxparts::{Part, Scheme, Sketch};

use crate::wire;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskState {
    Empty,
    Damaged,
    Labelled(Scheme),
    Medium,
    ReadOnly,
}

impl DiskState {
    const fn name(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Damaged => "damaged",
            Self::Labelled(scheme) => wire::scheme_name(scheme),
            Self::Medium => "medium",
            Self::ReadOnly => "read-only",
        }
    }

    fn of(name: &str) -> Option<Self> {
        match name {
            "empty" => Some(Self::Empty),
            "damaged" => Some(Self::Damaged),
            "medium" => Some(Self::Medium),
            "read-only" => Some(Self::ReadOnly),
            other => wire::scheme(other).map(Self::Labelled),
        }
    }

    pub const fn is_usable(self) -> bool {
        !matches!(self, Self::Medium | Self::ReadOnly)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundDisk {
    pub number: u32,
    pub sectors: u64,
    pub state: DiskState,
    pub sketch: Option<Sketch>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub boot_least: u64,
    pub system_least: u64,
    pub disks: Vec<FoundDisk>,
}

impl Listing {
    pub fn render(&self) -> String {
        let mut text = format!("needs {} {}\n", self.boot_least, self.system_least);
        for disk in &self.disks {
            text += &format!("disk {} {} {}\n", disk.number, disk.sectors, disk.state.name());
            let Some(sketch) = &disk.sketch else {
                continue;
            };
            let usable = sketch.usable;
            text += &format!("usable {} {} {}\n", usable.start, usable.sectors, sketch.most);
            for part in &sketch.parts {
                let (kind, range) = (wire::kind_name(part.kind), part.range);
                text += &format!("part {} {kind} {} {}\n", part.number, range.start, range.sectors);
            }
        }
        text += "end\n";
        text
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut listing = Self::default();
        for line in text.lines() {
            let mut words = line.split(' ');
            match words.next()? {
                "needs" => {
                    listing.boot_least = words.next()?.parse().ok()?;
                    listing.system_least = words.next()?.parse().ok()?;
                }
                "disk" => listing.disks.push(FoundDisk {
                    number: words.next()?.parse().ok()?,
                    sectors: words.next()?.parse().ok()?,
                    state: DiskState::of(words.next()?)?,
                    sketch: None,
                }),
                "usable" => {
                    listing.disks.last_mut()?.sketch = Some(Sketch {
                        usable: wire::range(&mut words)?,
                        most: words.next()?.parse().ok()?,
                        parts: Vec::new(),
                    });
                }
                "part" => {
                    let part = Part {
                        number: words.next()?.parse().ok()?,
                        kind: wire::kind(words.next()?)?,
                        range: wire::range(&mut words)?,
                    };
                    listing.disks.last_mut()?.sketch.as_mut()?.parts.push(part);
                }
                "end" => return Some(listing),
                _ => return None,
            }
        }
        None
    }
}
