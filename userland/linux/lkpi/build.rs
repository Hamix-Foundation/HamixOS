use std::path::{Path, PathBuf};
use std::process::Command;

const HEADERS: &str = "include";
const DRIVER: &str = "check/gpu.c";
const MEMORY: &str = "check/memory.c";
const LINUX_TREE: &str = "../../../target/ports/src/linux";
const LINUX_SOURCES: [&str; 2] = ["lib/rbtree.c", "drivers/gpu/drm/drm_mm.c"];
const FLAGS: [&str; 14] = [
    "-std=gnu11",
    "-O2",
    "-ffreestanding",
    "-fPIE",
    "-fno-stack-protector",
    "-fno-strict-aliasing",
    "-fno-omit-frame-pointer",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-Wno-unused-parameter",
    "-Wno-sign-compare",
    "-Wno-initializer-overrides",
    "-c",
];

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

fn compile(source: &Path, headers: &[PathBuf]) {
    println!("cargo:rerun-if-changed={}", source.display());
    let name = source.file_stem().unwrap_or_default();
    let object = Path::new(&variable("OUT_DIR")).join(name).with_extension("o");
    let mut clang = Command::new("clang");
    clang
        .arg(format!(
            "--target={}-unknown-none-elf",
            variable("CARGO_CFG_TARGET_ARCH")
        ))
        .args(FLAGS)
        .args(headers.iter().flat_map(|dir| [Path::new("-I"), dir]))
        .arg(source)
        .arg("-o")
        .arg(&object);
    let status = clang.status();
    assert!(
        status.as_ref().is_ok_and(|status| status.success()),
        "{clang:?}: {status:?}"
    );
    println!("cargo:rustc-link-arg-bins={}", object.display());
}

fn main() {
    println!("cargo:rerun-if-changed={HEADERS}");
    if variable("CARGO_CFG_TARGET_OS") != "hamixos" {
        return;
    }
    let own = PathBuf::from(HEADERS);
    compile(Path::new(DRIVER), std::slice::from_ref(&own));
    if variable("CARGO_FEATURE_LINUX_SOURCES").is_empty() {
        return;
    }
    let tree = Path::new(LINUX_TREE);
    let headers = [own, tree.join(HEADERS)];
    compile(Path::new(MEMORY), &headers);
    for source in LINUX_SOURCES {
        compile(&tree.join(source), &headers);
    }
}
