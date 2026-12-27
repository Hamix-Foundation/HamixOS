use std::path::PathBuf;
use std::process::Command;
use std::{env, fs};

const LIBRARIES: [&str; 5] = ["avformat", "avcodec", "swscale", "swresample", "avutil"];

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap_or_else(|e| panic!("{command:?}: {e}"));
    assert!(
        output.status.success(),
        "{command:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn system_flags() -> Vec<String> {
    let names = LIBRARIES.map(|l| format!("lib{l}"));
    let flags = run(Command::new("pkg-config")
        .args(["--cflags", "--libs"])
        .args(&names)
        .args(["libva", "libpulse"]));
    let (libraries, mut options): (Vec<_>, Vec<_>) = flags
        .split_whitespace()
        .map(str::to_string)
        .partition(|f| f.starts_with("-l") || f.starts_with("-L"));
    for flag in libraries {
        match flag.strip_prefix("-l") {
            Some(name) => println!("cargo:rustc-link-lib={name}"),
            None => println!("cargo:rustc-link-search={}", &flag[2..]),
        }
    }
    options.extend(["-DHX_VAAPI".into(), "-DHX_PULSE".into()]);
    options
}

fn port_flags(prefix: &str) -> Vec<String> {
    println!("cargo:rustc-link-search={prefix}/lib");
    LIBRARIES
        .iter()
        .for_each(|l| println!("cargo:rustc-link-lib=static={l}"));
    let flags = env::var("HXWEB_MEDIA_CFLAGS").unwrap_or_default();
    let own = flags.split_whitespace().map(str::to_string);
    own.chain([format!("-I{prefix}/include")]).collect()
}

fn main() {
    for name in ["HXWEB_MEDIA_PREFIX", "HXWEB_MEDIA_CFLAGS"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    println!("cargo:rerun-if-changed=src/film.c");
    let flags = match env::var("HXWEB_MEDIA_PREFIX") {
        Ok(prefix) => port_flags(&prefix),
        Err(_) => system_flags(),
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let (object, library) = (out.join("film.o"), out.join("libfilm.a"));
    run(Command::new("clang")
        .args([
            "-std=c11",
            "-O2",
            "-fPIC",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fstack-protector-strong",
            "-c",
        ])
        .args(&flags)
        .args(["src/film.c", "-o"])
        .arg(&object));
    let _ = fs::remove_file(&library);
    run(Command::new("llvm-ar").arg("rcs").args([&library, &object]));
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=film");
}
