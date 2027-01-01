use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::rustport::{self, CargoProgram};
use crate::{Arch, ports, root, userland};

pub struct Archive {
    pub tree: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub top: &'static str,
    pub members: &'static [&'static str],
    pub excluded: &'static [&'static str],
}

pub enum System {
    CMake {
        source: &'static str,
        options: &'static [&'static str],
        runtimes: bool,
        components: &'static [&'static str],
    },
    Meson {
        options: &'static [&'static str],
        exported: &'static [Export],
    },
    Configure {
        options: &'static [&'static str],
    },
    Program {
        sources: &'static [&'static str],
        shaders: &'static [(&'static str, &'static str)],
        protocols: &'static [(&'static str, &'static str)],
        links: &'static [&'static str],
        libraries: &'static [&'static str],
        install: &'static str,
        extras: &'static [(&'static str, &'static str)],
    },
    Cargo(CargoProgram),
    Helper {
        manifest: &'static str,
        binary: &'static str,
        install: &'static str,
    },
}

pub struct Export {
    pub target: &'static str,
    pub list: &'static str,
}

pub struct Foreign {
    pub name: &'static str,
    pub license: &'static str,
    pub archive: Option<&'static Archive>,
    pub depends: &'static [&'static str],
    pub system: System,
}

const LLVM_PROJECT: Archive = Archive {
    tree: "llvm-project",
    url: "https://github.com/llvm/llvm-project/releases/download/llvmorg-23.1.7/llvm-project-23.1.7.src.tar.xz",
    sha256: "dad1251bcc0b96000c6dc68097b571b7de9794cb77c30c0adbd35d297de6923c",
    top: "llvm-project-23.1.7.src",
    members: &[
        "llvm",
        "cmake",
        "runtimes",
        "libcxx",
        "libcxxabi",
        "libunwind",
        "third-party",
        "libc/shared",
        "libc/src/__support",
        "libc/hdr",
        "libc/include/llvm-libc-macros",
        "libc/include/llvm-libc-types",
    ],
    excluded: &["*/test", "*/unittests", "*/docs"],
};

const MESA: Archive = Archive {
    tree: "mesa",
    url: "https://archive.mesa3d.org/mesa-26.3.2.tar.xz",
    sha256: "a517285df253e605b5f5cb3ed600c2b2d44540e32ce46aa118d244bec89b103d",
    top: "mesa-26.3.2",
    members: &[],
    excluded: &[],
};

const SDL2: Archive = Archive {
    tree: "sdl2",
    url: "https://github.com/libsdl-org/SDL/releases/download/release-2.32.10/SDL2-2.32.10.tar.gz",
    sha256: "5f5993c530f084535c65a6879e9b26ad441169b3e25d789d83287040a9ca5165",
    top: "SDL2-2.32.10",
    members: &[],
    excluded: &[],
};

const FFMPEG: Archive = Archive {
    tree: "ffmpeg",
    url: "https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz",
    sha256: "1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433",
    top: "ffmpeg-9.1",
    members: &[],
    excluded: &["*/tests/ref"],
};

const LIBRESSL: Archive = Archive {
    tree: "libressl",
    url: "https://ftp.openbsd.org/pub/OpenBSD/LibreSSL/libressl-4.4.1.tar.gz",
    sha256: "290cdf1b53c086255dc302f118b98602a444e9ae6d11e9bfdd8c9b1b60aa3a22",
    top: "libressl-4.4.1",
    members: &[],
    excluded: &[],
};

const LIBRESSL_OPTIONS: &[&str] = &[
    "BUILD_SHARED_LIBS=OFF",
    "LIBRESSL_APPS=OFF",
    "LIBRESSL_TESTS=OFF",
    "ENABLE_ASM=ON",
    "OPENSSLDIR=/etc/ssl",
];

const FFMPEG_OPTIONS: &[&str] = &[
    "--disable-everything",
    "--disable-autodetect",
    "--disable-programs",
    "--disable-doc",
    "--disable-debug",
    "--disable-network",
    "--disable-avdevice",
    "--disable-avfilter",
    "--disable-symver",
    "--disable-runtime-cpudetect",
    "--enable-pic",
    "--enable-static",
    "--enable-pthreads",
    "--enable-swscale",
    "--enable-swresample",
    "--enable-demuxer=mov,matroska,ogg,mp3,wav,flac,aac",
    "--enable-decoder=h264,vp8,vp9,aac,mp3,mp3float,opus,vorbis,flac,pcm_s16le,pcm_u8,pcm_s24le,pcm_f32le",
    "--enable-parser=h264,vp8,vp9,aac,mpegaudio,opus,vorbis,flac",
    "--enable-bsf=vp9_superframe_split,h264_mp4toannexb,aac_adtstoasc",
];

const SDL2_OPTIONS: &[&str] = &[
    "SDL_SHARED=OFF",
    "SDL_STATIC=ON",
    "SDL_TEST=OFF",
    "SDL_STATIC_PIC=ON",
    "SDL_WAYLAND=ON",
    "SDL_WAYLAND_SHARED=OFF",
    "SDL_WAYLAND_LIBDECOR=OFF",
    "SDL_X11=OFF",
    "SDL_KMSDRM=OFF",
    "SDL_OPENGL=OFF",
    "SDL_OPENGLES=OFF",
    "SDL_VULKAN=OFF",
    "SDL_OSS=ON",
    "SDL_ALSA=OFF",
    "SDL_PULSEAUDIO=OFF",
    "SDL_PIPEWIRE=OFF",
    "SDL_JACK=OFF",
    "SDL_SNDIO=OFF",
    "SDL_LIBSAMPLERATE=OFF",
    "SDL_DBUS=OFF",
    "SDL_IBUS=OFF",
    "SDL_LIBUDEV=OFF",
    "SDL_HIDAPI=OFF",
    "SDL_JOYSTICK=OFF",
    "SDL_HAPTIC=OFF",
    "SDL_SENSOR=OFF",
    "SDL_LOADSO=OFF",
    "SDL_RPATH=OFF",
];

const MESA_OPTIONS: &[&str] = &[
    "force_fallback_for=llvm",
    "platforms=wayland",
    "gallium-drivers=",
    "vulkan-drivers=swrast",
    "vulkan-layers=",
    "glx=disabled",
    "egl=disabled",
    "gbm=disabled",
    "opengl=false",
    "gles1=disabled",
    "gles2=disabled",
    "llvm=enabled",
    "shared-llvm=disabled",
    "draw-use-llvm=true",
    "cpp_rtti=false",
    "valgrind=disabled",
    "libunwind=disabled",
    "lmsensors=disabled",
    "zstd=disabled",
    "zlib=disabled",
    "expat=disabled",
    "xmlconfig=disabled",
    "shader-cache=disabled",
    "spirv-tools=disabled",
    "display-info=disabled",
    "perfetto=false",
    "teflon=false",
    "tools=",
    "video-codecs=",
    "build-tests=false",
    "html-docs=disabled",
];

const LAVAPIPE: Export = Export {
    target: "src/gallium/targets/lavapipe/libvulkan_lvp.so",
    list: "lavapipe.rsp",
};

const LIBRARY_PC: &str = "prefix={sysroot}
includedir=${prefix}/include
libdir=${prefix}/lib

Name: {name}
Description: {name} for HamixOS
Version: {version}
Libs: -L${libdir} {libs}
Cflags: -I${includedir}
";

const DESCRIBED_LIBRARIES: [(&str, &str, &str); 4] = [
    ("wayland-client", "1.23.1", "-lwayland-client"),
    ("wayland-cursor", "1.23.1", "-lwayland-client"),
    ("wayland-egl", "18.1.0", "-lwayland-client"),
    ("xkbcommon", "1.7.0", "-lxkbcommon"),
];

const WAYLAND_PROTOCOLS_PC: &str = "pkgdatadir={protocols}

Name: Wayland Protocols
Description: Wayland protocol files
Version: 1.50
";

const RUNTIME_OPTIONS: &[&str] = &[
    "LLVM_ENABLE_RUNTIMES=libunwind;libcxxabi;libcxx",
    "CMAKE_TRY_COMPILE_TARGET_TYPE=STATIC_LIBRARY",
    "LIBUNWIND_ENABLE_SHARED=OFF",
    "LIBCXXABI_ENABLE_SHARED=OFF",
    "LIBCXX_ENABLE_SHARED=OFF",
    "LIBCXXABI_USE_LLVM_UNWINDER=ON",
    "LIBCXXABI_ENABLE_STATIC_UNWINDER=ON",
    "LIBCXXABI_STATICALLY_LINK_UNWINDER_IN_STATIC_LIBRARY=ON",
    "LIBCXX_ENABLE_STATIC_ABI_LIBRARY=ON",
    "LIBCXX_STATICALLY_LINK_ABI_IN_STATIC_LIBRARY=ON",
    "LIBCXX_HAS_PTHREAD_API=ON",
    "LIBCXXABI_HAS_PTHREAD_API=ON",
    "LIBCXX_ENABLE_TIME_ZONE_DATABASE=OFF",
    "LIBCXX_HARDENING_MODE=fast",
    "LIBCXX_USE_COMPILER_RT=OFF",
    "LIBCXXABI_USE_COMPILER_RT=OFF",
    "LIBUNWIND_USE_COMPILER_RT=OFF",
    "C_SUPPORTS_COMMENT_LIB_PRAGMA=OFF",
    "CXX_SUPPORTS_COMMENT_LIB_PRAGMA=OFF",
    "LLVM_INCLUDE_TESTS=OFF",
    "LLVM_INCLUDE_DOCS=OFF",
    "LIBCXX_INCLUDE_TESTS=OFF",
    "LIBCXX_INCLUDE_BENCHMARKS=OFF",
    "LIBCXX_INCLUDE_DOCS=OFF",
    "LIBCXXABI_INCLUDE_TESTS=OFF",
    "LIBUNWIND_INCLUDE_TESTS=OFF",
    "LIBUNWIND_INCLUDE_DOCS=OFF",
];

const LLVM_OPTIONS: &[&str] = &[
    "LLVM_TABLEGEN=/usr/bin/llvm-tblgen",
    "LLVM_NATIVE_TOOL_DIR=/usr/bin",
    "LLVM_BUILD_TOOLS=OFF",
    "LLVM_BUILD_UTILS=OFF",
    "LLVM_INCLUDE_UTILS=OFF",
    "LLVM_INCLUDE_TESTS=OFF",
    "LLVM_INCLUDE_BENCHMARKS=OFF",
    "LLVM_INCLUDE_EXAMPLES=OFF",
    "LLVM_INCLUDE_DOCS=OFF",
    "LLVM_ENABLE_RTTI=OFF",
    "LLVM_ENABLE_EH=OFF",
    "LLVM_ENABLE_THREADS=ON",
    "LLVM_ENABLE_PIC=ON",
    "LLVM_ENABLE_ZLIB=OFF",
    "LLVM_ENABLE_ZSTD=OFF",
    "LLVM_ENABLE_LIBXML2=OFF",
    "LLVM_ENABLE_TERMINFO=OFF",
    "LLVM_ENABLE_LIBEDIT=OFF",
    "LLVM_ENABLE_LIBPFM=OFF",
    "LLVM_ENABLE_FFI=OFF",
    "LLVM_ENABLE_CURL=OFF",
    "LLVM_ENABLE_HTTPLIB=OFF",
    "LLVM_ENABLE_BINDINGS=OFF",
    "LLVM_BUILD_LLVM_DYLIB=OFF",
    "LLVM_ENABLE_ASSERTIONS=OFF",
    "LLVM_USE_LINKER=lld",
    "LLVM_PARALLEL_LINK_JOBS=1",
];

const MESA_LLVM_COMPONENTS: &[&str] = &[
    "LLVMPasses",
    "LLVMMCJIT",
    "LLVMOrcJIT",
    "LLVMInterpreter",
    "LLVMExecutionEngine",
    "LLVMMCDisassembler",
    "LLVMBitWriter",
    "LLVMCoroutines",
    "LLVMipo",
    "LLVMInstCombine",
    "LLVMScalarOpts",
    "LLVMTransformUtils",
    "LLVMCore",
    "LLVMNativeCodeGen",
];
const INSTALLED_STAMP: &str = ".hamixos-installed";
const LLVM_EXPORTS: &str = "lib/cmake/llvm/LLVMExports.cmake";
const LLVM_SUPPORT_TARGETS: [&str; 2] = ["install-llvm-headers", "install-cmake-exports"];

pub const FOREIGN: &[Foreign] = &[
    Foreign {
        name: "llvm-runtimes",
        license: "Apache-2.0 WITH LLVM-exception",
        archive: Some(&LLVM_PROJECT),
        depends: &[],
        system: System::CMake {
            source: "runtimes",
            options: RUNTIME_OPTIONS,
            runtimes: true,
            components: &[],
        },
    },
    Foreign {
        name: "llvm",
        license: "Apache-2.0 WITH LLVM-exception",
        archive: Some(&LLVM_PROJECT),
        depends: &["llvm-runtimes"],
        system: System::CMake {
            source: "llvm",
            options: LLVM_OPTIONS,
            runtimes: false,
            components: MESA_LLVM_COMPONENTS,
        },
    },
    Foreign {
        name: "mesa",
        license: "MIT",
        archive: Some(&MESA),
        depends: &["llvm", "wayland", "wayland-protocols"],
        system: System::Meson {
            options: MESA_OPTIONS,
            exported: &[LAVAPIPE],
        },
    },
    Foreign {
        name: "sdl2",
        license: "Zlib",
        archive: Some(&SDL2),
        depends: &["wayland", "wayland-protocols", "libxkbcommon"],
        system: System::CMake {
            source: ".",
            options: SDL2_OPTIONS,
            runtimes: false,
            components: &[],
        },
    },
    Foreign {
        name: "ffmpeg",
        license: "LGPL-2.1-or-later",
        archive: Some(&FFMPEG),
        depends: &[],
        system: System::Configure {
            options: FFMPEG_OPTIONS,
        },
    },
    Foreign {
        name: "cxx-test",
        license: "GPL-3.0-or-later",
        archive: None,
        depends: &["llvm-runtimes"],
        system: System::Program {
            sources: &["cxx-test.cpp"],
            shaders: &[],
            protocols: &[],
            links: &[],
            libraries: &[],
            install: "usr/local/bin/cxx-test",
            extras: &[],
        },
    },
    Foreign {
        name: "hello-vulkan",
        license: "GPL-3.0-or-later",
        archive: None,
        depends: &["mesa"],
        system: System::Program {
            sources: &["hello-vulkan.c"],
            shaders: &[("triangle.vert", "triangle_vert"), ("triangle.frag", "triangle_frag")],
            protocols: &[("stable/xdg-shell/xdg-shell.xml", "xdg-shell")],
            links: &["lavapipe.rsp"],
            libraries: &["-lwayland-client"],
            install: "usr/local/bin/hello-vulkan",
            extras: &[
                (
                    "hello-vulkan.desktop",
                    "usr/local/share/applications/hello-vulkan.desktop",
                ),
                (
                    "hello-vulkan.svg",
                    "usr/local/share/icons/hicolor/scalable/apps/hello-vulkan.svg",
                ),
            ],
        },
    },
    Foreign {
        name: "libressl",
        license: "ISC AND OpenSSL",
        archive: Some(&LIBRESSL),
        depends: &[],
        system: System::CMake {
            source: ".",
            options: LIBRESSL_OPTIONS,
            runtimes: false,
            components: &[],
        },
    },
    Foreign {
        name: "hxweb-media",
        license: "GPL-3.0-or-later",
        archive: None,
        depends: &["ffmpeg"],
        system: System::Helper {
            manifest: "browser/media/Cargo.toml",
            binary: "hxweb-media",
            install: "usr/libexec/hxweb-media",
        },
    },
    Foreign {
        name: "doom-rust-edition",
        license: "GPL-2.0-or-later",
        archive: None,
        depends: &["sdl2", "mesa"],
        system: System::Cargo(CargoProgram {
            source: "doom_rust_edition",
            copied: &["src", "assets", "Cargo.toml", "Cargo.lock"],
            binary: "doom_rust_edition",
            crates: &["sdl2-0.37.0", "wgpu-hal-0.21.1", "libloading-0.8.9", "libloading-0.7.4"],
            links: &["-lwayland-client", "-lxkbcommon", "@lavapipe.rsp", "-lc"],
            install: "usr/local/bin/doom-rust-edition",
            extras: &[
                (
                    "doom-rust-edition.desktop",
                    "usr/local/share/applications/doom-rust-edition.desktop",
                ),
                (
                    "doom-rust-edition.svg",
                    "usr/local/share/icons/hicolor/scalable/apps/doom-rust-edition.svg",
                ),
            ],
            data: &DOOM_DATA,
        }),
    },
];

const DOOM_DATA: [(&str, &str); 1] = [("doom1.wad", "usr/local/share/doom-rust-edition/doom1.wad")];

const SYSTEM_NAME: &str = "HamixOS";
const PLATFORM_MODULE: &str = "set(UNIX 1)
include(Platform/UnixPaths)
set(CMAKE_SHARED_LIBRARY_C_FLAGS \"-fPIC\")
set(CMAKE_SHARED_LIBRARY_CXX_FLAGS \"-fPIC\")
set(CMAKE_SHARED_LIBRARY_CREATE_C_FLAGS \"-shared\")
set(CMAKE_SHARED_LIBRARY_CREATE_CXX_FLAGS \"-shared\")
set(CMAKE_SHARED_LIBRARY_SONAME_C_FLAG \"-Wl,-soname,\")
set(CMAKE_SHARED_LIBRARY_SONAME_CXX_FLAG \"-Wl,-soname,\")
set(CMAKE_DL_LIBS \"\")
";
const PLATFORM_DEFINES: [&str; 2] = ["-D__unix__", "-D__hamixos__"];
const COMMON_FLAGS: [&str; 4] = ["-fPIC", "-nostdlibinc", "-ffunction-sections", "-fdata-sections"];
const EMPTY_LIBRARIES: [&str; 4] = ["libm.a", "libpthread.a", "libdl.a", "librt.a"];

pub fn ports_dir() -> PathBuf {
    root().join("target").join("ports")
}

pub fn sysroot(arch: Arch) -> PathBuf {
    ports_dir().join(arch.name()).join("sysroot")
}

fn toolchain_dir(arch: Arch) -> PathBuf {
    ports_dir().join(arch.name()).join("toolchain")
}

pub fn build_dir(arch: Arch, name: &str) -> PathBuf {
    ports_dir().join(arch.name()).join("build").join(name)
}

pub fn tree(archive: &Archive) -> PathBuf {
    ports_dir().join("src").join(archive.tree)
}

pub fn display(path: &Path) -> String {
    path.display().to_string()
}

pub fn run(cmd: &mut Command, what: &str) -> Result<(), String> {
    let status = cmd.status().map_err(|e| format!("{what}: {e}"))?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("{what} failed")),
    }
}

pub fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let unchanged = std::fs::read_to_string(path).is_ok_and(|old| old == text);
    match unchanged {
        true => Ok(()),
        false => std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display())),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn download(archive: &Archive) -> Result<PathBuf, String> {
    let file_name = archive.url.rsplit('/').next().unwrap_or(archive.tree);
    let file = ports_dir().join("dl").join(file_name);
    if !file.exists() {
        std::fs::create_dir_all(ports_dir().join("dl")).map_err(|e| e.to_string())?;
        let partial = file.with_extension("part");
        run(
            Command::new("curl")
                .args(["-sSfL", "-o"])
                .arg(&partial)
                .arg(archive.url),
            &format!("curl {}", archive.url),
        )?;
        std::fs::rename(&partial, &file).map_err(|e| e.to_string())?;
    }
    let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let found = hex(&hxsign::sha256(&bytes));
    match found == archive.sha256 {
        true => Ok(file),
        false => Err(format!(
            "{}: expected sha256 {}, found {found}",
            file.display(),
            archive.sha256
        )),
    }
}

fn marker(archive: &Archive) -> PathBuf {
    tree(archive).join(".hamixos-unpacked")
}

pub fn is_unpacked(archive: &Archive) -> bool {
    std::fs::read_to_string(marker(archive)).is_ok_and(|sha256| sha256 == archive.sha256)
}

pub fn unpack(archive: &Archive) -> Result<PathBuf, String> {
    let dir = tree(archive);
    let marker = marker(archive);
    if marker.exists() {
        return Ok(dir);
    }
    let file = download(archive)?;
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut tar = Command::new("tar");
    tar.arg("-xf")
        .arg(&file)
        .arg("-C")
        .arg(&dir)
        .arg("--strip-components=1")
        .args(archive.excluded.iter().map(|e| format!("--exclude={e}")));
    tar.args(archive.members.iter().map(|m| format!("{}/{m}", archive.top)));
    run(&mut tar, &format!("tar {}", file.display()))?;
    apply_patches(archive, &dir)?;
    std::fs::write(&marker, archive.sha256).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn apply_patches(archive: &Archive, dir: &Path) -> Result<(), String> {
    let Ok(listing) = std::fs::read_dir(root().join("ports").join(archive.tree)) else {
        return Ok(());
    };
    let mut patches: Vec<PathBuf> = listing
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "patch"))
        .collect();
    patches.sort();
    for patch in patches {
        run(
            Command::new("git")
                .current_dir(dir)
                .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap_or(dir))
                .args(["apply", "-p1"])
                .arg(&patch),
            &format!("git apply {}", patch.display()),
        )?;
    }
    Ok(())
}

struct Flags {
    c: Vec<String>,
    cxx: Vec<String>,
    executable: Vec<String>,
    shared: Vec<String>,
}

fn flags(arch: Arch, with_cxx_headers: bool) -> Flags {
    let sysroot = sysroot(arch);
    let base: Vec<String> = userland::clang_target(arch)
        .iter()
        .chain(&PLATFORM_DEFINES)
        .chain(&COMMON_FLAGS)
        .map(|s| s.to_string())
        .collect();
    let system_include = |dir: PathBuf| ["-isystem".to_string(), display(&dir)];
    let libc_headers = system_include(root().join(userland::LIBC_HEADERS));
    let port_headers = system_include(sysroot.join("include"));
    let mut c = base.clone();
    c.extend(port_headers.clone());
    c.extend(libc_headers.clone());
    let mut cxx = base;
    if with_cxx_headers {
        cxx.extend(system_include(sysroot.join("include/c++/v1")));
    }
    cxx.extend(port_headers);
    cxx.extend(libc_headers);
    let library_dir = format!("-L{}", display(&sysroot.join("lib")));
    let mut linker = vec!["-fuse-ld=lld".to_string(), "-nostdlib".to_string(), library_dir];
    linker.extend(
        userland::processor_link_flags(arch)
            .iter()
            .map(|flag| format!("-Wl,{flag}")),
    );
    let mut executable = linker.clone();
    executable.push("-static-pie".into());
    executable.push(format!(
        "-Wl,--eh-frame-hdr,{}",
        userland::LINK_FLAGS
            .iter()
            .filter(|f| !matches!(**f, "-static" | "-pie"))
            .copied()
            .collect::<Vec<_>>()
            .join(",")
    ));
    Flags {
        c,
        cxx,
        executable,
        shared: linker,
    }
}

fn prepare_sysroot(arch: Arch, libc: &Path) -> Result<(), String> {
    let lib = sysroot(arch).join("lib");
    std::fs::create_dir_all(&lib).map_err(|e| e.to_string())?;
    let target = lib.join("libc.a");
    let fresh = |from: &Path, to: &Path| {
        let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        modified(to).is_some_and(|t| modified(from).is_some_and(|f| f <= t))
    };
    if !fresh(libc, &target) {
        std::fs::copy(libc, &target).map_err(|e| format!("{}: {e}", libc.display()))?;
    }
    for name in EMPTY_LIBRARIES {
        let path = lib.join(name);
        if !path.exists() {
            run(
                Command::new("llvm-ar").arg("rcs").arg(&path),
                &format!("llvm-ar {name}"),
            )?;
        }
    }
    Ok(())
}

fn cmake_list(items: &[String]) -> String {
    items.join(" ")
}

fn cmake_toolchain(arch: Arch, with_cxx_headers: bool) -> Result<PathBuf, String> {
    let dir = toolchain_dir(arch);
    write(
        &dir.join("Platform").join(format!("{SYSTEM_NAME}.cmake")),
        PLATFORM_MODULE,
    )?;
    describe_libraries(arch)?;
    let f = flags(arch, with_cxx_headers);
    let sysroot = display(&sysroot(arch));
    let text = format!(
        "set(CMAKE_SYSTEM_NAME {SYSTEM_NAME})
set(CMAKE_SYSTEM_PROCESSOR {processor})
list(APPEND CMAKE_MODULE_PATH \"{dir}\")
set(CMAKE_C_COMPILER clang)
set(CMAKE_CXX_COMPILER clang++)
set(CMAKE_ASM_COMPILER clang)
set(CMAKE_AR llvm-ar)
set(CMAKE_RANLIB llvm-ranlib)
set(CMAKE_C_FLAGS_INIT \"{c}\")
set(CMAKE_ASM_FLAGS_INIT \"{c}\")
set(CMAKE_CXX_FLAGS_INIT \"{cxx}\")
set(CMAKE_EXE_LINKER_FLAGS_INIT \"{executable}\")
set(CMAKE_SHARED_LINKER_FLAGS_INIT \"{shared}\")
set(CMAKE_C_STANDARD_LIBRARIES \"-lc\")
set(CMAKE_CXX_STANDARD_LIBRARIES \"-lc++ -lc\")
set(CMAKE_FIND_ROOT_PATH \"{sysroot}\")
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)
set(ENV{{PKG_CONFIG_LIBDIR}} \"{sysroot}/lib/pkgconfig\")
set(ENV{{PKG_CONFIG_PATH}} \"\")
",
        processor = arch.name(),
        dir = display(&dir),
        c = cmake_list(&f.c),
        cxx = cmake_list(&f.cxx),
        executable = cmake_list(&f.executable),
        shared = cmake_list(&f.shared),
    );
    let name = match with_cxx_headers {
        true => "toolchain.cmake",
        false => "runtimes.cmake",
    };
    let path = dir.join(name);
    write(&path, &text)?;
    Ok(path)
}

fn meson_list(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|i| format!("'{i}'")).collect();
    format!("[{}]", quoted.join(", "))
}

fn meson_cross(arch: Arch) -> Result<PathBuf, String> {
    let f = flags(arch, true);
    let sysroot = sysroot(arch);
    let compiler = |name: &str| meson_list(&[name.to_string()]);
    let text = format!(
        "[binaries]
c = {c}
cpp = {cpp}
ar = 'llvm-ar'
strip = 'llvm-strip'
pkg-config = 'pkg-config'
wayland-scanner = 'wayland-scanner'

[built-in options]
c_args = {c_args}
cpp_args = {cpp_args}
c_link_args = {c_link}
cpp_link_args = {cpp_link}

[properties]
needs_exe_wrapper = true
pkg_config_libdir = '{pkgconfig}'
hamixos_llvm_libraries = {llvm}

[host_machine]
system = 'hamixos'
cpu_family = '{arch}'
cpu = '{arch}'
endian = 'little'
",
        c = compiler("clang"),
        cpp = compiler("clang++"),
        c_args = meson_list(&f.c),
        cpp_args = meson_list(&f.cxx),
        c_link = meson_list(&[f.executable.clone(), vec!["-lc".into()]].concat()),
        cpp_link = meson_list(&[f.executable.clone(), vec!["-lc++".into(), "-lc".into()]].concat()),
        pkgconfig = display(&sysroot.join("lib/pkgconfig")),
        llvm = meson_list(&llvm_libraries(&sysroot.join("lib"))?),
        arch = arch.name(),
    );
    describe_libraries(arch)?;
    let path = toolchain_dir(arch).join("meson.cross");
    write(&path, &text)?;
    Ok(path)
}

fn llvm_libraries(lib: &Path) -> Result<Vec<String>, String> {
    let listing = std::fs::read_dir(lib).map_err(|e| format!("{}: {e}", lib.display()))?;
    let mut found: Vec<String> = listing
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("libLLVM") && n.ends_with(".a"))
        })
        .map(|p| display(&p))
        .collect();
    found.sort();
    Ok(found)
}

fn describe_libraries(arch: Arch) -> Result<(), String> {
    let pkgconfig = sysroot(arch).join("lib/pkgconfig");
    for (name, version, libs) in DESCRIBED_LIBRARIES {
        let text = LIBRARY_PC
            .replace("{sysroot}", &display(&sysroot(arch)))
            .replace("{name}", name)
            .replace("{version}", version)
            .replace("{libs}", libs);
        write(&pkgconfig.join(format!("{name}.pc")), &text)?;
    }
    let protocols = ports_dir().join("src").join("wayland-protocols");
    let protocols = WAYLAND_PROTOCOLS_PC.replace("{protocols}", &display(&protocols));
    write(&pkgconfig.join("wayland-protocols.pc"), &protocols)
}

fn native_components(arch: Arch) -> [&'static str; 4] {
    match arch {
        Arch::X86_64 => [
            "LLVMX86CodeGen",
            "LLVMX86AsmParser",
            "LLVMX86Disassembler",
            "LLVMX86Desc",
        ],
        Arch::Aarch64 => [
            "LLVMAArch64CodeGen",
            "LLVMAArch64AsmParser",
            "LLVMAArch64Disassembler",
            "LLVMAArch64Desc",
        ],
        Arch::Riscv64 => [
            "LLVMRISCVCodeGen",
            "LLVMRISCVAsmParser",
            "LLVMRISCVDisassembler",
            "LLVMRISCVDesc",
        ],
    }
}

fn link_dependencies(exports: &str) -> std::collections::BTreeMap<&str, Vec<&str>> {
    let marker = "set_target_properties(";
    let mut map = std::collections::BTreeMap::new();
    for block in exports.split(marker).skip(1) {
        let Some((target, rest)) = block.split_once(' ') else {
            continue;
        };
        let Some(list) = rest
            .split_once("INTERFACE_LINK_LIBRARIES \"")
            .and_then(|(_, after)| after.split_once('"'))
            .map(|(list, _)| list)
        else {
            continue;
        };
        map.insert(target, list.split(';').filter(|d| d.starts_with("LLVM")).collect());
    }
    map
}

fn component_closure(build: &Path, roots: &[&str]) -> Result<Vec<String>, String> {
    let path = build.join(LLVM_EXPORTS);
    let exports = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let dependencies = link_dependencies(&exports);
    let mut seen = std::collections::BTreeSet::new();
    let mut pending: Vec<&str> = roots.iter().copied().filter(|r| *r != "LLVMNativeCodeGen").collect();
    while let Some(name) = pending.pop() {
        if seen.insert(name.to_string()) {
            pending.extend(dependencies.get(name).into_iter().flatten().copied());
        }
    }
    Ok(seen.into_iter().map(|name| format!("install-{name}")).collect())
}

fn install_targets(arch: Arch, build: &Path, components: &[&str]) -> Result<Vec<String>, String> {
    if components.is_empty() {
        return Ok(vec!["install".into()]);
    }
    let native = native_components(arch);
    let roots: Vec<&str> = components.iter().copied().chain(native).collect();
    let mut targets = component_closure(build, &roots)?;
    targets.extend(LLVM_SUPPORT_TARGETS.iter().map(|t| t.to_string()));
    Ok(targets)
}

fn cmake(
    arch: Arch,
    port: &Foreign,
    source: &str,
    options: &[&str],
    runtimes: bool,
    components: &[&str],
) -> Result<(), String> {
    let src = unpack(
        port.archive
            .ok_or_else(|| format!("{}: no source archive", port.name))?,
    )?;
    let build = build_dir(arch, port.name);
    let toolchain = cmake_toolchain(arch, !runtimes)?;
    if !build.join("build.ninja").exists() {
        let mut configure = Command::new("cmake");
        configure
            .args(["-G", "Ninja", "-S"])
            .arg(src.join(source))
            .arg("-B")
            .arg(&build)
            .arg(format!("-DCMAKE_TOOLCHAIN_FILE={}", display(&toolchain)))
            .arg("-DCMAKE_BUILD_TYPE=Release")
            .arg(format!("-DCMAKE_INSTALL_PREFIX={}", display(&sysroot(arch))))
            .args(target_options(arch, runtimes))
            .args(options.iter().map(|o| format!("-D{o}")));
        run(&mut configure, &format!("cmake {}", port.name))?;
    }
    if runtimes {
        let _ = std::fs::remove_dir_all(sysroot(arch).join("include/c++"));
    }
    let targets = install_targets(arch, &build, components)?;
    run(
        Command::new("nice")
            .args(["-n", "10", "ninja", "-C"])
            .arg(&build)
            .args(&targets),
        &format!("ninja {}", port.name),
    )
}

fn target_options(arch: Arch, runtimes: bool) -> Vec<String> {
    if runtimes {
        return Vec::new();
    }
    let (triple, backend) = match arch {
        Arch::X86_64 => ("x86_64-unknown-unknown-elf", "X86"),
        Arch::Aarch64 => ("aarch64-unknown-unknown-elf", "AArch64"),
        Arch::Riscv64 => ("riscv64-unknown-unknown-elf", "RISCV"),
    };
    vec![
        format!("-DLLVM_HOST_TRIPLE={triple}"),
        format!("-DLLVM_DEFAULT_TARGET_TRIPLE={triple}"),
        format!("-DLLVM_TARGETS_TO_BUILD={backend}"),
        format!("-DLLVM_TARGET_ARCH={backend}"),
    ]
}

fn meson(arch: Arch, port: &Foreign, options: &[&str], exported: &[Export]) -> Result<(), String> {
    let src = unpack(
        port.archive
            .ok_or_else(|| format!("{}: no source archive", port.name))?,
    )?;
    let build = build_dir(arch, port.name);
    let cross = meson_cross(arch)?;
    if !build.join("build.ninja").exists() {
        let mut setup = Command::new("meson");
        setup
            .arg("setup")
            .arg(&build)
            .arg(&src)
            .arg("--cross-file")
            .arg(&cross)
            .args([
                "--buildtype=release",
                "--default-library=static",
                "--wrap-mode=nofallback",
            ])
            .arg(format!("--prefix={}", display(&sysroot(arch))))
            .args(options.iter().map(|o| format!("-D{o}")));
        run(&mut setup, &format!("meson setup {}", port.name))?;
    }
    for export in exported {
        run(
            Command::new("nice")
                .args(["-n", "10", "ninja", "-C"])
                .arg(&build)
                .args(built_inputs(&build, export.target)?),
            &format!("ninja {} {}", port.name, export.target),
        )?;
        export_link(arch, &build, export)?;
    }
    Ok(())
}

fn configure(arch: Arch, port: &Foreign, options: &[&str]) -> Result<(), String> {
    let src = unpack(
        port.archive
            .ok_or_else(|| format!("{}: no source archive", port.name))?,
    )?;
    let build = build_dir(arch, port.name);
    std::fs::create_dir_all(&build).map_err(|e| format!("{}: {e}", build.display()))?;
    if !build.join("config.h").exists() {
        let flags = flags(arch, false);
        let mut setup = Command::new(src.join("configure"));
        setup
            .current_dir(&build)
            .arg(format!("--prefix={}", display(&sysroot(arch))))
            .arg(format!("--arch={}", arch.name()))
            .args(["--enable-cross-compile", "--target-os=none"])
            .args(["--cc=clang", "--ar=llvm-ar", "--nm=llvm-nm", "--ranlib=llvm-ranlib"])
            .arg(format!("--extra-cflags={}", flags.c.join(" ")))
            .arg(format!(
                "--extra-ldflags={} {}",
                userland::clang_target(arch).join(" "),
                flags.executable.join(" ")
            ))
            .arg("--extra-libs=-lc")
            .args(options);
        run(&mut setup, &format!("configure {}", port.name))?;
    }
    run(
        Command::new("nice")
            .args(["-n", "10", "make", "-j4", "-C"])
            .arg(&build)
            .arg("install"),
        &format!("make {}", port.name),
    )
}

fn helper(arch: Arch, port: &Foreign, manifest: &str, binary: &str, install: &str) -> Result<(), String> {
    crate::nook_browser::require()?;
    let target_dir = build_dir(arch, port.name).join("target");
    let mut cmd = userland::cargo_with_std("build", arch, &userland::c_abi_libc(arch, false))?;
    cmd.arg("--release")
        .arg("--manifest-path")
        .arg(root().join(manifest))
        .arg("--target-dir")
        .arg(&target_dir)
        .env("HXWEB_MEDIA_PREFIX", sysroot(arch))
        .env("HXWEB_MEDIA_CFLAGS", flags(arch, false).c.join(" "));
    run(&mut cmd, &format!("cargo build {}", port.name))?;
    let elf = target_dir
        .join(userland::target_name(arch))
        .join("release")
        .join(binary);
    let target = ports::install_root(arch).join(install);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    userland::strip_debug(&elf, &target).map(drop)
}

fn built_inputs(build: &Path, target: &str) -> Result<Vec<String>, String> {
    let out = Command::new("ninja")
        .arg("-C")
        .arg(build)
        .args(["-t", "query", target])
        .output()
        .map_err(|e| format!("ninja -t query: {e}"))?;
    let query = String::from_utf8_lossy(&out.stdout);
    let inputs: Vec<String> = query
        .lines()
        .skip_while(|l| !l.trim_start().starts_with("input:"))
        .skip(1)
        .take_while(|l| !l.trim_start().starts_with("outputs:"))
        .map(|l| l.trim().trim_start_matches("| ").trim_start_matches("|| ").to_string())
        .filter(|input| !input.starts_with('/'))
        .collect();
    match inputs.is_empty() {
        true => Err(format!("ninja knows no inputs of {target}")),
        false => Ok(inputs),
    }
}

fn export_link(arch: Arch, build: &Path, export: &Export) -> Result<(), String> {
    let out = Command::new("ninja")
        .arg("-C")
        .arg(build)
        .args(["-t", "commands", export.target])
        .output()
        .map_err(|e| format!("ninja -t commands: {e}"))?;
    let commands = String::from_utf8_lossy(&out.stdout);
    let link = commands
        .lines()
        .last()
        .ok_or_else(|| format!("no link command for {}", export.target))?;
    let mut list = String::new();
    let words = link
        .split_whitespace()
        .map(|w| w.trim_matches('\''))
        .flat_map(|w| match w.strip_prefix("-Wl,") {
            Some(rest) => rest.split(',').collect::<Vec<_>>(),
            None => vec![w],
        });
    for word in words {
        let input = (word.ends_with(".a") || word.ends_with(".o")) && !word.starts_with('-');
        let kept = matches!(
            word,
            "--whole-archive" | "--no-whole-archive" | "--start-group" | "--end-group"
        ) || (word.starts_with("-l") && !EMPTY_LIBRARIES.contains(&format!("lib{}.a", &word[2..]).as_str()));
        if input {
            list.push_str(&display(&build.join(word)));
            list.push('\n');
        } else if kept {
            list.push_str(word);
            list.push('\n');
        }
    }
    write(&sysroot(arch).join("lib").join(export.list), &list)
}

struct Program<'a> {
    sources: &'a [&'a str],
    shaders: &'a [(&'a str, &'a str)],
    protocols: &'a [(&'a str, &'a str)],
    links: &'a [&'a str],
    libraries: &'a [&'a str],
    install: &'a str,
    extras: &'a [(&'a str, &'a str)],
}

const VULKAN_HEADERS: [&str; 2] = ["vulkan", "vk_video"];

pub fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    for (name, file) in ports::files_under(from) {
        let target = to.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(&file, &target).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(())
}

fn install_vulkan_headers(arch: Arch) -> Result<(), String> {
    let include = tree(&MESA).join("include");
    for name in VULKAN_HEADERS {
        copy_tree(&include.join(name), &sysroot(arch).join("include").join(name))?;
    }
    Ok(())
}

fn generate_program_sources(recipe: &Path, build: &Path, spec: &Program) -> Result<Vec<PathBuf>, String> {
    for (shader, symbol) in spec.shaders {
        run(
            Command::new("glslangValidator")
                .args(["-V", "--quiet", "--vn", symbol, "-o"])
                .arg(build.join(format!("{symbol}.h")))
                .arg(recipe.join(shader)),
            &format!("glslangValidator {shader}"),
        )?;
    }
    let protocols = ports_dir().join("src").join("wayland-protocols");
    let mut generated = Vec::new();
    for (xml, name) in spec.protocols {
        let header = build.join(format!("{name}-client-protocol.h"));
        let code = build.join(format!("{name}-protocol.c"));
        for (mode, out) in [("client-header", &header), ("private-code", &code)] {
            run(
                Command::new("wayland-scanner")
                    .arg(mode)
                    .arg(protocols.join(xml))
                    .arg(out),
                &format!("wayland-scanner {xml}"),
            )?;
        }
        generated.push(code);
    }
    Ok(generated)
}

fn program(arch: Arch, port: &Foreign, spec: &Program) -> Result<(), String> {
    let recipe = root().join("ports").join(port.name);
    let build = build_dir(arch, port.name);
    std::fs::create_dir_all(&build).map_err(|e| e.to_string())?;
    if !spec.links.is_empty() {
        install_vulkan_headers(arch)?;
    }
    let generated = generate_program_sources(&recipe, &build, spec)?;
    let sources = spec.sources.iter().map(|s| recipe.join(s)).chain(generated);
    let mut objects = Vec::new();
    for source in sources {
        let stem = source.file_stem().and_then(|s| s.to_str()).unwrap_or(port.name);
        let object = build.join(format!("{stem}.o"));
        let f = flags(arch, true);
        let (compiler, language, standard) = match source.extension().is_some_and(|e| e == "cpp") {
            true => ("clang++", f.cxx, "-std=c++20"),
            false => ("clang", f.c, "-std=c11"),
        };
        run(
            Command::new(compiler)
                .args(language)
                .arg(standard)
                .args([
                    "-O2",
                    "-g",
                    "-Wall",
                    "-Wextra",
                    "-Werror",
                    "-fstack-protector-strong",
                    "-I",
                ])
                .arg(&build)
                .arg("-c")
                .arg(&source)
                .arg("-o")
                .arg(&object),
            &format!("clang {}", source.display()),
        )?;
        objects.push(object);
    }
    let lib = sysroot(arch).join("lib");
    let elf = build.join(port.name);
    run(
        Command::new("ld.lld")
            .args(userland::LINK_FLAGS)
            .args(userland::processor_link_flags(arch))
            .arg("--eh-frame-hdr")
            .arg("-o")
            .arg(&elf)
            .args(&objects)
            .args(spec.links.iter().map(|l| format!("@{}", display(&lib.join(l)))))
            .arg(format!("-L{}", display(&lib)))
            .args(spec.libraries)
            .args(["-lc++", "-lc"]),
        &format!("ld.lld {}", port.name),
    )?;
    let destination = ports::install_root(arch);
    let target = destination.join(spec.install);
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    userland::strip_debug(&elf, &target)?;
    for (from, to) in spec.extras {
        let target = destination.join(to);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(recipe.join(from), &target).map_err(|e| format!("{from}: {e}"))?;
    }
    Ok(())
}

fn find(name: &str) -> Option<&'static Foreign> {
    FOREIGN.iter().find(|p| p.name == name)
}

pub fn known(name: &str) -> bool {
    find(name).is_some()
}

fn build_one(arch: Arch, port: &Foreign) -> Result<(), String> {
    match &port.system {
        System::CMake {
            source,
            options,
            runtimes,
            components,
        } => cmake(arch, port, source, options, *runtimes, components)?,
        System::Configure { options } => configure(arch, port, options)?,
        System::Meson { options, exported } => meson(arch, port, options, exported)?,
        System::Program {
            sources,
            shaders,
            protocols,
            links,
            libraries,
            install,
            extras,
        } => program(
            arch,
            port,
            &Program {
                sources,
                shaders,
                protocols,
                links,
                libraries,
                install,
                extras,
            },
        )?,
        System::Cargo(spec) => rustport::build(arch, port, spec)?,
        System::Helper {
            manifest,
            binary,
            install,
        } => helper(arch, port, manifest, binary, install)?,
    }
    if !rebuilt_each_time(port) {
        write(&installed_stamp(arch, port), port.name)?;
    }
    println!("port {} ({}) built for {}", port.name, port.license, arch.name());
    Ok(())
}

fn rebuilt_each_time(port: &Foreign) -> bool {
    matches!(
        port.system,
        System::Program { .. } | System::Cargo(_) | System::Helper { .. }
    )
}

fn installed_stamp(arch: Arch, port: &Foreign) -> PathBuf {
    build_dir(arch, port.name).join(INSTALLED_STAMP)
}

fn installed(arch: Arch, port: &Foreign) -> bool {
    !rebuilt_each_time(port) && installed_stamp(arch, port).exists()
}

pub fn build(arch: Arch, name: &str) -> Result<(), String> {
    let port = find(name).ok_or_else(|| format!("no port named {name}"))?;
    for dependency in port.depends {
        match find(dependency) {
            Some(found) if installed(arch, found) => {
                println!("port {dependency} already installed for {}", arch.name())
            }
            Some(_) => build(arch, dependency)?,
            None => ports::build(arch, dependency)?,
        }
    }
    userland::build(arch, crate::board::Board::Generic, &[], false)?;
    prepare_sysroot(arch, &userland::c_abi_libc(arch, false))?;
    build_one(arch, port)
}

pub fn libraries(arch: Arch, name: &str, libc: &Path) -> Result<PathBuf, String> {
    let port = find(name).ok_or_else(|| format!("no port named {name}"))?;
    if !installed(arch, port) {
        prepare_sysroot(arch, libc)?;
        build_one(arch, port)?;
    }
    Ok(library_dir(arch))
}

pub fn library_dir(arch: Arch) -> PathBuf {
    sysroot(arch).join("lib")
}
