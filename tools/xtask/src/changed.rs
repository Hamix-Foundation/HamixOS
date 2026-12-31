use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use crate::nook_browser;

const EVERYTHING_DEPENDS_ON: [&str; 5] = [
    "Cargo.toml",
    nook_browser::WORKSPACE,
    ".cargo/",
    "microhx/config/",
    "rust-toolchain",
];
const TARGET_SPEC_FOLDER: &str = "userland/targets/";
const STD_FOLDER: &str = "userland/std/";
const LIBC: &str = "hxlibc";

#[derive(Debug)]
struct Package {
    name: String,
    needs: Vec<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Affected {
    Everything,
    Only(BTreeSet<String>),
}

impl Affected {
    pub fn pick<'a>(&self, packages: &[&'a str]) -> Vec<&'a str> {
        match self {
            Self::Everything => packages.to_vec(),
            Self::Only(names) => packages.iter().copied().filter(|p| names.contains(*p)).collect(),
        }
    }
}

fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn quoted(text: &str) -> Option<&str> {
    text.split('"').nth(1)
}

fn read_package(folder: &Path, manifest: &str) -> Option<Package> {
    let (mut section, mut name, mut needs) = ("", None, Vec::new());
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
        } else if section == "[package]" && line.starts_with("name") {
            name = quoted(line).map(String::from);
        } else if section.contains("dependencies")
            && let Some(path) = line.split_once("path = ").and_then(|(_, rest)| quoted(rest))
        {
            needs.push(normal(&folder.join(path)));
        }
    }
    name.map(|name| Package { name, needs })
}

fn affected_by(files: &[String], packages: &BTreeMap<PathBuf, Package>, std_members: &[&str]) -> Affected {
    let shared = |file: &str| {
        let is_root = EVERYTHING_DEPENDS_ON
            .iter()
            .any(|p| file == *p || p.ends_with('/') && file.starts_with(p));
        is_root || file.starts_with(TARGET_SPEC_FOLDER)
    };
    if files.iter().any(|f| shared(f)) {
        return Affected::Everything;
    }
    let mut names = BTreeSet::new();
    let mut folders = BTreeSet::new();
    for file in files {
        if file.starts_with(STD_FOLDER) {
            names.extend(std_members.iter().map(|n| String::from(*n)));
        }
        let owner = Path::new(file).ancestors().find(|a| packages.contains_key(*a));
        folders.extend(owner.map(Path::to_path_buf));
    }
    loop {
        let users: Vec<PathBuf> = packages
            .iter()
            .filter(|(folder, p)| !folders.contains(*folder) && p.needs.iter().any(|n| folders.contains(n)))
            .map(|(folder, _)| folder.clone())
            .collect();
        if users.is_empty() {
            break;
        }
        folders.extend(users);
    }
    names.extend(folders.iter().filter_map(|f| packages.get(f)).map(|p| p.name.clone()));
    if names.contains(LIBC) {
        names.extend(std_members.iter().map(|n| String::from(*n)));
    }
    Affected::Only(names)
}

fn git(root: &Path, arguments: &[&str]) -> Result<Vec<String>, String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(arguments)
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {}: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(String::from)
        .collect())
}

pub fn files(root: &Path) -> Result<Vec<String>, String> {
    let mut files = git(root, &["diff", "--name-only", "@{upstream}"])?;
    files.extend(git(root, &["ls-files", "--others", "--exclude-standard"])?);
    files.extend(files_of_browser(&root.join(nook_browser::FOLDER)));
    Ok(files)
}

fn files_of_browser(folder: &Path) -> Vec<String> {
    if !folder.join(".git").exists() {
        return Vec::new();
    }
    let committed = git(folder, &["diff", "--name-only", "@{upstream}"]).unwrap_or_default();
    let status = ["status", "--porcelain", "--no-renames", "--untracked-files=all"];
    let edited = git(folder, &status).unwrap_or_default();
    let edited = edited.iter().filter_map(|line| line.get(3..)).map(String::from);
    let named = committed.into_iter().chain(edited);
    named.map(|file| format!("{}/{file}", nook_browser::FOLDER)).collect()
}

fn manifests_of_browser(root: &Path) -> Vec<String> {
    let packages = std::fs::read_dir(root.join(nook_browser::FOLDER)).into_iter().flatten();
    let folders = packages.flatten().map(|entry| entry.path());
    let manifests = folders.flat_map(|folder| [folder.join("Cargo.toml"), folder.join("core/Cargo.toml")]);
    let inside = manifests.filter(|m| m.is_file());
    inside
        .filter_map(|m| m.strip_prefix(root).ok()?.to_str().map(String::from))
        .collect()
}

pub fn affected(root: &Path, files: &[String], std_members: &[&str]) -> Result<Affected, String> {
    let listed = [
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
        "*Cargo.toml",
    ];
    let mut packages = BTreeMap::new();
    for manifest in git(root, &listed)?.into_iter().chain(manifests_of_browser(root)) {
        let folder = Path::new(&manifest)
            .parent()
            .map_or_else(PathBuf::new, Path::to_path_buf);
        let Ok(text) = std::fs::read_to_string(root.join(&manifest)) else {
            continue;
        };
        if let Some(package) = read_package(&folder, &text) {
            packages.insert(folder, package);
        }
    }
    Ok(affected_by(files, &packages, std_members))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use super::{Affected, affected_by, read_package};

    fn workspace() -> BTreeMap<PathBuf, super::Package> {
        let manifests = [
            ("userland/draw", "[package]\nname = \"draw\"\n"),
            (
                "userland/nook/scene",
                "[package]\nname = \"scene\"\n[dependencies]\ndraw = { path = \"../../draw\" }\n",
            ),
            (
                "userland/web",
                "[package]\nname = \"web\"\n[dependencies]\nscene = { path = \"../nook/scene\" }\n",
            ),
            ("userland/libc", "[package]\nname = \"hxlibc\"\n"),
        ];
        manifests
            .into_iter()
            .filter_map(|(folder, text)| read_package(Path::new(folder), text).map(|p| (PathBuf::from(folder), p)))
            .collect()
    }

    fn names(files: &[&str]) -> Vec<String> {
        let files: Vec<String> = files.iter().map(|f| String::from(*f)).collect();
        match affected_by(&files, &workspace(), &["tools"]) {
            Affected::Everything => vec!["everything".into()],
            Affected::Only(names) => names.into_iter().collect(),
        }
    }

    #[test]
    fn a_change_reaches_the_packages_that_use_it() {
        assert_eq!(names(&["userland/draw/src/lib.rs"]), ["draw", "scene", "web"]);
        assert_eq!(names(&["userland/web/src/lib.rs"]), ["web"]);
        assert_eq!(names(&["userland/libc/include/stdio.h"]), ["hxlibc", "tools"]);
        assert!(names(&["docs/ROADMAP.md"]).is_empty());
        assert_eq!(names(&[".cargo/config.toml"]), ["everything"]);
        assert_eq!(names(&["Cargo.toml"]), ["everything"]);
    }
}
