use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown};
use std::path::{Path, PathBuf};

const LIVE: &str = "/etc";
const NEW_SUFFIX: &str = ".pantry-new";
const ACCOUNT_FILES: [&str; 3] = ["passwd", "master.passwd", "group"];

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Keep,
    Yours,
    Write(Vec<u8>),
    Remove,
}

fn account(line: &str) -> &str {
    line.split(':').next().unwrap_or_default()
}

fn with_new_accounts(current: &[u8], new: &[u8]) -> Option<Vec<u8>> {
    let (current, new) = (std::str::from_utf8(current).ok()?, std::str::from_utf8(new).ok()?);
    let known: BTreeSet<&str> = current.lines().map(account).collect();
    let is_missing = |line: &&str| line.starts_with('_') && !known.contains(account(line));
    let mut text = current.to_string();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for line in new.lines().filter(is_missing) {
        text.push_str(line);
        text.push('\n');
    }
    Some(text.into_bytes())
}

fn decide(name: &str, current: Option<&[u8]>, old: Option<&[u8]>, new: Option<&[u8]>) -> Step {
    match (current, old, new) {
        (current, _, new) if current == new => Step::Keep,
        (None, None, Some(new)) => Step::Write(new.to_vec()),
        (None, _, _) => Step::Keep,
        (Some(current), _, Some(new)) if ACCOUNT_FILES.contains(&name) => match with_new_accounts(current, new) {
            Some(merged) if merged != current => Step::Write(merged),
            _ => Step::Keep,
        },
        (Some(current), Some(old), new) if current == old => new.map_or(Step::Remove, |new| Step::Write(new.to_vec())),
        (_, old, new) if old == new => Step::Keep,
        _ => Step::Yours,
    }
}

fn collect(root: &Path, directory: &Path, found: &mut BTreeSet<PathBuf>) -> io::Result<()> {
    let listing = match fs::read_dir(root.join(directory)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        listing => listing?,
    };
    for entry in listing {
        let entry = entry?;
        let path = directory.join(entry.file_name());
        match entry.file_type()? {
            kind if kind.is_dir() => collect(root, &path, found)?,
            kind if kind.is_file() => drop(found.insert(path)),
            _ => {}
        }
    }
    Ok(())
}

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(status) if status.is_file() => fs::read(path).map(Some),
        Ok(_) => Err(io::Error::from(io::ErrorKind::InvalidInput)),
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(None),
        Err(e) => Err(e),
    }
}

fn ensure_parent(from: &Path, name: &Path) -> io::Result<()> {
    let Some(parent) = name.parent().filter(|parent| !parent.as_os_str().is_empty()) else {
        return Ok(());
    };
    let live = Path::new(LIVE).join(parent);
    if live.is_dir() {
        return Ok(());
    }
    ensure_parent(from, parent)?;
    let status = fs::metadata(from.join(parent))?;
    fs::create_dir(&live)?;
    chown(&live, Some(status.uid()), Some(status.gid()))?;
    fs::set_permissions(&live, status.permissions())
}

fn write(from: &Path, name: &Path, data: &[u8]) -> io::Result<()> {
    ensure_parent(from, name)?;
    let live = Path::new(LIVE).join(name);
    let status = fs::metadata(&live).or_else(|_| fs::metadata(from.join(name)))?;
    let mut temporary = live.clone().into_os_string();
    temporary.push(NEW_SUFFIX);
    let _ = fs::remove_file(&temporary);
    fs::File::create_new(&temporary)
        .and_then(|file| file.set_permissions(fs::Permissions::from_mode(0o600)))
        .and_then(|()| fs::write(&temporary, data))
        .and_then(|()| chown(&temporary, Some(status.uid()), Some(status.gid())))
        .and_then(|()| fs::set_permissions(&temporary, status.permissions()))
        .and_then(|()| fs::rename(&temporary, &live))
        .inspect_err(|_| drop(fs::remove_file(&temporary)))
}

pub fn merge(old: &Path, new: &Path) -> io::Result<Vec<PathBuf>> {
    let mut names = BTreeSet::new();
    collect(old, Path::new(""), &mut names)?;
    collect(new, Path::new(""), &mut names)?;
    let mut kept = Vec::new();
    for name in names {
        let live = Path::new(LIVE).join(&name);
        let Ok(current) = read(&live) else {
            kept.push(live);
            continue;
        };
        let (before, after) = (read(&old.join(&name))?, read(&new.join(&name))?);
        let key = name.to_str().unwrap_or_default();
        match decide(key, current.as_deref(), before.as_deref(), after.as_deref()) {
            Step::Keep => {}
            Step::Yours => kept.push(live),
            Step::Write(data) => write(new, &name, &data)?,
            Step::Remove => fs::remove_file(&live)?,
        }
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn your_changes_win_and_untouched_files_follow_the_system() {
        let decide = |current, old, new| decide("x.conf", current, old, new);
        let (a, b, c) = (Some(&b"a"[..]), Some(&b"b"[..]), Some(&b"c"[..]));
        assert_eq!(decide(a, a, b), Step::Write(b"b".to_vec()));
        assert_eq!(decide(None, None, b), Step::Write(b"b".to_vec()));
        assert_eq!(decide(None, a, b), Step::Keep);
        assert_eq!(decide(c, a, a), Step::Keep);
        assert_eq!(decide(c, a, b), Step::Yours);
        assert_eq!(decide(c, None, b), Step::Yours);
        assert_eq!(decide(b, a, b), Step::Keep);
        assert_eq!(decide(a, a, None), Step::Remove);
        assert_eq!(decide(c, a, None), Step::Yours);
    }

    #[test]
    fn people_stay_and_new_system_accounts_arrive() {
        let merged = decide(
            "passwd",
            Some(b"root:*:0\n_old:*:5\noleh:*:1000"),
            Some(b"root:*:0\n"),
            Some(b"root:*:9\n_old:*:7\n_new:*:6\nlive:*:1\n"),
        );
        assert_eq!(
            merged,
            Step::Write(b"root:*:0\n_old:*:5\noleh:*:1000\n_new:*:6\n".to_vec())
        );
    }
}
