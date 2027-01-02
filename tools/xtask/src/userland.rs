use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::board::Board;
use crate::{Arch, cargo, linux, nook_browser, root, run_step, stdport};

pub struct Program {
    pub package: &'static str,
    pub bin: &'static str,
    pub path: &'static str,
}

pub const PROGRAMS: [Program; 45] = [
    Program {
        package: "hxdev",
        bin: "hxdev",
        path: "bin/hxdev",
    },
    Program {
        package: "hxdev",
        bin: "hxdev-probe",
        path: "bin/hxdev-probe",
    },
    Program {
        package: "hxblk",
        bin: "hxblk",
        path: "bin/hxblk",
    },
    Program {
        package: "hxslot",
        bin: "hxslot",
        path: "bin/hxslot",
    },
    Program {
        package: "hxsetup",
        bin: "hxsetup",
        path: "bin/hxsetup",
    },
    Program {
        package: "hxswap",
        bin: "hxswap",
        path: "bin/hxswap",
    },
    Program {
        package: "hxunlock",
        bin: "hxunlock",
        path: "bin/hxunlock",
    },
    Program {
        package: "hxfs",
        bin: "hxfs",
        path: "bin/hxfs",
    },
    Program {
        package: "hxacpi",
        bin: "hxacpi",
        path: "bin/hxacpi",
    },
    Program {
        package: "hxaudio",
        bin: "hxaudio",
        path: "bin/hxaudio",
    },
    Program {
        package: "hxnet",
        bin: "hxnet",
        path: "bin/hxnet",
    },
    Program {
        package: "hxwayland",
        bin: "hxwayland",
        path: "bin/hxwayland",
    },
    Program {
        package: "hxrt",
        bin: "hxrt-test",
        path: "bin/hxrt-test",
    },
    Program {
        package: "hxproto",
        bin: "hxproto-test",
        path: "bin/hxproto-test",
    },
    Program {
        package: "hxproto",
        bin: "hxproto-storm",
        path: "bin/hxproto-storm",
    },
    Program {
        package: "hxroot",
        bin: "hxroot",
        path: "hxroot",
    },
    Program {
        package: "hxroot",
        bin: "hxroot-test",
        path: "bin/hxroot-test",
    },
    Program {
        package: "hxmm",
        bin: "hxmm",
        path: "bin/hxmm",
    },
    Program {
        package: "hxmm",
        bin: "hxmm-test",
        path: "bin/hxmm-test",
    },
    Program {
        package: "hxproc",
        bin: "hxproc",
        path: "bin/hxproc",
    },
    Program {
        package: "hxproc",
        bin: "hxproc-test",
        path: "bin/hxproc-test",
    },
    Program {
        package: "hxvfs",
        bin: "hxvfs",
        path: "bin/hxvfs",
    },
    Program {
        package: "hxvfs",
        bin: "hxvfs-test",
        path: "bin/hxvfs-test",
    },
    Program {
        package: "hxinit",
        bin: "hxinit",
        path: "bin/hxinit",
    },
    Program {
        package: "hxcon",
        bin: "hxcon",
        path: "bin/hxcon",
    },
    Program {
        package: "hxinput",
        bin: "hxinput",
        path: "bin/hxinput",
    },
    Program {
        package: "hxinput",
        bin: "hxinput-probe",
        path: "bin/hxinput-probe",
    },
    Program {
        package: "hxgpu",
        bin: "hxgpu",
        path: "bin/hxgpu",
    },
    Program {
        package: "hxgpu",
        bin: "hxgpu-probe",
        path: "bin/hxgpu-probe",
    },
    Program {
        package: "hxlkpi",
        bin: "hxlkpi-test",
        path: "bin/hxlkpi-test",
    },
    Program {
        package: "hxdisplay",
        bin: "hxdisplay",
        path: "bin/hxdisplay",
    },
    Program {
        package: "hxdisplay",
        bin: "hxdisplay-test",
        path: "bin/hxdisplay-test",
    },
    Program {
        package: "nook",
        bin: "nook",
        path: "bin/nook",
    },
    Program {
        package: "nook",
        bin: "nook-welcome",
        path: "bin/nook-welcome",
    },
    Program {
        package: "nook-notepad",
        bin: "nook-notepad",
        path: "bin/nook-notepad",
    },
    Program {
        package: "nook-pictures",
        bin: "nook-pictures",
        path: "bin/nook-pictures",
    },
    Program {
        package: "nook-files",
        bin: "nook-files",
        path: "bin/nook-files",
    },
    Program {
        package: "nook-dm",
        bin: "nook-dm",
        path: "bin/nook-dm",
    },
    Program {
        package: "nook-dialog",
        bin: "nook-dialog",
        path: "bin/nook-dialog",
    },
    Program {
        package: "nook-settings",
        bin: "nook-settings",
        path: "bin/nook-settings",
    },
    Program {
        package: "nook-about",
        bin: "nook-about",
        path: "bin/nook-about",
    },
    Program {
        package: "nook-install",
        bin: "nook-install",
        path: "bin/nook-install",
    },
    Program {
        package: "nook-terminal",
        bin: "nook-terminal",
        path: "bin/nook-terminal",
    },
    Program {
        package: "hxusb",
        bin: "hxusb",
        path: "bin/hxusb",
    },
    Program {
        package: "hxtime",
        bin: "hxtime",
        path: "bin/hxtime",
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CLink {
    Program,
    PluginHost,
    SharedObject,
    Interpreter,
    Dynamic(&'static str),
}

pub struct CProgram {
    pub source: &'static str,
    pub bin: &'static str,
    pub path: &'static str,
    pub link: CLink,
}

pub const C_PROGRAMS: [CProgram; 10] = [
    CProgram {
        source: "userland/libc/loader/ld-hamix.c",
        bin: "ld-hamix",
        path: "lib/ld-hamix.so.1",
        link: CLink::Interpreter,
    },
    CProgram {
        source: "userland/libc/test/hxlibc-dynamic-library.c",
        bin: "libhxdynamic.so",
        path: "usr/lib/libhxdynamic.so",
        link: CLink::SharedObject,
    },
    CProgram {
        source: "userland/libc/test/hxlibc-dynamic-library.c",
        bin: "libhxlost.so",
        path: "usr/share/hxlibc-test/libhxlost.so",
        link: CLink::SharedObject,
    },
    CProgram {
        source: "userland/libc/test/hxlibc-dynamic.c",
        bin: "hxlibc-lost",
        path: "usr/lib/hxlibc-test/lost",
        link: CLink::Dynamic("libhxlost.so"),
    },
    CProgram {
        source: "userland/libc/test/hxlibc-dynamic.c",
        bin: "hxlibc-dynamic",
        path: "usr/lib/hxlibc-test/dynamic",
        link: CLink::Dynamic("libhxdynamic.so"),
    },
    CProgram {
        source: "userland/libc/test/hxlibc-test.c",
        bin: "hxlibc-test",
        path: "bin/hxlibc-test",
        link: CLink::PluginHost,
    },
    CProgram {
        source: "userland/libc/test/hxlibc-bench.c",
        bin: "hxlibc-bench",
        path: "bin/hxlibc-bench",
        link: CLink::Program,
    },
    CProgram {
        source: "userland/libc/test/hxlibc-plugin.c",
        bin: "plugin.so",
        path: "usr/lib/hxlibc-test/plugin.so",
        link: CLink::SharedObject,
    },
    CProgram {
        source: "userland/servers/wayland/test/client.c",
        bin: "hxwayland-test",
        path: "bin/hxwayland-test",
        link: CLink::Program,
    },
    CProgram {
        source: "userland/servers/wayland/test/storm.c",
        bin: "hxwayland-storm",
        path: "bin/hxwayland-storm",
        link: CLink::Program,
    },
];

const PROGRAM_LINK_FLAGS: [&str; 13] = [
    "-pie",
    "--dynamic-linker=/lib/ld-hamix.so.1",
    "-z",
    "text",
    "-z",
    "relro",
    "-z",
    "now",
    "-z",
    "separate-loadable-segments",
    "--hash-style=both",
    "--eh-frame-hdr",
    "--gc-sections",
];

const SHARED_LINK_FLAGS: [&str; 14] = [
    "-shared",
    "-z",
    "text",
    "-z",
    "relro",
    "-z",
    "now",
    "-z",
    "max-page-size=4096",
    "-z",
    "separate-loadable-segments",
    "--hash-style=both",
    "--gc-sections",
    "--as-needed",
];
const PLUGIN_HOST_FLAGS: [&str; 2] = ["--export-dynamic", "--hash-style=both"];

pub const STD_PROGRAMS: [Program; 10] = [
    Program {
        package: "hxstd-test",
        bin: "hxstd-test",
        path: "bin/hxstd-test",
    },
    Program {
        package: "hxsh",
        bin: "hxsh",
        path: "bin/hxsh",
    },
    Program {
        package: "hxutils",
        bin: "hxutils",
        path: "bin/hxutils",
    },
    Program {
        package: "hxauth",
        bin: "hxlogin",
        path: "bin/hxlogin",
    },
    Program {
        package: "hxauth",
        bin: "hxauth",
        path: "bin/hxauth",
    },
    Program {
        package: "hxauth",
        bin: "hxpw",
        path: "bin/hxpw",
    },
    Program {
        package: "hxauth",
        bin: "hxdiskkey",
        path: "bin/diskkey",
    },
    Program {
        package: "hxtop",
        bin: "hxtop",
        path: "bin/hxtop",
    },
    Program {
        package: "pantry",
        bin: "pantry",
        path: "bin/pantry",
    },
    Program {
        package: "hxinstall",
        bin: "hxinstall",
        path: "bin/hxinstall",
    },
];

pub const STD_WORKSPACE: &str = "userland/std/Cargo.toml";
const STD_TARGET_DIR: &str = "target/std";
const LIBC_PACKAGE: &str = "hxcrt";
const LIBC_ARCHIVE: &str = "libc.a";
pub const LIBC_HEADERS: &str = "userland/libc/include";
const C_FLAGS: [&str; 11] = [
    "-std=c17",
    "-O2",
    "-fno-omit-frame-pointer",
    "-g",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-fstack-protector-strong",
    "-nostdlibinc",
    "-ffunction-sections",
    "-fdata-sections",
];
pub const LINK_FLAGS: [&str; 17] = [
    "-static",
    "-pie",
    "--no-dynamic-linker",
    "-z",
    "text",
    "-z",
    "relro",
    "-z",
    "now",
    "--image-base=0x200000",
    "-z",
    "max-page-size=4096",
    "-z",
    "separate-loadable-segments",
    "--gc-sections",
    "-e",
    "_start",
];

pub fn processor_link_flags(arch: Arch) -> &'static [&'static str] {
    match arch {
        Arch::Aarch64 => &["--fix-cortex-a53-843419"],
        Arch::X86_64 | Arch::Riscv64 => &[],
    }
}

pub fn clang_target(arch: Arch) -> &'static [&'static str] {
    match arch {
        Arch::X86_64 => &["--target=x86_64-unknown-none-elf", "-mstack-protector-guard=global"],
        Arch::Aarch64 => &[
            "--target=aarch64-unknown-none-elf",
            "-march=armv8-a+simd",
            "-mfix-cortex-a53-835769",
            "-fno-builtin-logl",
        ],
        Arch::Riscv64 => &[
            "--target=riscv64-unknown-none-elf",
            "-march=rv64gc",
            "-mabi=lp64d",
            "-fno-builtin-logl",
        ],
    }
}

fn run_tool(cmd: &mut Command, what: &str) -> Result<(), String> {
    let status = cmd.status().map_err(|e| format!("{what}: {e}"))?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("{what} failed")),
    }
}

fn build_c(arch: Arch, program: &CProgram, dir: &Path, libc: &Path) -> Result<PathBuf, String> {
    let object = dir.join(format!("{}.o", program.bin));
    let out = dir.join(program.bin);
    let position = match program.link {
        CLink::SharedObject => "-fPIC",
        CLink::Program | CLink::PluginHost | CLink::Interpreter | CLink::Dynamic(_) => "-fPIE",
    };
    run_tool(
        Command::new("clang")
            .args(clang_target(arch))
            .args(C_FLAGS)
            .arg(position)
            .arg("-isystem")
            .arg(root().join(LIBC_HEADERS))
            .arg("-c")
            .arg(root().join(program.source))
            .arg("-o")
            .arg(&object),
        &format!("clang {}", program.source),
    )?;
    let mut link = Command::new("ld.lld");
    match program.link {
        CLink::SharedObject => link.args(SHARED_LINK_FLAGS).arg("-soname").arg(program.bin),
        CLink::PluginHost => link.args(LINK_FLAGS).args(PLUGIN_HOST_FLAGS),
        CLink::Program => link.args(LINK_FLAGS),
        CLink::Interpreter => link.args(LINK_FLAGS).args(PLUGIN_HOST_FLAGS),
        CLink::Dynamic(_) => link.args(PROGRAM_LINK_FLAGS),
    };
    link.args(processor_link_flags(arch)).arg("-o").arg(&out);
    let reserve = match program.link {
        CLink::Interpreter => Some(compile_start_file(arch, dir, "static-tls.c")?),
        _ => None,
    };
    if let Some(first) = reserve.as_ref().filter(|_| arch != Arch::X86_64) {
        link.arg(first);
    }
    link.arg(&object);
    match program.link {
        CLink::SharedObject => {}
        CLink::Program | CLink::PluginHost => {
            link.arg(libc);
        }
        CLink::Interpreter => {
            link.arg("--whole-archive").arg(libc).arg("--no-whole-archive");
            if let Some(last) = reserve.as_ref().filter(|_| arch == Arch::X86_64) {
                link.arg(last);
            }
        }
        CLink::Dynamic(library) => {
            link.arg(compile_start_file(arch, dir, "Scrt1.c")?);
            link.arg(dir.join(library));
            link.arg(libc_stub(arch, dir, libc)?);
        }
    }
    run_tool(&mut link, &format!("ld.lld {}", program.bin))?;
    Ok(out)
}

const LOADER_SOURCES: &str = "userland/libc/loader";

fn compile_start_file(arch: Arch, dir: &Path, source: &str) -> Result<PathBuf, String> {
    let object = dir.join(source).with_extension("o");
    run_tool(
        Command::new("clang")
            .args(clang_target(arch))
            .args(C_FLAGS)
            .arg("-fPIE")
            .arg("-isystem")
            .arg(root().join(LIBC_HEADERS))
            .arg("-c")
            .arg(root().join(LOADER_SOURCES).join(source))
            .arg("-o")
            .arg(&object),
        &format!("clang {source}"),
    )?;
    Ok(object)
}

fn stub_symbol(line: &str) -> Option<String> {
    let mut fields = line.split_whitespace().skip(2);
    let (size, kind, binding, visibility, section, name) = (
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
        fields.next()?,
    );
    if binding == "LOCAL" || visibility != "DEFAULT" || section == "UND" {
        return None;
    }
    match kind {
        "FUNC" => Some(format!(".text\n.globl {name}\n.type {name},%function\n{name}:\n")),
        "OBJECT" => Some(format!(
            ".bss\n.globl {name}\n.type {name},%object\n.size {name},{size}\n{name}:\n.zero {size}\n"
        )),
        _ => None,
    }
}

fn libc_stub(arch: Arch, dir: &Path, libc: &Path) -> Result<PathBuf, String> {
    let listed = Command::new("llvm-readelf")
        .args(["--syms", "--wide"])
        .arg(libc)
        .output()
        .map_err(|e| format!("llvm-readelf: {e}"))?;
    if !listed.status.success() {
        return Err("llvm-readelf libc.a failed".to_string());
    }
    let symbols: String = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(stub_symbol)
        .collect();
    let source = dir.join("libc-stub.s");
    let object = dir.join("libc-stub.o");
    let library = dir.join("libc.so");
    std::fs::write(&source, symbols).map_err(|e| format!("{}: {e}", source.display()))?;
    run_tool(
        Command::new("clang")
            .args(clang_target(arch))
            .arg("-c")
            .arg(&source)
            .arg("-o")
            .arg(&object),
        "clang libc-stub.s",
    )?;
    run_tool(
        Command::new("ld.lld")
            .args(["-shared", "-soname", "libc.so", "-o"])
            .arg(&library)
            .arg(&object),
        "ld.lld libc.so",
    )?;
    Ok(library)
}

const SHELL_LINKS: [&str; 1] = ["bin/sh"];
const LOGIN_LINKS: [&str; 3] = ["bin/login", "bin/getty", "bin/hxdm"];
const ACCOUNT_LINKS: [&str; 4] = ["bin/pw", "bin/who", "bin/last", "bin/lastlogin"];
const AUTH_LINKS: [&str; 4] = ["bin/su", "bin/passwd", "bin/doas", "bin/loginmode"];
const UTILS_SOURCE: &str = include_str!("../../../userland/utils/src/main.rs");

fn utility_links() -> &'static [&'static str] {
    static LINKS: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    LINKS.get_or_init(|| {
        let table = UTILS_SOURCE
            .split_once("const TOOLS")
            .and_then(|(_, rest)| rest.split_once("];"))
            .map_or("", |(table, _)| table);
        table
            .lines()
            .filter_map(|line| line.trim().strip_prefix("(\"")?.split_once('"'))
            .map(|(name, _)| &*Box::leak(format!("bin/{name}").into_boxed_str()))
            .collect()
    })
}

pub fn aliases(path: &str) -> &'static [&'static str] {
    match path {
        "bin/hxsh" => &SHELL_LINKS,
        "bin/hxutils" => utility_links(),
        "bin/hxlogin" => &LOGIN_LINKS,
        "bin/hxauth" => &AUTH_LINKS,
        "bin/hxpw" => &ACCOUNT_LINKS,
        _ => &[],
    }
}

pub const PROFILE_PATH: &str = "etc/profile";
pub const PROFILE: &str = include_str!("../../../userland/etc/profile");
pub const INIT_CONFIG_PATH: &str = "etc/hxinit.conf";
pub const PASSWD: &str = include_str!("../../../userland/etc/passwd");
pub const GROUP: &str = include_str!("../../../userland/etc/group");
pub const DOAS_CONFIG: &str = include_str!("../../../userland/etc/doas.conf");
pub const NETWORK_FILES: [(&str, &str); 3] = [
    ("etc/hosts", include_str!("../../../userland/etc/hosts")),
    ("etc/services", include_str!("../../../userland/etc/services")),
    ("etc/protocols", include_str!("../../../userland/etc/protocols")),
];
pub const MASTER_PASSWD: &str = include_str!("../../../userland/etc/master.passwd");
pub const HOMES: [(&str, u32, u32); 2] = [("home/user", 1000, 1000), ("home/live", 1001, 1001)];
const SETUID_PROGRAMS: [&str; 1] = ["bin/hxauth"];
const INSTALLER: &str = "bin/hxinstall";
const SETUID_MODE: u32 = 0o4755;
const INSTALLER_MODE: u32 = 0o4750;
const PROGRAM_MODE: u32 = 0o755;

pub fn mode_of(path: &str) -> u32 {
    match path {
        INSTALLER => INSTALLER_MODE,
        path if SETUID_PROGRAMS.contains(&path) => SETUID_MODE,
        _ => PROGRAM_MODE,
    }
}
pub const TEST_INIT_CONFIG: &str = include_str!("../../../userland/init/hxinit-test.conf");
pub const SYSTEM_INIT_CONFIG: &str = include_str!("../../../userland/init/hxinit.conf");
pub const LOGIN_INIT_CONFIG: &str = include_str!("../../../userland/init/login.conf");
pub const DESKTOP_INIT_CONFIG: &str = include_str!("../../../userland/init/desktop.conf");

pub const UTILS_TEST_PATH: &str = "usr/share/hxutils/test.sh";
pub const UTILS_TEST: &str = include_str!("../../../userland/utils/test/test.sh");
pub const NOOK_CONFIG_PATH: &str = "etc/nook.conf";
pub const NOOK_CONFIG: &str = include_str!("../../../userland/etc/nook.conf");
pub const NOOK_DIRECTORIES: [&str; 7] = [
    "usr",
    "usr/share",
    "usr/share/nook",
    "usr/share/nook/themes",
    "usr/share/nook/sounds",
    "usr/share/nook/wallpapers",
    "usr/share/nook/wallpapers/previews",
];
pub const NOOK_SOUNDS: [(&str, &[u8]); 1] = [(
    "usr/share/nook/sounds/startup.wav",
    include_bytes!("../../../userland/nook/sounds/startup.wav"),
)];
pub const THEME_FILES: [&str; 3] = ["nook.css", "theme.conf", "preview.svg"];
macro_rules! theme {
    ($name:literal) => {
        (
            $name,
            [
                include_str!(concat!("../../../userland/nook/themes/", $name, "/nook.css")),
                include_str!(concat!("../../../userland/nook/themes/", $name, "/theme.conf")),
                include_str!(concat!("../../../userland/nook/themes/", $name, "/preview.svg")),
            ],
        )
    };
}
pub const NOOK_THEMES: [(&str, [&str; 3]); 6] = [
    theme!("Nook"),
    theme!("Nook-Dark"),
    theme!("Nook-Walnut"),
    theme!("Nook-Walnut-Light"),
    theme!("Nook-Slate"),
    theme!("Nook-Paper"),
];
pub const ASSET_DIRECTORIES: [&str; 12] = [
    "usr/share/nook/themes/Nook-Slate/icons",
    "etc/ssl",
    "usr/share/hwdata",
    "usr/share/X11",
    "usr/share/X11/xkb",
    "usr/share/X11/xkb/keymap",
    "usr/share/applications",
    "usr/share/icons",
    "usr/share/icons/hicolor",
    "usr/share/icons/hicolor/scalable",
    "usr/share/icons/hicolor/scalable/apps",
    "usr/share/pixmaps",
];
const ASSET_SOURCES: [(&str, &str, &str); 21] = [
    (
        "userland/nook/themes/Nook-Slate/icons",
        ".svg",
        "usr/share/nook/themes/Nook-Slate/icons",
    ),
    (
        "userland/nook/wallpapers/previews",
        ".jpg",
        "usr/share/nook/wallpapers/previews",
    ),
    ("userland/nook/wallpapers", ".jpg", "usr/share/nook/wallpapers"),
    ("userland/nook/icons", ".svg", "usr/share/icons/hicolor/scalable/apps"),
    ("userland/nook/apps/notepad/data", ".desktop", "usr/share/applications"),
    (
        "userland/nook/apps/notepad/data",
        ".svg",
        "usr/share/icons/hicolor/scalable/apps",
    ),
    ("userland/nook/apps/pictures/data", ".desktop", "usr/share/applications"),
    (
        "userland/nook/apps/pictures/data",
        ".svg",
        "usr/share/icons/hicolor/scalable/apps",
    ),
    ("userland/nook/apps/files/data", ".desktop", "usr/share/applications"),
    (
        "userland/nook/apps/files/data",
        ".svg",
        "usr/share/icons/hicolor/scalable/apps",
    ),
    ("userland/nook/apps/settings/data", ".desktop", "usr/share/applications"),
    (
        "userland/nook/apps/settings/data",
        ".svg",
        "usr/share/icons/hicolor/scalable/apps",
    ),
    ("userland/nook/apps/about/data", ".desktop", "usr/share/applications"),
    (
        "userland/nook/apps/about/data",
        ".svg",
        "usr/share/icons/hicolor/scalable/apps",
    ),
    ("userland/nook/apps/install/data", ".desktop", "usr/share/applications"),
    (
        "userland/nook/apps/install/data",
        ".svg",
        "usr/share/icons/hicolor/scalable/apps",
    ),
    ("userland/servers/wayland/data", ".xkb", "usr/share/X11/xkb/keymap"),
    ("userland/drivers/names", "pci.ids", "usr/share/hwdata"),
    ("userland/servers/wayland/data", "COPYING", "usr/share/X11/xkb"),
    ("userland/nook/apps/terminal/data", ".desktop", "usr/share/applications"),
    (
        "userland/nook/apps/terminal/data",
        ".svg",
        "usr/share/icons/hicolor/scalable/apps",
    ),
];

pub fn desktop_assets() -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut assets = Vec::new();
    let of_browser = nook_browser::ASSET_SOURCES.iter().filter(|_| nook_browser::is_here());
    for (source, suffix, target) in ASSET_SOURCES.iter().chain(of_browser) {
        let dir = root().join(source);
        let listing = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut files: Vec<PathBuf> = listing
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.to_str().is_some_and(|s| s.ends_with(suffix)))
            .collect();
        files.sort();
        for file in files {
            let name = file.file_name().and_then(|n| n.to_str()).ok_or("bad asset name")?;
            let data = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            assets.push((format!("{target}/{name}"), data));
        }
    }
    Ok(assets)
}

pub const FONT_DIRECTORIES: [&str; 2] = ["usr/share/fonts", "usr/share/fonts/noto"];
pub const FONTS: [(&str, &[u8]); 4] = [
    (
        "usr/share/fonts/noto/NotoSans-Regular.ttf",
        include_bytes!("../../../userland/font/fonts/noto/NotoSans-Regular.ttf"),
    ),
    (
        "usr/share/fonts/noto/NotoSans-Bold.ttf",
        include_bytes!("../../../userland/font/fonts/noto/NotoSans-Bold.ttf"),
    ),
    (
        "usr/share/fonts/noto/NotoSansMono-Regular.ttf",
        include_bytes!("../../../userland/font/fonts/noto/NotoSansMono-Regular.ttf"),
    ),
    (
        "usr/share/fonts/noto/OFL.txt",
        include_bytes!("../../../userland/font/fonts/noto/OFL.txt"),
    ),
];
const FIRMWARE_DIR: &str = "firmware";
pub const SYSTEM_CMDLINE: &str = "splash=logo hxroot.quota=320 hxroot.vital=/svc/vfs,/svc/proc \
    hxroot.start=bin/hxdev@2!/svc/platform>/svc/dev/display>/svc/dev/input>/svc/dev/usb>/svc/dev/net\
    >/svc/dev/audio>/svc/dev/disk>/svc/dev/clock>/svc/dev/console,\
    bin/hxacpi@2!/svc/platform>/svc/battery>/svc/soft-off,\
    bin/hxgpu@2</svc/dev/display</svc/initrd>/svc/gpu>/svc/gpu-info,\
    bin/hxdisplay@2</svc/gpu</svc/input>/svc/display,\
    bin/hxcon@2!/cap/debug</svc/dev/console>/svc/console</svc/input</svc/gpu</svc/proc,\
    bin/hxinput@2</svc/dev/input>/svc/input>/svc/input-feed,\
    bin/hxusb@2</svc/dev/usb</svc/input-feed,\
    bin/hxtime@2</svc/dev/clock>/svc/time>/svc/clock,\
    bin/hxnet@2</svc/dev/net</svc/initrd>/svc/net,\
    bin/hxaudio@2</svc/dev/audio>/svc/audio,\
    bin/hxblk@2</svc/dev/disk>/svc/blk,\
    bin/hxfs@2</svc/blk</svc/time>/svc/fs,\
    bin/hxvfs@2:shm=128:tmp=32:overlay=64</svc/initrd</svc/time</svc/fs</svc/proc>/svc/vfs,\
    bin/hxswap@2</svc/blk>/svc/swap,\
    bin/hxsetup@2</svc/blk</svc/fs</svc/swap>/svc/setup,\
    bin/hxproc@4%*:quota=50%:init=bin/hxinit!/cap/asid>/svc/proc</svc/swap</svc/setup</svc/initrd</svc/vfs</svc/console</svc/power</svc/time</svc/clock</svc/display</svc/net</svc/audio</svc/battery</svc/gpu-info</svc/soft-off";

const INPUT_START: &str = "bin/hxinput@2</svc/dev/input>/svc/input>/svc/input-feed,";

pub fn system_test_cmdline() -> String {
    SYSTEM_CMDLINE.replace(
        INPUT_START,
        &format!("{INPUT_START}bin/hxdev-probe</svc/dev/disk</svc/dev/console,bin/hxinput-probe</svc/input</svc/input-feed</svc/display,bin/hxgpu-probe</svc/gpu</svc/console,"),
    )
}

pub const PACKAGES: [&str; 48] = [
    "hxunlock",
    "hxacpi",
    "hxdev",
    "hxslot",
    "hxsetup",
    "hxswap",
    "hxpager",
    "hxblk",
    "hxfs",
    "hxaudio",
    "hxip",
    "hxnet",
    "hxabi",
    "hxrt",
    "hxproto",
    "hxspawn",
    "hxroot",
    "hxmm",
    "hxproc",
    "hxvfs",
    "hxinit",
    "hxdriver",
    "hxinput",
    "hxhda",
    "hxhid",
    "hxusb",
    "hxgpu",
    "hxlkpi",
    "hxcon",
    "hxtime",
    "hxlibc",
    "hxcrt",
    "hxdraw",
    "hxdisplay",
    "hxkeymap",
    "hxtty",
    "nook-ui-framework",
    "nook",
    "nook-notepad",
    "nook-pictures",
    "nook-files",
    "nook-dialog",
    "nook-dm",
    "nook-settings",
    "nook-about",
    "nook-install",
    "nook-terminal",
    "hxwayland",
];

pub struct Suite {
    pub name: &'static str,
    pub cmdline: &'static str,
    pub devices: &'static [&'static str],
    pub pass: &'static [&'static str],
    pub fail: &'static [&'static str],
    pub stop: &'static str,
    pub drives_pci: bool,
}

impl Suite {
    pub fn with_devices(&self, extra: &[String]) -> Vec<String> {
        let own = self.devices.iter().flat_map(|device| ["-device", device]);
        own.map(String::from).chain(extra.iter().cloned()).collect()
    }
}

pub const SUITES: [Suite; 9] = [
    Suite {
        name: "hxrt",
        cmdline: "roottask=bin/hxrt-test",
        devices: &[],
        pass: &["HXRT-TEST: PASS"],
        fail: &["HXRT-TEST: FAIL"],
        stop: "hxrt-test: platform stop",
        drives_pci: false,
    },
    Suite {
        name: "hxproto",
        cmdline: "roottask=bin/hxproto-test",
        devices: &[],
        pass: &["HXPROTO-TEST: PASS"],
        fail: &["HXPROTO-TEST: FAIL"],
        stop: "hxproto-test: platform stop",
        drives_pci: false,
    },
    Suite {
        name: "hxroot",
        cmdline: "hxroot.idle=poweroff \
                  hxroot.start=bin/hxroot-test:exit:3,bin/hxroot-test:crash;bin/hxroot-test;\
                  bin/hxroot-test:client:4</svc/test,bin/hxroot-test:serve>/svc/test,\
                  bin/hxroot-test:serve>/svc/test;bin/hxroot-test:hoard!/svc/platform",
        devices: &[],
        pass: &[
            "hxroot-test: hoarder got 1024 pages, ",
            "hxroot: [7] bin/hxroot-test hoard exited with 0",
            "hxroot: [1] bin/hxroot-test exit 3 exited with 3",
            "hxroot: [2] bin/hxroot-test crash faulted: vm fault at 0x10,",
            "HXROOT-TEST: PASS",
            "hxroot: [3] bin/hxroot-test exited with 0",
            "hxroot: [6] bin/hxroot-test: refused: namespace Taken",
            "hxroot: [5] bin/hxroot-test serve exited with 0",
            "hxroot: [4] bin/hxroot-test client 4 exited with 0",
            "hxroot: initrd memory returned: ",
            "hxroot: all programs stopped, memory reclaimed",
        ],
        fail: &[
            "HXROOT-TEST: FAIL",
            "cannot start",
            "teardown failed",
            "not reclaimed",
            "not in the initrd",
            "revoke failed",
            "initrd is already released",
        ],
        stop: "hxroot: platform stop",
        drives_pci: false,
    },
    Suite {
        name: "hxroot-vital",
        cmdline: "hxroot.vital=/svc/test hxroot.start=bin/hxroot-test:crash>/svc/test",
        devices: &[],
        pass: &[
            "hxroot: [1] bin/hxroot-test crash faulted: vm fault at 0x10,",
            "hxroot: the system cannot work without bin/hxroot-test",
        ],
        fail: &["cannot start", "teardown failed", "platform control returned"],
        stop: "restarting the computer",
        drives_pci: false,
    },
    Suite {
        name: "hxmm",
        cmdline: "hxroot.idle=poweroff hxroot.quota=31 \
                  hxroot.start=bin/hxmm:limit=12:clients=3>/svc/mm,bin/hxmm-test:die</svc/mm,bin/hxmm-test</svc/mm",
        devices: &[],
        pass: &[
            "hxroot: [1] bin/hxmm limit=12 clients=3 exited with 0",
            "hxroot: [2] bin/hxmm-test die exited with 0",
            "HXMM-TEST: PASS",
            "hxroot: [3] bin/hxmm-test exited with 0",
            "hxroot: all programs stopped, memory reclaimed",
        ],
        fail: &[
            "HXMM-TEST: FAIL",
            "hxmm: bad arguments",
            "hxmm: cannot",
            "could not be revoked",
            "still in use",
            "cannot start",
            "teardown failed",
            "not reclaimed",
            "faulted:",
        ],
        stop: "hxroot: platform stop",
        drives_pci: false,
    },
    Suite {
        name: "hxproc",
        cmdline: "hxroot.idle=poweroff hxroot.quota=128 \
                  hxroot.start=bin/hxproc:spawns=17!/cap/asid>/svc/proc</svc/initrd,bin/hxproc-test</svc/proc",
        devices: &[],
        pass: &[
            "HXPROC-TEST: PASS",
            "hxroot: [2] bin/hxproc-test exited with 0",
            "hxroot: [1] bin/hxproc spawns=17 exited with 0",
            "hxroot: initrd kept for /svc/initrd",
            "hxroot: all programs stopped, memory reclaimed",
        ],
        fail: &[
            "HXPROC-TEST: FAIL",
            "hxproc: bad arguments",
            "hxproc: needs",
            "hxproc: cannot",
            "teardown failed",
            "still in use",
            "cannot start",
            "not reclaimed",
        ],
        stop: "hxroot: platform stop",
        drives_pci: false,
    },
    Suite {
        name: "hxvfs",
        cmdline: "hxroot.idle=poweroff hxroot.quota=64 \
                  hxroot.start=bin/hxvfs:handles=64:tmp=1:tmpfiles=64:sessions=6</svc/initrd>/svc/vfs,\
                  bin/hxvfs-test:die</svc/vfs,bin/hxvfs-test</svc/vfs",
        devices: &[],
        pass: &[
            "hxvfs-test die: 50 handles kept open",
            "HXVFS-TEST: PASS",
            "hxvfs: 6 sessions ended, all handles closed",
            "hxroot: [1] bin/hxvfs handles=64 tmp=1 tmpfiles=64 sessions=6 exited with 0",
            "hxroot: all programs stopped, memory reclaimed",
        ],
        fail: &[
            "HXVFS-TEST: FAIL",
            "hxvfs: bad arguments",
            "hxvfs: cannot",
            "still open",
            "cannot start",
            "teardown failed",
            "not reclaimed",
            "faulted:",
        ],
        stop: "hxroot: platform stop",
        drives_pci: false,
    },
    Suite {
        name: "hxinit",
        cmdline: "hxroot.idle=poweroff hxroot.quota=128 \
                  hxroot.start=bin/hxproc:spawns=15:init=bin/hxinit!/cap/asid>/svc/proc</svc/initrd",
        devices: &[],
        pass: &[
            "hxinit: exit exited with 0",
            "hxinit: orphan exited with 0",
            "hxinit: family exited with 0",
            "hxinit: check exited with 0",
            "hxinit: flaky exited with 3",
            "hxinit: flaky restarts too fast, giving up",
            "hxinit: flaky-setup exited with 4",
            "hxinit: orphan exited with 5",
            "hxinit: no processes left",
            "hxroot: [1] bin/hxproc spawns=15 init=bin/hxinit exited with 0",
            "hxroot: all programs stopped, memory reclaimed",
        ],
        fail: &[
            "hxinit: cannot",
            "hxinit: bad config",
            "hxinit: never",
            "hxproc: cannot",
            "faulted",
            "still in use",
            "teardown failed",
            "not reclaimed",
        ],
        stop: "hxroot: platform stop",
        drives_pci: false,
    },
    Suite {
        name: "hxlkpi",
        cmdline: "hxroot.vital=/svc/test hxroot.quota=64 \
                  hxroot.start=bin/hxdev!/svc/platform>/svc/dev/display,\
                  bin/hxlkpi-test</svc/dev/display</svc/initrd>/svc/test",
        devices: &["virtio-gpu-pci"],
        pass: &[
            "hxlkpi-check: display 0 is",
            "hxlkpi-check: drm_mm of Linux",
            "HXLKPI-TEST: PASS",
        ],
        fail: &["HXLKPI-TEST: FAIL", "warning at", "cannot start"],
        stop: "restarting the computer",
        drives_pci: true,
    },
];

pub const FAILURES: [&str; 2] = ["hxrt: panic", "faulted with no handler"];

pub fn target_name(arch: Arch) -> String {
    format!("{}-unknown-hamixos", arch.name())
}

pub fn target_spec(arch: Arch) -> PathBuf {
    root()
        .join("userland")
        .join("targets")
        .join(format!("{}.json", target_name(arch)))
}

pub fn cargo_user(subcommand: &str, arch: Arch) -> Command {
    let mut cmd = cargo();
    cmd.env("RUSTC_BOOTSTRAP", "1")
        .args([subcommand, "-Zjson-target-spec", "--target"])
        .arg(target_spec(arch))
        .args([
            "-Zbuild-std=core,alloc,compiler_builtins",
            "-Zbuild-std-features=compiler-builtins-mem",
        ]);
    cmd
}

pub const PACKAGED_PROGRAMS: [&str; 1] = ["clicker"];

fn build_programs(mut cmd: Command, programs: &[Program], release: bool) -> Result<(), String> {
    for p in programs {
        cmd.args(["-p", p.package]);
    }
    if release {
        cmd.arg("--release");
    }
    let status = cmd.status().map_err(|e| format!("cargo: {e}"))?;
    match status.success() {
        true => Ok(()),
        false => Err("building user space failed".into()),
    }
}

pub fn build(arch: Arch, board: Board, extra: &[&str], release: bool) -> Result<Vec<(String, PathBuf)>, String> {
    let mut cmd = cargo_user("build", arch);
    for package in PACKAGED_PROGRAMS {
        cmd.args(["-p", package]);
    }
    cmd.args(["-p", LIBC_PACKAGE]);
    let imported: &[&str] = if linux::is_here() { &[linux::FEATURE] } else { &[] };
    let features = [board.features(), extra, imported].concat();
    if !features.is_empty() {
        cmd.arg("--features").arg(features.join(","));
    }
    build_programs(cmd, &PROGRAMS, release)?;
    let has_browser = nook_browser::is_here();
    if has_browser {
        build_programs(
            nook_browser::cargo_user("build", arch),
            &nook_browser::PROGRAMS,
            release,
        )?;
    }
    let dir = output_dir(arch, release);
    let stripped = dir.join("initrd");
    std::fs::create_dir_all(&stripped).map_err(|e| format!("{}: {e}", stripped.display()))?;
    let libc = stdport::export_c_abi(&dir.join(LIBC_ARCHIVE), &c_abi_dir(arch, release))?;
    let std_dir = build_std(arch, release, &libc)?;
    let of_browser = nook_browser::PROGRAMS.iter().filter(|_| has_browser);
    let rust = PROGRAMS
        .iter()
        .chain(of_browser)
        .map(|p| strip_debug(&dir.join(p.bin), &stripped.join(p.bin)).map(|out| (p.path.to_string(), out)));
    let c = C_PROGRAMS.iter().map(|p| {
        build_c(arch, p, &dir, &libc)
            .and_then(|elf| strip_debug(&elf, &stripped.join(p.bin)).map(|out| (p.path.to_string(), out)))
    });
    let of_browser = nook_browser::STD_PROGRAMS.iter().filter(|_| has_browser);
    let with_std = STD_PROGRAMS
        .iter()
        .chain(of_browser)
        .map(|p| strip_debug(&std_dir.join(p.bin), &stripped.join(p.bin)).map(|out| (p.path.to_string(), out)));
    let ports = crate::ports::installed(arch).into_iter().map(Ok);
    let firmware = firmware().map(Ok);
    rust.chain(c).chain(with_std).chain(ports).chain(firmware).collect()
}

fn firmware() -> impl Iterator<Item = (String, PathBuf)> {
    let files = crate::ports::files_under(&root().join(FIRMWARE_DIR));
    files
        .into_iter()
        .map(|(name, path)| (format!("lib/firmware/{name}"), path))
}

pub fn output_dir(arch: Arch, release: bool) -> PathBuf {
    root()
        .join("target")
        .join(target_name(arch))
        .join(if release { "release" } else { "debug" })
}

fn c_abi_dir(arch: Arch, release: bool) -> PathBuf {
    output_dir(arch, release).join("hxlibc")
}

pub fn c_abi_libc(arch: Arch, release: bool) -> PathBuf {
    c_abi_dir(arch, release).join(LIBC_ARCHIVE)
}

pub fn check_std_packages(root: &Path, workspace: &str) -> Result<(), String> {
    let mut resolve = cargo();
    resolve.args(["metadata", "--offline", "--format-version", "1", "--manifest-path"]);
    resolve.arg(root.join(workspace)).stdout(Stdio::null());
    run_step(&format!("packages of {workspace}"), &mut resolve)?;
    let lock = root.join(workspace).with_file_name("Cargo.lock");
    let lock = std::fs::read_to_string(&lock).map_err(|e| format!("{}: {e}", lock.display()))?;
    let foreign = lock.split("[[package]]").filter(|p| p.contains("source = "));
    let names: Vec<&str> = foreign.filter_map(|p| p.split('"').nth(1)).collect();
    match names.is_empty() {
        true => Ok(()),
        false => Err(format!("programs of the system depend on {}", names.join(", "))),
    }
}

pub fn cargo_std(subcommand: &str, arch: Arch, libc: &Path, workspace: &str) -> Result<Command, String> {
    let mut cmd = cargo_with_std(subcommand, arch, libc)?;
    cmd.args(["--manifest-path", workspace, "--target-dir", STD_TARGET_DIR]);
    Ok(cmd)
}

pub fn cargo_with_std(subcommand: &str, arch: Arch, libc: &Path) -> Result<Command, String> {
    let library = stdport::prepare()?;
    let vendor = library.join("vendor");
    let mut cmd = cargo();
    cmd.env("RUSTC_BOOTSTRAP", "1")
        .env("__CARGO_TESTS_ONLY_SRC_ROOT", &library)
        .args(["--config", "source.crates-io.replace-with=\"rust-src\""])
        .arg("--config")
        .arg(format!("source.rust-src.directory={:?}", vendor.display().to_string()))
        .arg("--offline")
        .env("HXLIBC", libc)
        .args([subcommand, "-Zjson-target-spec", "--target"])
        .arg(target_spec(arch))
        .arg("-Zbuild-std=std,panic_abort");
    Ok(cmd)
}

fn build_std(arch: Arch, release: bool, libc: &Path) -> Result<PathBuf, String> {
    build_programs(cargo_std("build", arch, libc, STD_WORKSPACE)?, &STD_PROGRAMS, release)?;
    if nook_browser::is_here() {
        let secure_channels = crate::foreign::libraries(arch, nook_browser::SECURE_CHANNELS, libc)?;
        let mut command = cargo_std("build", arch, libc, nook_browser::STD_WORKSPACE)?;
        command.env(nook_browser::SECURE_CHANNELS_VARIABLE, secure_channels);
        build_programs(command, &nook_browser::STD_PROGRAMS, release)?;
    }
    Ok(root()
        .join(STD_TARGET_DIR)
        .join(target_name(arch))
        .join(if release { "release" } else { "debug" }))
}

pub fn strip_debug(elf: &Path, out: &Path) -> Result<PathBuf, String> {
    let status = Command::new("llvm-objcopy")
        .arg("--strip-debug")
        .arg(elf)
        .arg(out)
        .status()
        .map_err(|e| format!("llvm-objcopy: {e}"))?;
    match status.success() {
        true => Ok(out.to_path_buf()),
        false => Err(format!("llvm-objcopy --strip-debug {} failed", elf.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_asset_has_its_directory_in_the_image() {
        for (_, _, target) in ASSET_SOURCES.iter().chain(&nook_browser::ASSET_SOURCES) {
            let mut known = ASSET_DIRECTORIES.iter().chain(&NOOK_DIRECTORIES);
            assert!(known.any(|dir| dir == target), "{target}");
        }
    }
}
