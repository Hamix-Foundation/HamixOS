use std::path::PathBuf;

use microhx_abi::{VERSION_MAJOR, VERSION_MINOR};

use crate::snapshot;

fn path() -> PathBuf {
    super::root().join("microhx").join("abi").join("abi.snapshot")
}

fn current() -> String {
    let mut s = String::new();
    microhx_abi::snapshot::body(&mut s).expect("abi snapshot");
    s
}

fn parse(text: &str) -> Option<((usize, usize), &str)> {
    let (first, body) = text.split_once('\n')?;
    Some((snapshot::parse_version(first.strip_prefix("version ")?)?, body))
}

fn render() -> String {
    format!("version {VERSION_MAJOR}.{VERSION_MINOR}\n{}", current())
}

pub fn check(update: bool) -> Result<(), String> {
    let now = current();
    let version = (VERSION_MAJOR, VERSION_MINOR);
    let Ok(text) = std::fs::read_to_string(path()) else {
        if update {
            return std::fs::write(path(), render()).map_err(|e| format!("{}: {e}", path().display()));
        }
        return Err(format!(
            "{} is missing; run `cargo xtask abi --update`",
            path().display()
        ));
    };
    let (old_version, old) = parse(&text).ok_or_else(|| format!("{}: bad header", path().display()))?;
    if old == now && old_version == version {
        println!("abi {}.{}: unchanged", version.0, version.1);
        return Ok(());
    }
    let change = snapshot::compare(old_version, old, &now);
    let (needed, report) = (change.needed, &change.report);
    if version < needed {
        return Err(format!(
            "abi changed ({} removed or changed, {} added) without a version bump:\n{report}\
             set VERSION_MAJOR/VERSION_MINOR in microhx/abi/src/lib.rs to at least {}.{}, then run `cargo xtask abi --update`",
            change.removed, change.added, needed.0, needed.1
        ));
    }
    if !update {
        return Err(format!(
            "abi {}.{} differs from {} ({}.{}):\n{report}run `cargo xtask abi --update`",
            version.0,
            version.1,
            path().display(),
            old_version.0,
            old_version.1
        ));
    }
    std::fs::write(path(), render()).map_err(|e| format!("{}: {e}", path().display()))?;
    println!("abi {}.{}: snapshot updated\n{report}", version.0, version.1);
    Ok(())
}
