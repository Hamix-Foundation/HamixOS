use std::path::Path;
use std::process::ExitCode;

const LIBC: &str = "HXLIBC";
const SYSTEM: &str = "hamixos";

fn main() -> ExitCode {
    println!("cargo::rerun-if-env-changed={LIBC}");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os != SYSTEM) {
        return ExitCode::SUCCESS;
    }
    let Some(libc) = std::env::var_os(LIBC) else {
        eprintln!("{LIBC} must name the C-ABI libc.a built by cargo xtask");
        return ExitCode::FAILURE;
    };
    let libc = Path::new(&libc);
    let Some(dir) = libc.parent() else {
        eprintln!("{LIBC}={} has no directory", libc.display());
        return ExitCode::FAILURE;
    };
    println!("cargo::rerun-if-changed={}", libc.display());
    println!("cargo::rustc-link-search=native={}", dir.display());
    println!("cargo::rustc-link-lib=static:-bundle=c");
    ExitCode::SUCCESS
}
