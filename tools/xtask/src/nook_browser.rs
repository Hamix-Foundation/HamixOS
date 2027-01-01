use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use crate::changed::Affected;
use crate::userland::{self, Program};
use crate::{Arch, cargo, foreign, host_step, root, run_step};

pub const FOLDER: &str = "browser";
pub const WORKSPACE: &str = "browser/Cargo.toml";
pub const STD_WORKSPACE: &str = "browser/processes/Cargo.toml";
pub const WORKSPACES: [&str; 2] = [WORKSPACE, STD_WORKSPACE];
pub const STD_PACKAGES: &[&str] = &["hxweb-processes", "hxweb-fetch", "hxweb-libtls"];
pub const PACKAGES: [&str; 1] = ["nook-browser"];
pub const SECURE_CHANNELS: &str = "libressl";
pub const SECURE_CHANNELS_VARIABLE: &str = "HXLIBRESSL";
const REPOSITORY: &str = "https://github.com/Hamix-Foundation/Nook-Browser";

pub const PROGRAMS: [Program; 1] = [Program {
    package: "nook-browser",
    bin: "nook-browser",
    path: "bin/nook-browser",
}];
pub const STD_PROGRAMS: [Program; 3] = [
    Program {
        package: "hxweb-processes",
        bin: "nook-browser-wayland",
        path: "usr/libexec/nook-browser-wayland",
    },
    Program {
        package: "hxweb-processes",
        bin: "hxweb-page",
        path: "usr/libexec/hxweb-page",
    },
    Program {
        package: "hxweb-fetch",
        bin: "hxweb-fetch",
        path: "usr/libexec/hxweb-fetch",
    },
];
pub const ASSET_SOURCES: [(&str, &str, &str); 3] = [
    ("browser/roots", ".pem", "etc/ssl"),
    ("browser/app/data", ".desktop", "usr/share/applications"),
    ("browser/app/data", ".svg", "usr/share/icons/hicolor/scalable/apps"),
];

const LINTED: [&str; 15] = [
    "hxweb-fuzz",
    "nook-browser-linux",
    "nook-browser-wayland",
    "nook-browser-core",
    "hxweb-tls",
    "hxweb-tls-library",
    "hxweb-brotli",
    "hxweb-ciphers",
    "hxweb-gl",
    "hxweb-scene",
    "hxweb-wire",
    "hxweb-net",
    "hxweb",
    "hxweb-js",
    "hxweb-jit",
];
const TESTED: [&str; 12] = [
    "nook-browser-wayland",
    "hxweb-jit",
    "hxweb-fuzz",
    "hxweb-tls-library",
    "hxweb-brotli",
    "hxweb-ciphers",
    "hxweb-gl",
    "hxweb-scene",
    "hxweb-wire",
    "hxweb-net",
    "hxweb",
    "hxweb-js",
];

pub fn is_here() -> bool {
    root().join(WORKSPACE).is_file()
}

pub fn require() -> Result<(), String> {
    match is_here() {
        true => Ok(()),
        false => Err("Nook Browser is not in browser/, get it with `cargo xtask nook-browser`".into()),
    }
}

pub fn fetch(address: Option<&str>) -> Result<(), String> {
    if is_here() {
        println!("browser: Nook Browser is already in browser/, the next build of the system takes it in");
        return Ok(());
    }
    let mut clone = Command::new("git");
    clone.current_dir(root()).arg("clone").arg("--");
    clone.arg(address.unwrap_or(REPOSITORY)).arg(FOLDER);
    run_step("Nook Browser", &mut clone)?;
    require()
}

fn in_workspace(command: &mut Command) -> &mut Command {
    command.args(["--manifest-path", WORKSPACE, "--target-dir", "target"])
}

pub fn cargo_user(subcommand: &str, arch: Arch) -> Command {
    let mut command = userland::cargo_user(subcommand, arch);
    in_workspace(&mut command);
    command
}

pub fn check_host(affected: &Affected) -> Result<(), String> {
    let mut clippy = cargo();
    in_workspace(clippy.arg("clippy"));
    let rest = ["--tests", "--", "-D", "warnings"];
    host_step("clippy (Nook Browser)", clippy, &affected.pick(&LINTED), &rest)?;
    let mut tests = cargo();
    in_workspace(tests.args(["test", "-q", "--release"]));
    host_step("tests of Nook Browser", tests, &affected.pick(&TESTED), &[])
}

pub fn check_target(arch: Arch, affected: &Affected) -> Result<(), String> {
    let rest = ["--", "-D", "warnings"];
    let name = format!("clippy Nook Browser ({})", arch.name());
    host_step(&name, cargo_user("clippy", arch), &affected.pick(&PACKAGES), &rest)?;
    let programs = affected.pick(STD_PACKAGES);
    if programs.is_empty() {
        return Ok(());
    }
    let libc = userland::c_abi_libc(arch, false);
    let mut clippy = userland::cargo_std("clippy", arch, &libc, STD_WORKSPACE)?;
    clippy.env(SECURE_CHANNELS_VARIABLE, foreign::library_dir(arch));
    let name = format!("clippy processes of Nook Browser ({})", arch.name());
    host_step(&name, clippy, &programs, &rest)
}

fn media_libraries_exist() -> bool {
    let names = [
        "libavformat",
        "libavcodec",
        "libswscale",
        "libswresample",
        "libva",
        "libpulse",
    ];
    let found = Command::new("pkg-config").arg("--exists").args(names).status();
    found.is_ok_and(|status| status.success())
}

fn build_helper(folder: &str, name: &str) -> Option<PathBuf> {
    let target = root().join("target").join(folder);
    let mut build = cargo();
    build
        .args(["build", "--release", "--manifest-path"])
        .arg(root().join(FOLDER).join(folder).join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", &target);
    run_step(name, &mut build).ok()?;
    Some(target.join("release").join(name))
}

const PROFILED_SOURCES: [&str; 6] = [
    "browser/engine/src",
    "browser/js/src",
    "browser/scene/src",
    "browser/wire/src",
    "browser/linux/src",
    "browser/wayland/src",
];

fn compile_browser(folder: &str, flags: Option<String>) -> Result<PathBuf, String> {
    let target = root().join("target").join(folder);
    let mut build = cargo();
    build
        .args([
            "build",
            "--release",
            "--manifest-path",
            WORKSPACE,
            "-p",
            "nook-browser-linux",
            "--bin",
            "nook-browser",
        ])
        .env("CARGO_TARGET_DIR", &target);
    if let Some(flags) = flags {
        let given = std::env::var("RUSTFLAGS").unwrap_or_default();
        build.env("RUSTFLAGS", format!("{given} {flags}").trim());
    }
    run_step("nook-browser-linux", &mut build)?;
    Ok(target.join("release").join("nook-browser"))
}

fn newest(folder: &Path) -> Option<SystemTime> {
    let entries = std::fs::read_dir(folder).ok()?;
    let ages = entries.flatten().filter_map(|entry| match entry.path() {
        path if path.is_dir() => newest(&path),
        path => path.metadata().and_then(|m| m.modified()).ok(),
    });
    ages.max()
}

fn is_current(profile: &Path) -> bool {
    let Ok(made) = profile.metadata().and_then(|m| m.modified()) else {
        return false;
    };
    PROFILED_SOURCES
        .iter()
        .all(|folder| newest(&root().join(folder)).is_none_or(|changed| changed <= made))
}

fn train_browser(profile: &Path) -> Result<(), String> {
    let samples = root().join("target/pgo/samples");
    if samples.exists() {
        std::fs::remove_dir_all(&samples).map_err(|e| format!("{}: {e}", samples.display()))?;
    }
    println!("browser: measuring a training page, so that the compiler knows the busy code");
    let flags = format!("-Cprofile-generate={}", samples.display());
    let program = compile_browser("pgo/measured", Some(flags))?;
    run_step("training", Command::new(program).arg("--train"))?;
    let mut merge = Command::new("llvm-profdata");
    merge.arg("merge").arg("-o").arg(profile).arg(&samples);
    run_step("llvm-profdata", &mut merge)
}

fn build_browser() -> Result<PathBuf, String> {
    let profile = root().join("target/pgo/browser.profdata");
    let has_tool = Command::new("llvm-profdata")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if has_tool
        && !is_current(&profile)
        && let Err(problem) = train_browser(&profile)
    {
        println!("browser: no profile, building without one ({problem})");
    }
    println!("browser: building the browser, after a change this takes a few minutes");
    if has_tool && profile.exists() {
        let flags = format!("-Cprofile-use={}", profile.display());
        return compile_browser("pgo/used", Some(flags));
    }
    println!("browser: without llvm-profdata (package llvm) the browser is about a quarter slower");
    compile_browser("", None)
}

pub fn open(pages: &[String]) -> Result<(), String> {
    require()?;
    let player = media_libraries_exist()
        .then(|| build_helper("media", "hxweb-media"))
        .flatten();
    if player.is_none() {
        println!("browser: sound and video are off (they need the FFmpeg, libva and PulseAudio libraries and clang)");
    }
    let painter = build_helper("gpu", "hxweb-gpu");
    if painter.is_none() {
        println!("browser: the GPU painter is off, WebGL is drawn on the processor");
    }
    let program = build_browser()?;
    println!("browser: opening the window");
    let mut command = Command::new(program);
    for (variable, path) in [("HXWEB_MEDIA", player), ("HXWEB_GPU", painter)] {
        if let Some(path) = path {
            command.env(variable, path);
        }
    }
    run_step("browser", command.args(pages))
}
