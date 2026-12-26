use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAGIC: &str = "070701";
const TRAILER: &str = "TRAILER!!!";
const ALIGN: usize = 4;
pub const REGULAR: u32 = 0o100000;
pub const DIRECTORY: u32 = 0o040000;
pub const SYMLINK: u32 = 0o120000;

#[derive(Clone, Copy)]
pub struct Entry<'a> {
    pub name: &'a str,
    pub mode: u32,
    pub data: &'a [u8],
    pub aliases: &'a [&'a str],
    pub uid: u32,
    pub gid: u32,
}

impl<'a> Entry<'a> {
    pub const fn dir(name: &'a str, mode: u32) -> Self {
        Self {
            name,
            mode: DIRECTORY | mode,
            data: &[],
            aliases: &[],
            uid: 0,
            gid: 0,
        }
    }

    pub const fn file(name: &'a str, mode: u32, data: &'a [u8]) -> Self {
        Self {
            name,
            mode: REGULAR | mode,
            data,
            aliases: &[],
            uid: 0,
            gid: 0,
        }
    }

    pub const fn symlink(name: &'a str, target: &'a str) -> Self {
        Self {
            name,
            mode: SYMLINK | 0o777,
            data: target.as_bytes(),
            aliases: &[],
            uid: 0,
            gid: 0,
        }
    }

    pub const fn owned(self, uid: u32, gid: u32) -> Self {
        Self { uid, gid, ..self }
    }

    pub const fn aliased(self, aliases: &'a [&'a str]) -> Self {
        Self { aliases, ..self }
    }
}

fn pad(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(ALIGN) {
        out.push(0);
    }
}

fn push(out: &mut Vec<u8>, ino: usize, e: &Entry) -> Result<(), String> {
    for alias in e.aliases {
        push_one(
            out,
            ino,
            &Entry {
                name: alias,
                data: &[],
                ..*e
            },
        )?;
    }
    push_one(out, ino, e)
}

fn push_one(out: &mut Vec<u8>, ino: usize, e: &Entry) -> Result<(), String> {
    let size = u32::try_from(e.data.len()).map_err(|_| format!("cpio: {} is larger than 4 GiB", e.name))?;
    let links = if e.mode & DIRECTORY != 0 {
        2
    } else {
        1 + e.aliases.len()
    };
    let fields = [
        ino as u32,
        e.mode,
        e.uid,
        e.gid,
        links as u32,
        0,
        size,
        0,
        0,
        0,
        0,
        e.name.len() as u32 + 1,
        0,
    ];
    out.extend_from_slice(MAGIC.as_bytes());
    for f in fields {
        out.extend_from_slice(format!("{f:08x}").as_bytes());
    }
    out.extend_from_slice(e.name.as_bytes());
    out.push(0);
    pad(out);
    out.extend_from_slice(e.data);
    pad(out);
    Ok(())
}

pub fn archive(entries: &[Entry]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        push(&mut out, i + 1, e)?;
    }
    push(
        &mut out,
        0,
        &Entry {
            mode: 0,
            ..Entry::dir(TRAILER, 0)
        },
    )?;
    Ok(out)
}

const HEADER_FIELDS: usize = 13;
const FIELD_DIGITS: usize = 8;
const HEADER_BYTES: usize = MAGIC.len() + HEADER_FIELDS * FIELD_DIGITS;

#[derive(Clone, Copy)]
pub struct Record<'a> {
    pub inode: u32,
    pub name: &'a str,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub data: &'a [u8],
}

fn record(archive: &[u8]) -> Option<(Record<'_>, usize)> {
    let header = std::str::from_utf8(archive.get(..HEADER_BYTES)?).ok()?;
    let fields = header.strip_prefix(MAGIC)?;
    let field = |index: usize| {
        let at = index * FIELD_DIGITS;
        u32::from_str_radix(fields.get(at..at + FIELD_DIGITS)?, 16).ok()
    };
    let (size, name_bytes) = (field(6)? as usize, field(11)? as usize);
    let name_end = HEADER_BYTES + name_bytes;
    let name = archive.get(HEADER_BYTES..name_end)?.strip_suffix(&[0])?;
    let data_at = name_end.next_multiple_of(ALIGN);
    let record = Record {
        inode: field(0)?,
        name: std::str::from_utf8(name).ok()?,
        mode: field(1)?,
        uid: field(2)?,
        gid: field(3)?,
        data: archive.get(data_at..data_at + size)?,
    };
    Some((record, (data_at + size).next_multiple_of(ALIGN)))
}

pub fn records(archive: &[u8]) -> Result<Vec<Record<'_>>, String> {
    let mut found = Vec::new();
    let mut at = 0;
    loop {
        let (next, length) = record(&archive[at.min(archive.len())..]).ok_or("the initrd is damaged")?;
        if next.name == TRAILER {
            return Ok(found);
        }
        found.push(next);
        at += length;
    }
}

pub fn rebuild(records: &[Record]) -> Result<Vec<u8>, String> {
    let mut links: BTreeMap<u32, (Vec<&str>, Record)> = BTreeMap::new();
    let mut order = Vec::new();
    for record in records {
        match links.get_mut(&record.inode) {
            None => {
                order.push(record.inode);
                links.insert(record.inode, (Vec::new(), *record));
            }
            Some((aliases, first)) => {
                aliases.push(record.name);
                if first.data.is_empty() {
                    first.data = record.data;
                }
            }
        }
    }
    let entries: Vec<Entry> = order
        .iter()
        .map(|inode| {
            let (aliases, record) = &links[inode];
            Entry {
                name: record.name,
                mode: record.mode,
                data: record.data,
                aliases,
                uid: record.uid,
                gid: record.gid,
            }
        })
        .collect();
    archive(&entries)
}

pub const PATTERN_NAME: &str = "etc/selftest/pattern";
pub const PATTERN_LINK: &str = "etc/selftest/pattern-link";
pub const PATTERN_SYMLINK: &str = "etc/selftest/pattern-symlink";
pub const SELFTEST_PATH: &str = "bin/microhx-selftest";
pub const PATTERN_LEN: usize = 4099;

pub fn pattern() -> Vec<u8> {
    (0..PATTERN_LEN).map(|i| (i * 7 + i / 251) as u8).collect()
}

fn missing_directories(entries: &[Entry], programs: &[(String, PathBuf)]) -> Vec<String> {
    let mut missing: Vec<String> = Vec::new();
    for (name, _) in programs {
        let mut parents: Vec<&str> = Path::new(name)
            .ancestors()
            .skip(1)
            .filter_map(Path::to_str)
            .filter(|p| !p.is_empty())
            .collect();
        parents.reverse();
        for parent in parents {
            let known = entries.iter().any(|e| e.name == parent) || missing.iter().any(|m| m == parent);
            if !known {
                missing.push(parent.to_string());
            }
        }
    }
    missing
}

pub fn selftest_initrd(root_task: &Path, programs: &[(String, PathBuf)], init_config: &str) -> Result<PathBuf, String> {
    let read = |p: &Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    let elf = read(root_task)?;
    let images = programs
        .iter()
        .map(|(_, path)| read(path))
        .collect::<Result<Vec<_>, _>>()?;
    let pattern = pattern();
    let assets = crate::userland::desktop_assets()?;
    let themes: Vec<(String, Vec<(String, &str)>)> = crate::userland::NOOK_THEMES
        .iter()
        .map(|(name, contents)| {
            let dir = format!("usr/share/nook/themes/{name}");
            let files = crate::userland::THEME_FILES
                .iter()
                .zip(contents)
                .map(|(file, data)| (format!("{dir}/{file}"), *data))
                .collect();
            (dir, files)
        })
        .collect();
    let pantry = crate::pantry::image_files()?;
    let mut entries = vec![
        Entry::dir("etc", 0o755),
        Entry::dir("etc/selftest", 0o755),
        Entry::file(PATTERN_NAME, 0o644, &pattern).aliased(&[PATTERN_LINK]),
        Entry::symlink(PATTERN_SYMLINK, "pattern"),
        Entry::file("etc/passwd", 0o644, crate::userland::PASSWD.as_bytes()),
        Entry::file("etc/master.passwd", 0o600, crate::userland::MASTER_PASSWD.as_bytes()),
        Entry::file("etc/group", 0o644, crate::userland::GROUP.as_bytes()),
        Entry::file("etc/doas.conf", 0o644, crate::userland::DOAS_CONFIG.as_bytes()),
        Entry::file(
            crate::userland::PROFILE_PATH,
            0o644,
            crate::userland::PROFILE.as_bytes(),
        ),
        Entry::file(crate::userland::INIT_CONFIG_PATH, 0o644, init_config.as_bytes()),
        Entry::file(
            crate::userland::NETWORK_FILES[0].0,
            0o644,
            crate::userland::NETWORK_FILES[0].1.as_bytes(),
        ),
        Entry::file(
            crate::userland::NETWORK_FILES[1].0,
            0o644,
            crate::userland::NETWORK_FILES[1].1.as_bytes(),
        ),
        Entry::file(
            crate::userland::NETWORK_FILES[2].0,
            0o644,
            crate::userland::NETWORK_FILES[2].1.as_bytes(),
        ),
        Entry::file(
            crate::userland::NOOK_CONFIG_PATH,
            0o644,
            crate::userland::NOOK_CONFIG.as_bytes(),
        ),
        Entry::dir("root", 0o700),
        Entry::dir("home", 0o755),
        Entry::dir("var", 0o755),
        Entry::dir("var/run", 0o755),
        Entry::dir("var/log", 0o755),
        Entry::dir("bin", 0o755),
        Entry::dir("mnt", 0o755),
        Entry::dir("tmp", 0o1777),
        Entry::dir("dev", 0o555),
        Entry::file(SELFTEST_PATH, 0o755, &elf),
    ];
    entries.extend(
        crate::userland::NOOK_DIRECTORIES
            .iter()
            .map(|&dir| Entry::dir(dir, 0o755)),
    );
    entries.extend(
        crate::pantry::IMAGE_DIRECTORIES
            .iter()
            .map(|&dir| Entry::dir(dir, 0o755)),
    );
    entries.extend(pantry.iter().map(|(path, data)| Entry::file(path, 0o644, data)));
    entries.push(Entry::dir("usr/share/hxutils", 0o755));
    entries.push(Entry::file(
        crate::userland::UTILS_TEST_PATH,
        0o755,
        crate::userland::UTILS_TEST.as_bytes(),
    ));
    entries.extend(
        crate::userland::NOOK_SOUNDS
            .iter()
            .map(|&(file, data)| Entry::file(file, 0o644, data)),
    );
    for (dir, files) in &themes {
        entries.push(Entry::dir(dir, 0o755));
        entries.extend(
            files
                .iter()
                .map(|(path, data)| Entry::file(path, 0o644, data.as_bytes())),
        );
    }
    entries.extend(
        crate::userland::ASSET_DIRECTORIES
            .iter()
            .map(|&dir| Entry::dir(dir, 0o755)),
    );
    entries.extend(assets.iter().map(|(name, data)| Entry::file(name, 0o644, data)));
    entries.extend(
        crate::userland::FONT_DIRECTORIES
            .iter()
            .map(|&dir| Entry::dir(dir, 0o755)),
    );
    entries.extend(
        crate::userland::FONTS
            .iter()
            .map(|&(file, data)| Entry::file(file, 0o644, data)),
    );
    entries.extend(
        crate::userland::HOMES
            .iter()
            .map(|&(home, uid, gid)| Entry::dir(home, 0o755).owned(uid, gid)),
    );
    let missing = missing_directories(&entries, programs);
    entries.extend(missing.iter().map(|dir| Entry::dir(dir, 0o755)));
    entries.extend(programs.iter().zip(&images).map(|((name, _), data)| {
        Entry::file(name, crate::userland::mode_of(name), data).aliased(crate::userland::aliases(name))
    }));
    let bytes = archive(&entries)?;
    let path = root_task.with_file_name("initrd.cpio");
    std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_it_writes() {
        let entries = [
            Entry::dir("etc", 0o755),
            Entry::file("etc/a", 0o640, b"hello").owned(5, 6),
            Entry::file("bin/tool", 0o755, b"program!").aliased(&["bin/other"]),
            Entry::symlink("link", "etc/a"),
        ];
        let bytes = archive(&entries).unwrap();
        let found = records(&bytes).unwrap();
        let names: Vec<&str> = found.iter().map(|r| r.name).collect();
        assert_eq!(names, ["etc", "etc/a", "bin/other", "bin/tool", "link"]);
        assert_eq!((found[1].uid, found[1].gid, found[1].data), (5, 6, &b"hello"[..]));
        assert_eq!(found[1].mode, REGULAR | 0o640);
        assert_eq!(found[2].inode, found[3].inode);
        assert_eq!((found[2].data, found[3].data), (&b""[..], &b"program!"[..]));
        assert_eq!(found[4].data, b"etc/a");
        assert!(records(&bytes[..bytes.len() - 60]).is_err());
    }
}
