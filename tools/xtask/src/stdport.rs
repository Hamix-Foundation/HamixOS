use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{fresh_dir, root, write_file};

const PATCH: &str = "userland/std/hamixos.patch";
pub const LIBC_VENDOR: &str = "vendor/libc-0.2.189";
const STAMP: &str = "hamixos.stamp";
const RUST_MANGLED: [&str; 2] = ["_ZN", "_R"];
const RUST_INTERNAL: [&str; 6] = ["anon.", "__rust", "rust_", "__rg_", "__rdl_", ".L"];

fn output(cmd: &mut Command, what: &str) -> Result<String, String> {
    let out = cmd.output().map_err(|e| format!("{what}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{what} failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("{what}: {e}"))
}

fn run(cmd: &mut Command, what: &str) -> Result<(), String> {
    output(cmd, what).map(|_| ())
}

fn sysroot_library() -> Result<PathBuf, String> {
    let sysroot = output(
        Command::new("rustc").args(["--print", "sysroot"]),
        "rustc --print sysroot",
    )?;
    let library = Path::new(sysroot.trim()).join("lib/rustlib/src/rust/library");
    match library.is_dir() {
        true => Ok(library),
        false => Err(format!(
            "{} not found: install the rust-src component",
            library.display()
        )),
    }
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| format!("{}: {e}", from.display()))?;
        let target = to.join(entry.file_name());
        match entry
            .file_type()
            .map_err(|e| format!("{}: {e}", entry.path().display()))?
            .is_dir()
        {
            true => copy_tree(&entry.path(), &target)?,
            false => crate::copy(&entry.path(), &target)?,
        }
    }
    Ok(())
}

fn stamp_text(patch: &str) -> Result<String, String> {
    let version = output(Command::new("rustc").arg("-vV"), "rustc -vV")?;
    Ok(format!("{version}\n{patch}"))
}

pub fn prepare() -> Result<PathBuf, String> {
    let patch_path = root().join(PATCH);
    let patch = std::fs::read_to_string(&patch_path).map_err(|e| format!("{}: {e}", patch_path.display()))?;
    let stamp = stamp_text(&patch)?;
    let dir = root().join("target").join("std-src");
    let library = dir.join("library");
    if std::fs::read_to_string(dir.join(STAMP)).is_ok_and(|s| s == stamp) {
        return Ok(library);
    }
    let pristine = sysroot_library()?;
    if !pristine.join(LIBC_VENDOR).is_dir() {
        return Err(format!(
            "{PATCH} is made for {LIBC_VENDOR}, which this toolchain's rust-src lacks"
        ));
    }
    fresh_dir(&dir)?;
    copy_tree(&pristine, &library)?;
    run(
        Command::new("git")
            .arg("apply")
            .arg(&patch_path)
            .current_dir(&library)
            .env("GIT_CEILING_DIRECTORIES", &dir),
        "git apply std patch",
    )?;
    write_file(&dir.join(STAMP), &stamp)?;
    Ok(library)
}

fn exported_by_c(symbol: &str) -> bool {
    !RUST_MANGLED
        .iter()
        .chain(RUST_INTERNAL.iter())
        .any(|p| symbol.starts_with(p))
}

pub fn export_c_abi(archive: &Path, out_dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    let merged = out_dir.join("libc-merged.o");
    let object = out_dir.join("libc.o");
    let keep = out_dir.join("exports.txt");
    let out = out_dir.join("libc.a");
    run(
        Command::new("ld.lld")
            .args(["-r", "--whole-archive"])
            .arg(archive)
            .arg("-o")
            .arg(&merged),
        "ld.lld -r libc.a",
    )?;
    let symbols = output(
        Command::new("llvm-nm")
            .args(["--defined-only", "--extern-only", "--format=just-symbols"])
            .arg(&merged),
        "llvm-nm libc",
    )?;
    let exports: Vec<&str> = symbols.lines().filter(|s| exported_by_c(s)).collect();
    crate::symbols::verify(&exports)?;
    write_file(&keep, &(exports.join("\n") + "\n"))?;
    run(
        Command::new("llvm-objcopy")
            .arg(format!("--keep-global-symbols={}", keep.display()))
            .arg(format!("--set-symbols-visibility={}=default", keep.display()))
            .arg(&merged)
            .arg(&object),
        "llvm-objcopy libc",
    )?;
    let fresh = out_dir.join("libc.a.new");
    if fresh.exists() {
        std::fs::remove_file(&fresh).map_err(|e| format!("{}: {e}", fresh.display()))?;
    }
    run(
        Command::new("llvm-ar").args(["rcsD"]).arg(&fresh).arg(&object),
        "llvm-ar libc",
    )?;
    let read = |p: &Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
    if !out.exists() || read(&fresh)? != read(&out)? {
        std::fs::rename(&fresh, &out).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    Ok(out)
}
