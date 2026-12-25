use std::collections::BTreeSet;

pub type Version = (usize, usize);

pub struct Change {
    pub needed: Version,
    pub removed: usize,
    pub added: usize,
    pub report: String,
}

impl Change {
    pub fn is_empty(&self) -> bool {
        self.removed == 0 && self.added == 0
    }
}

pub fn compare(old_version: Version, old: &str, new: &str) -> Change {
    let before: BTreeSet<&str> = old.lines().collect();
    let after: BTreeSet<&str> = new.lines().collect();
    let removed: Vec<&str> = before.difference(&after).copied().collect();
    let added: Vec<&str> = after.difference(&before).copied().collect();
    let needed = if !removed.is_empty() {
        (old_version.0 + 1, 0)
    } else if !added.is_empty() {
        (old_version.0, old_version.1 + 1)
    } else {
        old_version
    };
    let mut report = String::new();
    for l in removed.iter().take(20) {
        report += &format!("  - {l}\n");
    }
    for l in added.iter().take(20) {
        report += &format!("  + {l}\n");
    }
    Change {
        needed,
        removed: removed.len(),
        added: added.len(),
        report,
    }
}

pub fn parse_version(s: &str) -> Option<Version> {
    let (major, minor) = s.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}
