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
