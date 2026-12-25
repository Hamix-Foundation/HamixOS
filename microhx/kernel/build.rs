#[path = "config.rs"]
mod config;

use std::path::Path;

fn main() {
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let script = format!("{dir}/src/arch/{arch}/link.ld");
    println!("cargo:rerun-if-changed={script}");
    println!("cargo:rustc-link-arg-bins=-T{script}");
    for arg in [
        "-pie",
        "--no-dynamic-linker",
        "-znotext",
        "--pack-dyn-relocs=none",
        "-zrel",
    ] {
        println!("cargo:rustc-link-arg-bins={arg}");
    }
    println!("cargo:rustc-link-arg-bins=-zmax-page-size=4096");

    println!("cargo:rerun-if-changed={dir}/config.rs");
    println!("cargo:rerun-if-env-changed={}", config::ENV);
    let path = std::env::var(config::ENV).unwrap_or_else(|_| format!("{dir}/../config/default.cfg"));
    println!("cargo:rerun-if-changed={path}");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("kernel config {path}: {e}"));
    let cfg = config::Config::parse(&text).unwrap_or_else(|e| panic!("kernel config {path}: {e}"));
    let name = Path::new(&path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let generated = format!(
        "pub const NAME: &str = {name:?};\n\
         pub const SUMMARY: &str = {:?};\n\
         pub const DEBUG_SYSCALLS: bool = {};\n\
         pub const PRIORITIES: usize = {};\n\
         pub const ROOT_CNODE_BITS: usize = {};\n\
         pub const TRACE_BUFFER: usize = {};\n\
         pub const DOMAINS: usize = {};\n\
         pub const COVERAGE: bool = {};\n\
         pub const PANIC_SCREEN: bool = {};\n",
        cfg.describe(),
        cfg.debug_syscalls,
        cfg.priorities,
        cfg.root_cnode_bits,
        cfg.trace_buffer,
        cfg.domains,
        cfg.coverage,
        cfg.panic_screen
    );
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("config.rs");
    std::fs::write(&out, generated).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
}
