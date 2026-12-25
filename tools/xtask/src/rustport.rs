use std::path::{Path, PathBuf};
use std::process::Command;

use crate::foreign::{self, Foreign};
use crate::{Arch, ports, root, stdport, userland};

pub struct CargoProgram {
    pub source: &'static str,
    pub copied: &'static [&'static str],
    pub binary: &'static str,
    pub crates: &'static [&'static str],
    pub links: &'static [&'static str],
    pub install: &'static str,
    pub extras: &'static [(&'static str, &'static str)],
    pub data: &'static [(&'static str, &'static str)],
}

const VENDORED_STAMP: &str = ".hamixos-vendored";
const CHECKSUM: &str = ".cargo-checksum.json";
const VENDOR_SOURCE: &str = "hamixos-vendor";
const PROFILE_OVERRIDES: [(&str, &str); 2] = [
    ("CARGO_PROFILE_RELEASE_LTO", "off"),
    ("CARGO_PROFILE_RELEASE_CODEGEN_UNITS", "16"),
];

fn source_dir(spec: &CargoProgram) -> Result<PathBuf, String> {
    let dir = root()
        .parent()
        .map(|parent| parent.join(spec.source))
        .ok_or("the repository has no parent directory")?;
    match dir.join("Cargo.toml").is_file() {
        true => Ok(dir),
        false => Err(format!(
            "{}: no Cargo.toml, the sources are expected there",
            dir.display()
        )),
    }
}

fn copy_entry(from: &Path, to: &Path) -> Result<(), String> {
    match from.is_dir() {
        true => foreign::copy_tree(from, to),
        false => std::fs::copy(from, to)
            .map(drop)
            .map_err(|e| format!("{}: {e}", from.display())),
    }
}

fn fresh_copy(spec: &CargoProgram, source: &Path, copy: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(copy);
    std::fs::create_dir_all(copy).map_err(|e| format!("{}: {e}", copy.display()))?;
    for entry in spec.copied {
        copy_entry(&source.join(entry), &copy.join(entry))?;
    }
    Ok(())
}

fn apply(patch: &Path, dir: &Path) -> Result<(), String> {
    foreign::run(
        Command::new("git")
            .current_dir(dir)
            .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap_or(dir))
            .args(["apply", "-p1"])
            .arg(patch),
        &format!("git apply {}", patch.display()),
    )
}

fn patches_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(listing) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut patches: Vec<PathBuf> = listing
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "patch"))
        .collect();
    patches.sort();
    patches
}

fn vendor(port: &Foreign, copy: &Path, std_vendor: &Path) -> Result<PathBuf, String> {
    let dir = foreign::ports_dir().join("vendor").join(port.name);
    if dir.join(VENDORED_STAMP).exists() {
        return Ok(dir);
    }
    let _ = std::fs::remove_dir_all(&dir);
    foreign::run(
        Command::new("cargo")
            .current_dir(copy)
            .args(["--offline", "vendor", "--versioned-dirs", "--quiet"])
            .arg(&dir),
        &format!("cargo vendor {}", port.name),
    )?;
    for entry in std::fs::read_dir(std_vendor).map_err(|e| format!("{}: {e}", std_vendor.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let target = dir.join(entry.file_name());
        if !target.exists() {
            foreign::copy_tree(&entry.path(), &target)?;
        }
    }
    foreign::write(&dir.join(VENDORED_STAMP), port.name)?;
    Ok(dir)
}

fn package_name(crate_dir: &str) -> &str {
    crate_dir.rsplit_once('-').map_or(crate_dir, |(name, _)| name)
}

fn patch_key(crate_dir: &str) -> String {
    crate_dir.replace(['-', '.', '+'], "_")
}

fn patched_crates(port: &Foreign, spec: &CargoProgram, vendored: &Path, build: &Path) -> Result<String, String> {
    let recipe = root().join("ports").join(port.name).join("crates");
    let mut table = String::new();
    for crate_dir in spec.crates {
        let copy = build.join("crates").join(crate_dir);
        let _ = std::fs::remove_dir_all(&copy);
        foreign::copy_tree(&vendored.join(crate_dir), &copy)?;
        let _ = std::fs::remove_file(copy.join(CHECKSUM));
        apply(&recipe.join(format!("{crate_dir}.patch")), &copy)?;
        table.push_str(&format!(
            "{} = {{ package = \"{}\", path = {:?} }}\n",
            patch_key(crate_dir),
            package_name(crate_dir),
            foreign::display(&copy)
        ));
    }
    Ok(table)
}

fn cargo_command(copy: &Path, vendored: &Path, library: &Path) -> Command {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(copy)
        .env("RUSTC_BOOTSTRAP", "1")
        .env("__CARGO_TESTS_ONLY_SRC_ROOT", library)
        .arg("--config")
        .arg(format!("source.crates-io.replace-with={VENDOR_SOURCE:?}"))
        .arg("--config")
        .arg(format!(
            "source.{VENDOR_SOURCE}.directory={:?}",
            foreign::display(vendored)
        ))
        .arg("--offline");
    cmd
}

fn rust_flags(arch: Arch, spec: &CargoProgram) -> String {
    let lib = foreign::sysroot(arch).join("lib");
    let mut flags = format!("-L native={}", foreign::display(&lib));
    for link in spec.links {
        let argument = match link.strip_prefix('@') {
            Some(file) => format!("@{}", foreign::display(&lib.join(file))),
            None => link.to_string(),
        };
        flags.push_str(&format!(" -C link-arg={argument}"));
    }
    flags
}

fn install(port: &Foreign, spec: &CargoProgram, source: &Path, elf: &Path, arch: Arch) -> Result<(), String> {
    let destination = ports::install_root(arch);
    let target = destination.join(spec.install);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    userland::strip_debug(elf, &target)?;
    let recipe = root().join("ports").join(port.name);
    let files = spec
        .extras
        .iter()
        .map(|(from, to)| (recipe.join(from), to))
        .chain(spec.data.iter().map(|(from, to)| (source.join(from), to)));
    for (from, to) in files {
        let target = destination.join(to);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(&from, &target).map_err(|e| format!("{}: {e}", from.display()))?;
    }
    Ok(())
}

pub fn build(arch: Arch, port: &Foreign, spec: &CargoProgram) -> Result<(), String> {
    let source = source_dir(spec)?;
    let library = stdport::prepare()?;
    let build = foreign::build_dir(arch, port.name);
    let copy = build.join("source");
    fresh_copy(spec, &source, &copy)?;
    for patch in patches_in(&root().join("ports").join(port.name)) {
        apply(&patch, &copy)?;
    }
    let manifest = copy.join("Cargo.toml");
    let original = std::fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    foreign::write(&manifest, &format!("{original}\n[workspace]\n"))?;
    let vendored = vendor(port, &copy, &library.join("vendor"))?;
    let libc = library.join(stdport::LIBC_VENDOR);
    let libc_version = package_version(&libc)?;
    let crates = patched_crates(port, spec, &vendored, &build)?;
    foreign::write(
        &manifest,
        &format!(
            "{original}\n[workspace]\n\n[patch.crates-io]\nlibc = {{ path = {:?} }}\n{crates}",
            foreign::display(&libc)
        ),
    )?;
    foreign::run(
        cargo_command(&copy, &vendored, &library).args(["update", "--quiet", "-p", "libc", "--precise", &libc_version]),
        &format!("cargo update libc for {}", port.name),
    )?;
    let target_dir = build.join("target");
    foreign::run(
        cargo_command(&copy, &vendored, &library)
            .envs(PROFILE_OVERRIDES)
            .env("RUSTFLAGS", rust_flags(arch, spec))
            .args(["build", "--release", "-Zjson-target-spec", "--target"])
            .arg(userland::target_spec(arch))
            .args(["-Zbuild-std=std,panic_abort", "--target-dir"])
            .arg(&target_dir),
        &format!("cargo build {}", port.name),
    )?;
    let elf = target_dir
        .join(userland::target_name(arch))
        .join("release")
        .join(spec.binary);
    install(port, spec, &source, &elf, arch)
}

fn package_version(crate_dir: &Path) -> Result<String, String> {
    crate_dir
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.rsplit_once('-'))
        .map(|(_, version)| version.to_string())
        .ok_or_else(|| format!("{}: no version in the directory name", crate_dir.display()))
}
