use std::path::{Path, PathBuf};
use std::process::Command;

use hxpantry::{Index, KEY_NOTICE, ListFiles, PACKAGE_LIST, PublicKey, SYSTEM_LIST, Signature};

use crate::{Arch, Options, pantry, release, run_step};

const LISTS: [ListFiles; 2] = [PACKAGE_LIST, SYSTEM_LIST];
const SIGNED: [ListFiles; 3] = [KEY_NOTICE, PACKAGE_LIST, SYSTEM_LIST];
const DESTINATION_FILE: &str = "destination";
const PUBLIC_MODES: &str = "--chmod=D755,F644";
const ANSWER_SECONDS: &str = "20";

#[derive(Clone, Copy, Default)]
pub struct Choices {
    pub is_built: bool,
    pub dry_run: bool,
    pub prune: bool,
}

struct Destination(String);

impl Destination {
    fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim().trim_end_matches('/');
        match text.is_empty() || text.starts_with('-') || text.contains(char::is_control) {
            true => Err(format!("publish: {text:?} is not a directory or user@host:directory")),
            false => Ok(Self(text.to_string())),
        }
    }

    fn choose(given: Option<&String>) -> Result<Self, String> {
        if let Some(text) = given {
            return Self::parse(text);
        }
        let path = pantry::key_path().with_file_name(DESTINATION_FILE);
        let text = std::fs::read_to_string(&path).map_err(|e| {
            format!(
                "publish: give the destination after -- (a directory or user@host:directory), or write it to {}: {e}",
                path.display()
            )
        })?;
        Self::parse(&text)
    }

    fn is_remote(&self) -> bool {
        self.0.split('/').next().is_some_and(|start| start.contains(':'))
    }

    fn of(&self, arch: Arch) -> String {
        format!("{}/{}/", self.0, arch.name())
    }
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn verify_list(dir: &Path, arch: &str, key: &PublicKey, files: ListFiles) -> Result<Index, String> {
    let index = files.index;
    let bytes = read(&dir.join(index))?;
    let text = |file: &str| String::from_utf8(read(&dir.join(file))?).map_err(|e| format!("{file}: {e}"));
    let signature = Signature::parse(&text(files.signature)?, Some(&text(files.lasting_signature)?))
        .map_err(|e| format!("{index}: bad signature: {e:?}"))?;
    if signature.key != pantry::REPOSITORY || !signature.verifies(key, &bytes) {
        return Err(format!("{index}: the signature does not belong to this key"));
    }
    let text = String::from_utf8(bytes).map_err(|e| format!("{index}: {e}"))?;
    let list = Index::parse(&text).map_err(|e| format!("{index}: {e:?}"))?;
    if list.repository != pantry::REPOSITORY || list.arch != arch {
        return Err(format!("{index}: made for {} {}", list.repository, list.arch));
    }
    for package in &list.packages {
        let bytes = read(&dir.join(&package.archive))?;
        if bytes.len() as u64 != package.size || hxsign::sha256(&bytes) != package.sha256 {
            return Err(format!("{}: differs from {index}", package.archive));
        }
        println!("publish: {arch} {} {}", package.name, package.version);
    }
    Ok(list)
}

fn verify(dir: &Path, arch: &str, key: &PublicKey) -> Result<(), String> {
    LISTS
        .into_iter()
        .try_for_each(|list| verify_list(dir, arch, key, list).map(drop))
        .map_err(|e| format!("{}: {e}", dir.display()))
}

fn copy(dir: &Path, to: &str, dry_run: bool, rules: &[&str]) -> Command {
    let mut rsync = Command::new("rsync");
    rsync.args(["-rtv", "--checksum", "--mkpath", "--delay-updates", PUBLIC_MODES]);
    if dry_run {
        rsync.arg("--dry-run");
    }
    rsync.args(rules).arg("--").arg(format!("{}/", dir.display())).arg(to);
    rsync
}

fn upload(dir: &Path, to: &str, choices: Choices) -> Result<(), String> {
    let without_lists: Vec<String> = SIGNED
        .into_iter()
        .flat_map(ListFiles::all)
        .map(|file| format!("--exclude=/{file}"))
        .collect();
    let without_lists: Vec<&str> = without_lists.iter().map(String::as_str).collect();
    let mut steps: Vec<(&str, &[&str])> = vec![("archives", &without_lists), ("signed lists", &[])];
    if choices.prune {
        steps.push(("removing old archives", &["--delete"]));
    }
    steps
        .into_iter()
        .try_for_each(|(name, rules)| run_step(&format!("{to}: {name}"), &mut copy(dir, to, choices.dry_run, rules)))
}

fn check_site(dir: &Path, arch: Arch) -> Result<(), String> {
    for file in SIGNED.into_iter().flat_map(ListFiles::all) {
        let url = format!("{}/{}/{file}", pantry::DEFAULT_URL, arch.name());
        let answer = Command::new("curl")
            .args(["-sS", "--fail", "--max-time", ANSWER_SECONDS, "--", &url])
            .output()
            .map_err(|e| format!("curl: {e}"))?;
        if !answer.status.success() {
            let reason = String::from_utf8_lossy(&answer.stderr);
            return Err(format!("the files are uploaded, but {url} fails: {}", reason.trim()));
        }
        if answer.stdout != read(&dir.join(file))? {
            return Err(format!(
                "the files are uploaded, but {url} answers something else (another directory or a redirect to https?)"
            ));
        }
    }
    println!("publish: {} serves the new {} lists", pantry::DEFAULT_URL, arch.name());
    Ok(())
}

pub fn command(arches: &[Arch], base: &Options, choices: Choices) -> Result<(), String> {
    let destination = Destination::choose(base.extra.first())?;
    let repository: PathBuf = pantry::default_output();
    if !choices.is_built {
        for &arch in arches {
            let options = Options {
                arch,
                extra: Vec::new(),
                ..base.clone()
            };
            pantry::build(&options, release::version(), &repository)?;
        }
    }
    let key = pantry::public_key_text()?;
    let key = PublicKey::parse(&key).map_err(|e| format!("the public key: {e:?}"))?;
    let root = pantry::root_public_key()?;
    for arch in arches {
        let dir = repository.join(arch.name());
        if pantry::read_notice(&dir, &root)?.key != key {
            return Err(format!("{}: the key notice names another key", dir.display()));
        }
        verify(&dir, arch.name(), &key)?;
    }
    for &arch in arches {
        upload(&repository.join(arch.name()), &destination.of(arch), choices)?;
    }
    if destination.is_remote() && !choices.dry_run {
        for &arch in arches {
            check_site(&repository.join(arch.name()), arch)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hxpantry::{Package, SecretKey};

    const SEED: [u8; 32] = [7; 32];

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hamix-publish-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn repository(name: &str) -> PathBuf {
        let dir = scratch(name);
        for files in LISTS {
            let index = files.index;
            let archive = format!("{}-1.0-x86_64.tar", index.to_lowercase());
            std::fs::write(dir.join(&archive), b"archive").unwrap();
            let text = Index {
                repository: pantry::REPOSITORY.into(),
                arch: "x86_64".into(),
                serial: 1,
                packages: vec![Package {
                    name: index.to_lowercase(),
                    version: "1.0".into(),
                    summary: "test".into(),
                    license: "MIT".into(),
                    depends: Vec::new(),
                    archive,
                    size: 7,
                    installed_size: 7,
                    sha256: hxsign::sha256(b"archive"),
                }],
            }
            .render();
            let signed = Signature::create(pantry::REPOSITORY, &SecretKey::new(&SEED), text.as_bytes()).render();
            std::fs::write(dir.join(index), &text).unwrap();
            std::fs::write(dir.join(files.signature), signed.classic).unwrap();
            std::fs::write(dir.join(files.lasting_signature), signed.lasting).unwrap();
        }
        dir
    }

    #[test]
    fn destinations_are_local_or_remote() {
        assert!(Destination::parse("me@host:/srv/pantry/").unwrap().is_remote());
        assert!(!Destination::parse("/srv/a:b").unwrap().is_remote());
        assert_eq!(
            Destination::parse("/srv/pantry/\n").unwrap().of(Arch::X86_64),
            "/srv/pantry/x86_64/"
        );
        assert!(Destination::parse(" ").is_err());
        assert!(Destination::parse("--rsh=x").is_err());
    }

    #[test]
    fn only_intact_repositories_are_published() {
        let key = SecretKey::new(&SEED).public();
        let dir = repository("intact");
        assert_eq!(verify(&dir, "x86_64", &key), Ok(()));
        assert!(verify(&dir, "aarch64", &key).is_err());
        assert!(verify(&dir, "x86_64", &SecretKey::new(&[8; 32]).public()).is_err());
        std::fs::write(dir.join("index-1.0-x86_64.tar"), b"changed").unwrap();
        assert!(verify(&dir, "x86_64", &key).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn old_archives_stay_until_pruned() {
        let (dir, site) = (repository("source"), scratch("site"));
        let to = format!("{}/x86_64/", site.display());
        let old = site.join("x86_64/old-0.9-x86_64.tar");
        let dry = Choices {
            dry_run: true,
            ..Choices::default()
        };
        upload(&dir, &to, dry).unwrap();
        assert!(!site.join("x86_64/INDEX").exists());
        upload(&dir, &to, Choices::default()).unwrap();
        assert_eq!(
            verify(&site.join("x86_64"), "x86_64", &SecretKey::new(&SEED).public()),
            Ok(())
        );
        std::fs::write(&old, b"old").unwrap();
        upload(&dir, &to, Choices::default()).unwrap();
        assert!(old.exists());
        let prune = Choices {
            prune: true,
            ..Choices::default()
        };
        upload(&dir, &to, prune).unwrap();
        assert!(!old.exists());
        for scratch in [dir, site] {
            std::fs::remove_dir_all(scratch).unwrap();
        }
    }
}
