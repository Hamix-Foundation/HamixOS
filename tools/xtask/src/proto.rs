use std::path::PathBuf;

use crate::snapshot::{self, Version};

const INDENT: &str = "  ";

struct Section {
    name: String,
    version: Version,
    body: String,
}

fn path() -> PathBuf {
    super::root().join("userland").join("proto").join("proto.snapshot")
}

fn current() -> Result<Vec<Section>, String> {
    let mut wire = String::new();
    hxproto::describe_wire(&mut wire).expect("wire snapshot");
    let mut start = String::new();
    hxabi::start::describe(&mut start).expect("start block snapshot");
    let mut sections = vec![
        Section {
            name: "wire".into(),
            version: hxproto::WIRE_VERSION,
            body: wire,
        },
        Section {
            name: "start".into(),
            version: (hxabi::start::VERSION_MAJOR, hxabi::start::VERSION_MINOR),
            body: start,
        },
    ];
    for p in hxproto::PROTOCOLS {
        if let Err(hxproto::DuplicateStructure(name)) = p.structures() {
            return Err(format!(
                "protocol {}: two different structures are named {name}",
                p.name
            ));
        }
        let mut body = String::new();
        p.describe(&mut body).expect("protocol snapshot");
        sections.push(Section {
            name: format!("protocol {}", p.name),
            version: (p.major, p.minor),
            body,
        });
    }
    Ok(sections)
}

fn render(sections: &[Section]) -> String {
    let mut out = String::new();
    for s in sections {
        out += &format!("{} {}.{}\n", s.name, s.version.0, s.version.1);
        for l in s.body.lines() {
            out += &format!("{INDENT}{l}\n");
        }
    }
    out
}

fn parse(text: &str) -> Option<Vec<Section>> {
    let mut sections: Vec<Section> = Vec::new();
    for line in text.lines() {
        if let Some(l) = line.strip_prefix(INDENT) {
            let s = sections.last_mut()?;
            s.body += l;
            s.body.push('\n');
        } else {
            let (name, version) = line.rsplit_once(' ')?;
            sections.push(Section {
                name: name.into(),
                version: snapshot::parse_version(version)?,
                body: String::new(),
            });
        }
    }
    Some(sections)
}

fn compare(old: &[Section], now: &[Section]) -> Result<Vec<String>, String> {
    let mut changes = Vec::new();
    for s in now {
        let Some(o) = old.iter().find(|o| o.name == s.name) else {
            changes.push(format!("{} {}.{}: new", s.name, s.version.0, s.version.1));
            continue;
        };
        let change = snapshot::compare(o.version, &o.body, &s.body);
        if change.is_empty() && o.version == s.version {
            continue;
        }
        if s.version < change.needed {
            return Err(format!(
                "{} changed ({} removed or changed, {} added) without a version bump:\n{}\
                 raise its version to at least {}.{}, then run `cargo xtask proto --update`",
                s.name, change.removed, change.added, change.report, change.needed.0, change.needed.1
            ));
        }
        changes.push(format!(
            "{} {}.{} -> {}.{}\n{}",
            s.name, o.version.0, o.version.1, s.version.0, s.version.1, change.report
        ));
    }
    for o in old.iter().filter(|o| now.iter().all(|s| s.name != o.name)) {
        changes.push(format!("{} {}.{}: removed", o.name, o.version.0, o.version.1));
    }
    Ok(changes)
}

pub fn check(update: bool) -> Result<(), String> {
    let now = current()?;
    let old = match std::fs::read_to_string(path()) {
        Ok(text) => parse(&text).ok_or_else(|| format!("{}: malformed", path().display()))?,
        Err(_) if update => Vec::new(),
        Err(_) => {
            return Err(format!(
                "{} is missing; run `cargo xtask proto --update`",
                path().display()
            ));
        }
    };
    let changes = compare(&old, &now)?;
    if changes.is_empty() {
        println!("protocols: unchanged");
        return Ok(());
    }
    let report = changes.join("\n");
    if !update {
        return Err(format!(
            "protocols differ from {}:\n{report}\nrun `cargo xtask proto --update`",
            path().display()
        ));
    }
    std::fs::write(path(), render(&now)).map_err(|e| format!("{}: {e}", path().display()))?;
    println!("protocols: snapshot updated\n{report}");
    Ok(())
}
