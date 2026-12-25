fn main() {
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    if arch == "x86_64" && os == "none" {
        println!("cargo:rerun-if-changed={dir}/bios.ld");
        println!("cargo:rustc-link-arg-bin=hxboot-bios=-T{dir}/bios.ld");
        println!("cargo:rustc-link-arg-bin=hxboot-bios=--no-pie");
    }
    if arch == "riscv64" && os == "none" {
        println!("cargo:rerun-if-changed={dir}/riscv64.ld");
        println!("cargo:rustc-link-arg-bins=-T{dir}/riscv64.ld");
        println!("cargo:rustc-link-arg-bins=-pie");
        println!("cargo:rustc-link-arg-bins=--no-dynamic-linker");
        println!("cargo:rustc-link-arg-bins=-ztext");
        println!("cargo:rustc-link-arg-bins=-zmax-page-size=4096");
    }
}
