use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{Arch, root, userland};

pub struct Source {
    pub url: &'static str,
    pub tag: &'static str,
    pub commit: &'static str,
}

pub enum Step {
    Scanner {
        mode: &'static str,
        xml: &'static str,
        out: &'static str,
    },
    Bison {
        grammar: &'static str,
        out: &'static str,
        prefix: &'static str,
    },
    Configure {
        template: &'static str,
        out: &'static str,
        values: &'static [(&'static str, &'static str)],
        embedded: &'static [(&'static str, &'static str)],
    },
    Texts {
        directory: &'static str,
        out: &'static str,
        prefix: &'static str,
    },
    Pixels {
        png: &'static str,
        out: &'static str,
        symbol: &'static str,
        bytes: usize,
    },
}

pub enum Output {
    Library {
        archive: &'static str,
        headers: &'static [(&'static str, &'static str)],
    },
    Program {
        install: &'static str,
    },
    Data,
}

pub struct Port {
    pub name: &'static str,
    pub license: &'static str,
    pub source: Source,
    pub depends: &'static [&'static str],
    pub steps: &'static [Step],
    pub sources: &'static [&'static str],
    pub includes: &'static [&'static str],
    pub defines: &'static [&'static str],
    pub flags: &'static [&'static str],
    pub libraries: &'static [&'static str],
    pub output: Output,
    pub extras: &'static [(&'static str, &'static str)],
    pub package: Option<&'static str>,
}

const C_FLAGS: [&str; 9] = [
    "-std=gnu11",
    "-O2",
    "-g",
    "-w",
    "-fPIE",
    "-fstack-protector-strong",
    "-nostdlibinc",
    "-ffunction-sections",
    "-fdata-sections",
];

const WAYLAND_VALUES: &[(&str, &str)] = &[
    ("WAYLAND_VERSION_MAJOR", "1"),
    ("WAYLAND_VERSION_MINOR", "23"),
    ("WAYLAND_VERSION_MICRO", "1"),
    ("WAYLAND_VERSION", "1.23.1"),
];

const FASTFETCH_SOURCES: &[&str] = &[
    "src/common/impl/commandoption.c",
    "src/common/impl/debug.c",
    "src/common/impl/duration.c",
    "src/common/impl/font.c",
    "src/common/impl/format.c",
    "src/common/impl/frequency.c",
    "src/common/impl/genconfig.c",
    "src/common/impl/init.c",
    "src/common/impl/jsonconfig.c",
    "src/common/impl/library.c",
    "src/common/impl/lua.c",
    "src/common/impl/netif.c",
    "src/common/impl/networking_common.c",
    "src/common/impl/option.c",
    "src/common/impl/parsing.c",
    "src/common/impl/percent.c",
    "src/common/impl/printing.c",
    "src/common/impl/properties.c",
    "src/common/impl/settings.c",
    "src/common/impl/size.c",
    "src/common/impl/temps.c",
    "src/common/impl/time.c",
    "src/common/impl/edidHelper.c",
    "src/common/impl/base64.c",
    "src/common/impl/FFcache.c",
    "src/common/impl/FFlist.c",
    "src/common/impl/FFstrbuf.c",
    "src/common/impl/path.c",
    "src/common/impl/FFPlatform.c",
    "src/common/impl/smbios.c",
    "src/common/impl/strutil.c",
    "src/common/impl/zlib.c",
    "src/detection/bluetoothradio/bluetoothradio.c",
    "src/detection/bootmgr/bootmgr.c",
    "src/detection/chassis/chassis.c",
    "src/detection/codec/codec.c",
    "src/detection/codec/codec_vulkan.c",
    "src/detection/cpu/cpu.c",
    "src/detection/cpu/cpu_x86.c",
    "src/detection/cpuusage/cpuusage.c",
    "src/detection/command/command.c",
    "src/detection/disk/disk.c",
    "src/detection/diskio/diskio.c",
    "src/detection/displayserver/displayserver.c",
    "src/detection/editor/editor.c",
    "src/detection/font/font.c",
    "src/detection/gpu/gpu.c",
    "src/detection/host/host_mac.c",
    "src/detection/media/media.c",
    "src/detection/netio/netio.c",
    "src/detection/opencl/opencl.c",
    "src/detection/opengl/opengl_shared.c",
    "src/detection/os/os.c",
    "src/detection/packages/packages.c",
    "src/detection/physicalmemory/physicalmemory.c",
    "src/detection/publicip/publicip.c",
    "src/detection/terminaltheme/terminaltheme.c",
    "src/detection/top/top.c",
    "src/detection/terminalfont/terminalfont.c",
    "src/detection/terminalshell/terminalshell.c",
    "src/detection/version/version.c",
    "src/detection/vulkan/vulkan.c",
    "src/detection/weather/weather.c",
    "src/detection/zpool/zpool.c",
    "src/logo/builtin.c",
    "src/logo/logo.c",
    "src/logo/spin/render.c",
    "src/logo/spin/spin.c",
    "src/modules/modules.c",
    "src/options/display.c",
    "src/options/logo.c",
    "src/options/general.c",
    "src/modules/battery/battery.c",
    "src/modules/bios/bios.c",
    "src/modules/bluetooth/bluetooth.c",
    "src/modules/bluetoothradio/bluetoothradio.c",
    "src/modules/board/board.c",
    "src/modules/bootmgr/bootmgr.c",
    "src/modules/break/break.c",
    "src/modules/brightness/brightness.c",
    "src/modules/btrfs/btrfs.c",
    "src/modules/camera/camera.c",
    "src/modules/chassis/chassis.c",
    "src/modules/codec/codec.c",
    "src/modules/colors/colors.c",
    "src/modules/command/command.c",
    "src/modules/cpu/cpu.c",
    "src/modules/cpucache/cpucache.c",
    "src/modules/cpuusage/cpuusage.c",
    "src/modules/cursor/cursor.c",
    "src/modules/custom/custom.c",
    "src/modules/datetime/datetime.c",
    "src/modules/de/de.c",
    "src/modules/disk/disk.c",
    "src/modules/diskio/diskio.c",
    "src/modules/display/display.c",
    "src/modules/dns/dns.c",
    "src/modules/editor/editor.c",
    "src/modules/font/font.c",
    "src/modules/gamepad/gamepad.c",
    "src/modules/gpu/gpu.c",
    "src/modules/host/host.c",
    "src/modules/icons/icons.c",
    "src/modules/initsystem/initsystem.c",
    "src/modules/kernel/kernel.c",
    "src/modules/keyboard/keyboard.c",
    "src/modules/lm/lm.c",
    "src/modules/loadavg/loadavg.c",
    "src/modules/locale/locale.c",
    "src/modules/localip/localip.c",
    "src/modules/logo/logo.c",
    "src/modules/media/media.c",
    "src/modules/memory/memory.c",
    "src/modules/monitor/monitor.c",
    "src/modules/mouse/mouse.c",
    "src/modules/netio/netio.c",
    "src/modules/opencl/opencl.c",
    "src/modules/opengl/opengl.c",
    "src/modules/os/os.c",
    "src/modules/packages/packages.c",
    "src/modules/physicaldisk/physicaldisk.c",
    "src/modules/physicalmemory/physicalmemory.c",
    "src/modules/player/player.c",
    "src/modules/poweradapter/poweradapter.c",
    "src/modules/processes/processes.c",
    "src/modules/publicip/publicip.c",
    "src/modules/separator/separator.c",
    "src/modules/shell/shell.c",
    "src/modules/sound/sound.c",
    "src/modules/swap/swap.c",
    "src/modules/terminal/terminal.c",
    "src/modules/terminalfont/terminalfont.c",
    "src/modules/terminalsize/terminalsize.c",
    "src/modules/terminaltheme/terminaltheme.c",
    "src/modules/theme/theme.c",
    "src/modules/title/title.c",
    "src/modules/top/top.c",
    "src/modules/tpm/tpm.c",
    "src/modules/uptime/uptime.c",
    "src/modules/users/users.c",
    "src/modules/version/version.c",
    "src/modules/vulkan/vulkan.c",
    "src/modules/wallpaper/wallpaper.c",
    "src/modules/weather/weather.c",
    "src/modules/wifi/wifi.c",
    "src/modules/wm/wm.c",
    "src/modules/wmtheme/wmtheme.c",
    "src/modules/zpool/zpool.c",
    "src/detection/battery/battery_nosupport.c",
    "src/detection/bios/bios_nosupport.c",
    "src/detection/bluetooth/bluetooth_nosupport.c",
    "src/detection/bluetoothradio/bluetoothradio_nosupport.c",
    "src/detection/board/board_nosupport.c",
    "src/detection/bootmgr/bootmgr_nosupport.c",
    "src/detection/brightness/brightness_nosupport.c",
    "src/detection/btrfs/btrfs_nosupport.c",
    "src/detection/camera/camera_nosupport.c",
    "src/detection/chassis/chassis_nosupport.c",
    "src/detection/cpu/cpu_bsd.c",
    "src/detection/cpucache/cpucache_nosupport.c",
    "src/detection/cpuusage/cpuusage_bsd.c",
    "src/detection/cursor/cursor_nosupport.c",
    "src/detection/de/de_nosupport.c",
    "src/detection/disk/disk_hamixos.c",
    "src/detection/diskio/diskio_nosupport.c",
    "src/detection/displayserver/displayserver_hamixos.c",
    "src/detection/gamepad/gamepad_nosupport.c",
    "src/detection/host/host_nosupport.c",
    "src/detection/icons/icons_nosupport.c",
    "src/detection/initsystem/initsystem_hamixos.c",
    "src/detection/keyboard/keyboard_nosupport.c",
    "src/detection/libc/libc_hamixos.c",
    "src/detection/lm/lm_nosupport.c",
    "src/detection/loadavg/loadavg_nosupport.c",
    "src/detection/locale/locale_linux.c",
    "src/detection/localip/localip_linux.c",
    "src/detection/memory/memory_bsd.c",
    "src/detection/mouse/mouse_nosupport.c",
    "src/detection/netio/netio_nosupport.c",
    "src/detection/os/os_hamixos.c",
    "src/detection/packages/packages_hamixos.c",
    "src/detection/physicaldisk/physicaldisk_nosupport.c",
    "src/detection/physicalmemory/physicalmemory_nosupport.c",
    "src/detection/poweradapter/poweradapter_nosupport.c",
    "src/detection/processes/processes_hamixos.c",
    "src/detection/swap/swap_hamixos.c",
    "src/detection/terminalshell/terminalshell_linux.c",
    "src/detection/terminalsize/terminalsize_linux.c",
    "src/detection/theme/theme_hamixos.c",
    "src/detection/tpm/tpm_nosupport.c",
    "src/detection/uptime/uptime_bsd.c",
    "src/detection/wifi/wifi_nosupport.c",
    "src/detection/wm/wm_nosupport.c",
    "src/common/impl/FFPlatform_unix.c",
    "src/common/impl/io_unix.c",
    "src/common/impl/processing_linux.c",
    "src/common/impl/networking_linux.c",
    "src/common/impl/binary_linux.c",
    "src/common/impl/kmod_nosupport.c",
    "src/common/impl/sysctl.c",
    "src/3rdparty/yyjson/yyjson.c",
    "src/fastfetch.c",
    "src/detection/codec/codec_hamixos.c",
    "src/detection/font/font_hamixos.c",
    "src/detection/media/media_hamixos.c",
    "src/detection/terminalfont/terminalfont_hamixos.c",
    "src/detection/opengl/opengl_hamixos.c",
    "src/detection/gpu/gpu_hamixos.c",
    "src/common/impl/netif_hamixos.c",
    "src/detection/top/top_hamixos.c",
];

const FASTFETCH_VALUES: &[(&str, &str)] = &[
    ("PROJECT_NAME", "fastfetch"),
    ("PROJECT_VERSION", "2.72.0"),
    ("PROJECT_VERSION_MAJOR", "2"),
    ("PROJECT_VERSION_MINOR", "72"),
    ("PROJECT_VERSION_PATCH", "0"),
    ("PROJECT_VERSION_GIT", ""),
    ("PROJECT_VERSION_TWEAK", ""),
    ("PROJECT_VERSION_TWEAK_NUM", "0"),
    ("CMAKE_BUILD_TYPE", "Release"),
    ("PROJECT_HOMEPAGE_URL", "https://github.com/fastfetch-cli/fastfetch"),
    (
        "PROJECT_DESCRIPTION",
        "A maintained, feature-rich and performance oriented, neofetch like system information tool",
    ),
    ("PROJECT_LICENSE", "MIT"),
    ("TARGET_DIR_ROOT", ""),
    ("TARGET_DIR_USR", "/usr"),
    ("TARGET_DIR_HOME", "/home"),
    ("TARGET_DIR_ETC", "/etc"),
    ("CMAKE_INSTALL_SYSCONFDIR", "/etc"),
    (
        "DEFAULT_STRUCTURE",
        "Title:Separator:OS:Host:Kernel:Uptime:Packages:Shell:Display:DE:WM:Theme:Icons:Font:Cursor:Terminal:\
         TerminalFont:CPU:GPU:Memory:Swap:Disk:LocalIp:Battery:PowerAdapter:Locale:Break:Colors",
    ),
];

pub const PORTS: [Port; 6] = [
    Port {
        name: "wayland-protocols",
        license: "MIT",
        source: Source {
            url: "https://gitlab.freedesktop.org/wayland/wayland-protocols.git",
            tag: "1.50",
            commit: "3eab2dccf4bfdd85c16d312a6c8c8fbc2a6e73a8",
        },
        depends: &[],
        steps: &[],
        sources: &[],
        includes: &[],
        defines: &[],
        flags: &[],
        libraries: &[],
        output: Output::Data,
        extras: &[],
        package: None,
    },
    Port {
        name: "wayland",
        license: "MIT",
        source: Source {
            url: "https://gitlab.freedesktop.org/wayland/wayland.git",
            tag: "1.23.1",
            commit: "a9fec8dd65977c57f4039ced34327204d9b9d779",
        },
        depends: &[],
        steps: &[
            Step::Configure {
                template: "src/wayland-version.h.in",
                out: "wayland-version.h",
                values: WAYLAND_VALUES,
                embedded: &[],
            },
            Step::Scanner {
                mode: "client-header",
                xml: "protocol/wayland.xml",
                out: "wayland-client-protocol.h",
            },
            Step::Scanner {
                mode: "public-code",
                xml: "protocol/wayland.xml",
                out: "wayland-protocol.c",
            },
        ],
        sources: &[
            "src/wayland-client.c",
            "src/connection.c",
            "src/wayland-util.c",
            "src/wayland-os.c",
            "@build/wayland-protocol.c",
            "cursor/wayland-cursor.c",
            "cursor/xcursor.c",
            "cursor/os-compatibility.c",
            "egl/wayland-egl.c",
        ],
        includes: &[".", "src", "cursor", "egl"],
        defines: &["_GNU_SOURCE"],
        flags: &[],
        libraries: &[],
        output: Output::Library {
            archive: "libwayland-client.a",
            headers: &[
                ("src/wayland-client.h", "wayland-client.h"),
                ("src/wayland-client-core.h", "wayland-client-core.h"),
                ("src/wayland-util.h", "wayland-util.h"),
                ("@build/wayland-version.h", "wayland-version.h"),
                ("@build/wayland-client-protocol.h", "wayland-client-protocol.h"),
                ("cursor/wayland-cursor.h", "wayland-cursor.h"),
                ("egl/wayland-egl.h", "wayland-egl.h"),
                ("egl/wayland-egl-core.h", "wayland-egl-core.h"),
                ("egl/wayland-egl-backend.h", "wayland-egl-backend.h"),
            ],
        },
        extras: &[],
        package: None,
    },
    Port {
        name: "libxkbcommon",
        license: "MIT",
        source: Source {
            url: "https://github.com/xkbcommon/libxkbcommon.git",
            tag: "xkbcommon-1.7.0",
            commit: "7a31e3585edf78be281559377e26d15f8c4bc655",
        },
        depends: &[],
        steps: &[Step::Bison {
            grammar: "src/xkbcomp/parser.y",
            out: "parser",
            prefix: "_xkbcommon_",
        }],
        sources: &[
            "src/compose/parser.c",
            "src/compose/paths.c",
            "src/compose/state.c",
            "src/compose/table.c",
            "src/xkbcomp/action.c",
            "src/xkbcomp/ast-build.c",
            "src/xkbcomp/compat.c",
            "src/xkbcomp/expr.c",
            "src/xkbcomp/include.c",
            "src/xkbcomp/keycodes.c",
            "src/xkbcomp/keymap.c",
            "src/xkbcomp/keymap-dump.c",
            "src/xkbcomp/keywords.c",
            "@build/parser.c",
            "src/xkbcomp/rules.c",
            "src/xkbcomp/scanner.c",
            "src/xkbcomp/symbols.c",
            "src/xkbcomp/types.c",
            "src/xkbcomp/vmod.c",
            "src/xkbcomp/xkbcomp.c",
            "src/atom.c",
            "src/context.c",
            "src/context-priv.c",
            "src/keysym.c",
            "src/keysym-utf.c",
            "src/keymap.c",
            "src/keymap-priv.c",
            "src/state.c",
            "src/text.c",
            "src/utf8.c",
            "src/utils.c",
        ],
        includes: &[".", "src", "include", "src/xkbcomp"],
        defines: &[],
        flags: &[],
        libraries: &[],
        output: Output::Library {
            archive: "libxkbcommon.a",
            headers: &[
                ("include/xkbcommon/xkbcommon.h", "xkbcommon/xkbcommon.h"),
                ("include/xkbcommon/xkbcommon-compose.h", "xkbcommon/xkbcommon-compose.h"),
                ("include/xkbcommon/xkbcommon-keysyms.h", "xkbcommon/xkbcommon-keysyms.h"),
                ("include/xkbcommon/xkbcommon-names.h", "xkbcommon/xkbcommon-names.h"),
                ("include/xkbcommon/xkbcommon-compat.h", "xkbcommon/xkbcommon-compat.h"),
            ],
        },
        extras: &[],
        package: None,
    },
    Port {
        name: "havoc",
        license: "public domain or MIT",
        source: Source {
            url: "https://github.com/ii8/havoc.git",
            tag: "",
            commit: "ae9d676b8a16a89e392a0c2e19402686bf91f263",
        },
        depends: &["wayland", "libxkbcommon", "wayland-protocols"],
        steps: &[
            Step::Scanner {
                mode: "client-header",
                xml: "@wayland-protocols/stable/xdg-shell/xdg-shell.xml",
                out: "xdg-shell.h",
            },
            Step::Scanner {
                mode: "private-code",
                xml: "@wayland-protocols/stable/xdg-shell/xdg-shell.xml",
                out: "xdg-shell.c",
            },
            Step::Scanner {
                mode: "client-header",
                xml: "@wayland-protocols/unstable/xdg-decoration/xdg-decoration-unstable-v1.xml",
                out: "xdg-decoration-unstable-v1.h",
            },
            Step::Scanner {
                mode: "private-code",
                xml: "@wayland-protocols/unstable/xdg-decoration/xdg-decoration-unstable-v1.xml",
                out: "xdg-decoration-unstable-v1.c",
            },
            Step::Scanner {
                mode: "client-header",
                xml: "@wayland-protocols/unstable/primary-selection/primary-selection-unstable-v1.xml",
                out: "primary-selection-unstable-v1.h",
            },
            Step::Scanner {
                mode: "private-code",
                xml: "@wayland-protocols/unstable/primary-selection/primary-selection-unstable-v1.xml",
                out: "primary-selection-unstable-v1.c",
            },
            Step::Scanner {
                mode: "client-header",
                xml: "@wayland-protocols/stable/viewporter/viewporter.xml",
                out: "viewporter.h",
            },
            Step::Scanner {
                mode: "private-code",
                xml: "@wayland-protocols/stable/viewporter/viewporter.xml",
                out: "viewporter.c",
            },
            Step::Scanner {
                mode: "client-header",
                xml: "@wayland-protocols/staging/fractional-scale/fractional-scale-v1.xml",
                out: "fractional-scale-v1.h",
            },
            Step::Scanner {
                mode: "private-code",
                xml: "@wayland-protocols/staging/fractional-scale/fractional-scale-v1.xml",
                out: "fractional-scale-v1.c",
            },
        ],
        sources: &[
            "main.c",
            "glyph.c",
            "tsm/wcwidth.c",
            "tsm/shl-htable.c",
            "tsm/tsm-render.c",
            "tsm/tsm-screen.c",
            "tsm/tsm-selection.c",
            "tsm/tsm-unicode.c",
            "tsm/tsm-vte.c",
            "tsm/tsm-vte-charsets.c",
            "@build/xdg-shell.c",
            "@build/xdg-decoration-unstable-v1.c",
            "@build/primary-selection-unstable-v1.c",
            "@build/viewporter.c",
            "@build/fractional-scale-v1.c",
        ],
        includes: &["."],
        defines: &["VERSION=\"0.7.0-git\"", "_XOPEN_SOURCE=700"],
        flags: &[],
        libraries: &["libwayland-client.a", "libxkbcommon.a"],
        output: Output::Program {
            install: "usr/local/bin/havoc",
        },
        extras: &[],
        package: None,
    },
    Port {
        name: "fastfetch",
        license: "MIT",
        source: Source {
            url: "https://github.com/fastfetch-cli/fastfetch.git",
            tag: "2.72.0",
            commit: "27b8f8bb21f19241b7b68f79af49f35ad61f4edc",
        },
        depends: &[],
        steps: &[
            Step::Configure {
                template: "src/fastfetch_config.h.in",
                out: "fastfetch_config.h",
                values: FASTFETCH_VALUES,
                embedded: &[],
            },
            Step::Configure {
                template: "src/fastfetch_datatext.h.in",
                out: "fastfetch_datatext.h",
                values: FASTFETCH_VALUES,
                embedded: &[("DATATEXT_JSON_HELP", "doc/help.json")],
            },
            Step::Texts {
                directory: "src/logo/ascii",
                out: "logo_builtin.h",
                prefix: "FASTFETCH_DATATEXT_LOGO_",
            },
        ],
        sources: FASTFETCH_SOURCES,
        includes: &["src", "src/3rdparty"],
        defines: &[
            "__HAMIXOS__",
            "FF_HAMIXOS_RELEASE=\"1.0.0\"",
            "FF_MODULE_DISABLE_DNS=1",
            "FF_MODULE_DISABLE_OPENGL=1",
            "FF_MODULE_DISABLE_SOUND=1",
            "FF_MODULE_DISABLE_USERS=1",
            "FF_MODULE_DISABLE_WALLPAPER=1",
            "FF_MODULE_DISABLE_WMTHEME=1",
            "FF_PACKAGES_DISABLE_LIST=FF_PACKAGES_FLAG_WINGET_BIT",
        ],
        flags: &["-std=gnu23"],
        libraries: &[],
        output: Output::Program {
            install: "usr/local/bin/fastfetch",
        },
        extras: &[],
        package: None,
    },
    Port {
        name: "hello-wayland",
        license: "MIT",
        source: Source {
            url: "https://github.com/emersion/hello-wayland.git",
            tag: "",
            commit: "14231ae0a7f12e0041e81f749ae509d07e88fbe5",
        },
        depends: &["wayland", "wayland-protocols"],
        steps: &[
            Step::Scanner {
                mode: "client-header",
                xml: "@wayland-protocols/stable/xdg-shell/xdg-shell.xml",
                out: "xdg-shell-client-protocol.h",
            },
            Step::Scanner {
                mode: "private-code",
                xml: "@wayland-protocols/stable/xdg-shell/xdg-shell.xml",
                out: "xdg-shell-protocol.c",
            },
            Step::Pixels {
                png: "cat.png",
                out: "cat.h",
                symbol: "MagickImage",
                bytes: 128 * 128 * 4,
            },
        ],
        sources: &["main.c", "shm.c", "@build/xdg-shell-protocol.c"],
        includes: &["."],
        defines: &["_POSIX_C_SOURCE=200809L"],
        flags: &[],
        libraries: &["libwayland-client.a"],
        output: Output::Program {
            install: "usr/local/bin/hello-wayland",
        },
        extras: &[
            (
                "hello-wayland.desktop",
                "usr/local/share/applications/hello-wayland.desktop",
            ),
            (
                "hello-wayland.svg",
                "usr/local/share/icons/hicolor/scalable/apps/hello-wayland.svg",
            ),
        ],
        package: Some("1.0.0"),
    },
];

fn ports_dir() -> PathBuf {
    root().join("target").join("ports")
}

fn source_dir(name: &str) -> PathBuf {
    ports_dir().join("src").join(name)
}

fn build_dir(arch: Arch, name: &str) -> PathBuf {
    ports_dir().join(arch.name()).join("build").join(name)
}

fn sysroot(arch: Arch) -> PathBuf {
    ports_dir().join(arch.name()).join("sysroot")
}

pub fn install_root(arch: Arch) -> PathBuf {
    ports_dir().join(arch.name()).join("root")
}

pub fn package_root(arch: Arch, name: &str) -> PathBuf {
    ports_dir().join(arch.name()).join("packages").join(name)
}

fn destination(arch: Arch, port: &Port) -> PathBuf {
    match port.package {
        Some(_) => package_root(arch, port.name),
        None => install_root(arch),
    }
}

fn recipe_dir(name: &str) -> PathBuf {
    root().join("ports").join(name)
}

fn find(name: &str) -> Result<&'static Port, String> {
    PORTS
        .iter()
        .find(|p| p.name == name)
        .ok_or_else(|| format!("no port named {name}"))
}

fn run(cmd: &mut Command, what: &str) -> Result<(), String> {
    let status = cmd.status().map_err(|e| format!("{what}: {e}"))?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("{what} failed")),
    }
}

fn output_of(cmd: &mut Command, what: &str) -> Result<String, String> {
    let out = cmd.output().map_err(|e| format!("{what}: {e}"))?;
    match out.status.success() {
        true => Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()),
        false => Err(format!("{what} failed")),
    }
}

fn fetch(port: &Port) -> Result<PathBuf, String> {
    let dir = source_dir(port.name);
    if !dir.join(".git").exists() {
        std::fs::create_dir_all(ports_dir().join("src")).map_err(|e| e.to_string())?;
        let mut clone = Command::new("git");
        clone.args(["clone", "--quiet"]);
        match port.source.tag.is_empty() {
            true => clone.arg(port.source.url),
            false => clone.args(["--depth", "1", "--branch", port.source.tag, port.source.url]),
        };
        run(clone.arg(&dir), &format!("git clone {}", port.source.url))?;
        if port.source.tag.is_empty() {
            run(
                Command::new("git")
                    .arg("-C")
                    .arg(&dir)
                    .args(["checkout", "--quiet", port.source.commit]),
                "git checkout",
            )?;
        }
        apply_patches(port, &dir)?;
    }
    let head = output_of(
        Command::new("git").arg("-C").arg(&dir).args(["rev-parse", "HEAD"]),
        "git rev-parse",
    )?;
    if head != port.source.commit {
        return Err(format!(
            "{}: expected commit {}, found {head}",
            port.name, port.source.commit
        ));
    }
    Ok(dir)
}

fn apply_patches(port: &Port, dir: &Path) -> Result<(), String> {
    let Ok(listing) = std::fs::read_dir(recipe_dir(port.name)) else {
        return Ok(());
    };
    let mut patches: Vec<PathBuf> = listing
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "patch"))
        .collect();
    patches.sort();
    for patch in patches {
        run(
            Command::new("git").arg("-C").arg(dir).arg("apply").arg(&patch),
            &format!("git apply {}", patch.display()),
        )?;
    }
    Ok(())
}

fn resolve(port: &Port, src: &Path, build: &Path, path: &str) -> PathBuf {
    match path.strip_prefix('@') {
        Some(rest) => match rest.split_once('/') {
            Some(("build", file)) => build.join(file),
            Some((other, file)) if other != port.name => source_dir(other).join(file),
            _ => src.join(rest),
        },
        None => src.join(path),
    }
}

fn generate(port: &Port, src: &Path, build: &Path) -> Result<(), String> {
    for step in port.steps {
        match step {
            Step::Scanner { mode, xml, out } => run(
                Command::new("wayland-scanner")
                    .arg(mode)
                    .arg(resolve(port, src, build, xml))
                    .arg(build.join(out)),
                &format!("wayland-scanner {xml}"),
            )?,
            Step::Bison { grammar, out, prefix } => run(
                Command::new("bison")
                    .arg(format!("--defines={}", build.join(format!("{out}.h")).display()))
                    .arg("-o")
                    .arg(build.join(format!("{out}.c")))
                    .args(["-p", prefix])
                    .arg(src.join(grammar)),
                &format!("bison {grammar}"),
            )?,
            Step::Configure {
                template,
                out,
                values,
                embedded,
            } => {
                let mut text = std::fs::read_to_string(src.join(template)).map_err(|e| format!("{template}: {e}"))?;
                for (key, value) in *values {
                    text = text.replace(&format!("@{key}@"), value);
                }
                for (key, file) in *embedded {
                    let content = std::fs::read_to_string(src.join(file)).map_err(|e| format!("{file}: {e}"))?;
                    text = text.replace(&format!("@{key}@"), &c_string(&content));
                }
                std::fs::write(build.join(out), text).map_err(|e| format!("{out}: {e}"))?;
            }
            Step::Texts { directory, out, prefix } => {
                std::fs::write(build.join(out), texts_header(&src.join(directory), prefix)?)
                    .map_err(|e| format!("{out}: {e}"))?;
            }
            Step::Pixels {
                png,
                out,
                symbol,
                bytes,
            } => {
                std::fs::write(build.join(out), pixels_header(&src.join(png), symbol, *bytes)?)
                    .map_err(|e| format!("{out}: {e}"))?;
            }
        }
    }
    Ok(())
}

fn c_string(text: &str) -> String {
    let body = text.strip_suffix('\n').unwrap_or(text);
    let escaped = body.replace('\\', "\\\\").replace('\n', "\\n").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn texts_header(directory: &Path, prefix: &str) -> Result<String, String> {
    let mut files = Vec::new();
    let groups = std::fs::read_dir(directory).map_err(|e| format!("{}: {e}", directory.display()))?;
    for group in groups.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.is_dir()) {
        let listing = std::fs::read_dir(&group).map_err(|e| format!("{}: {e}", group.display()))?;
        files.extend(
            listing
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "txt")),
        );
    }
    files.sort();
    let mut header = String::from("#pragma once\n#pragma GCC diagnostic ignored \"-Wtrigraphs\"\n\n");
    for file in files {
        let name = file
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_uppercase();
        let content = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        header.push_str(&format!("#define {prefix}{name} {}\n", c_string(&content)));
    }
    Ok(header)
}

fn pixels_header(png: &Path, symbol: &str, bytes: usize) -> Result<String, String> {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(png)
        .args(["-f", "rawvideo", "-pix_fmt", "bgra", "-"])
        .output()
        .map_err(|e| format!("ffmpeg: {e}"))?;
    if !out.status.success() || out.stdout.len() != bytes {
        return Err(format!(
            "ffmpeg {}: expected {bytes} bytes of BGRA, got {}",
            png.display(),
            out.stdout.len()
        ));
    }
    let mut header = format!("static const unsigned char {symbol}[] = {{");
    for (i, byte) in out.stdout.iter().enumerate() {
        if i % 16 == 0 {
            header.push_str("\n ");
        }
        header.push_str(&format!(" 0x{byte:02x},"));
    }
    header.push_str("\n};\n");
    Ok(header)
}

fn compile(arch: Arch, port: &Port, src: &Path, build: &Path) -> Result<Vec<PathBuf>, String> {
    let objects = build.join("objects");
    std::fs::create_dir_all(&objects).map_err(|e| e.to_string())?;
    let mut done = Vec::new();
    for source in port.sources {
        let file = resolve(port, src, build, source);
        let object = objects.join(format!("{}.o", source.replace(['/', '@'], "_")));
        let mut cmd = Command::new("clang");
        cmd.args(userland::clang_target(arch))
            .args(C_FLAGS)
            .arg("-I")
            .arg(build)
            .args(port.includes.iter().flat_map(|i| ["-I".into(), src.join(i)]))
            .arg("-isystem")
            .arg(sysroot(arch).join("include"))
            .arg("-isystem")
            .arg(root().join(userland::LIBC_HEADERS))
            .args(port.defines.iter().map(|d| format!("-D{d}")))
            .args(port.flags)
            .arg("-c")
            .arg(&file)
            .arg("-o")
            .arg(&object);
        run(&mut cmd, &format!("clang {source}"))?;
        done.push(object);
    }
    Ok(done)
}

fn install(arch: Arch, port: &Port, src: &Path, build: &Path, objects: &[PathBuf]) -> Result<(), String> {
    let sysroot = sysroot(arch);
    match &port.output {
        Output::Data => Ok(()),
        Output::Library { archive, headers } => {
            let lib = sysroot.join("lib");
            std::fs::create_dir_all(&lib).map_err(|e| e.to_string())?;
            let out = lib.join(archive);
            let _ = std::fs::remove_file(&out);
            run(
                Command::new("llvm-ar").arg("rcs").arg(&out).args(objects),
                &format!("llvm-ar {archive}"),
            )?;
            for (from, to) in *headers {
                let target = sysroot.join("include").join(to);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::copy(resolve(port, src, build, from), &target).map_err(|e| format!("{from}: {e}"))?;
            }
            Ok(())
        }
        Output::Program { install } => {
            let elf = build.join(port.name);
            let libraries = port.libraries.iter().map(|l| sysroot.join("lib").join(l));
            run(
                Command::new("ld.lld")
                    .args(userland::LINK_FLAGS)
                    .args(userland::processor_link_flags(arch))
                    .arg("-o")
                    .arg(&elf)
                    .args(objects)
                    .args(libraries)
                    .arg(userland::c_abi_libc(arch, false)),
                &format!("ld.lld {}", port.name),
            )?;
            let target = destination(arch, port).join(install);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            userland::strip_debug(&elf, &target).map(|_| ())
        }
    }
}

fn install_extras(arch: Arch, port: &Port) -> Result<(), String> {
    for (from, to) in port.extras {
        let target = destination(arch, port).join(to);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(recipe_dir(port.name).join(from), &target).map_err(|e| format!("{from}: {e}"))?;
    }
    Ok(())
}

fn build_one(arch: Arch, port: &Port) -> Result<(), String> {
    let src = fetch(port)?;
    let build = build_dir(arch, port.name);
    std::fs::create_dir_all(&build).map_err(|e| e.to_string())?;
    generate(port, &src, &build)?;
    let objects = compile(arch, port, &src, &build)?;
    install(arch, port, &src, &build, &objects)?;
    install_extras(arch, port)?;
    println!("port {} ({}) built for {}", port.name, port.license, arch.name());
    Ok(())
}

pub fn build(arch: Arch, name: &str) -> Result<(), String> {
    userland::build(arch, crate::board::Board::Generic, &[], false)?;
    let mut order: Vec<&Port> = Vec::new();
    let mut pending = vec![find(name)?];
    while let Some(port) = pending.pop() {
        if order.iter().any(|p| p.name == port.name) {
            continue;
        }
        let missing: Vec<&Port> = port
            .depends
            .iter()
            .filter_map(|d| find(d).ok())
            .filter(|d| !order.iter().any(|p| p.name == d.name))
            .collect();
        if missing.is_empty() {
            order.push(port);
        } else {
            pending.push(port);
            pending.extend(missing);
        }
    }
    for port in order {
        build_one(arch, port)?;
    }
    Ok(())
}

pub fn installed(arch: Arch) -> Vec<(String, PathBuf)> {
    files_under(&install_root(arch))
}

pub fn programs() -> impl Iterator<Item = (&'static str, Vec<&'static str>)> {
    PORTS.iter().filter_map(|port| match port.output {
        Output::Program { install } => {
            let extras = port.extras.iter().map(|&(_, target)| target);
            Some((port.name, core::iter::once(install).chain(extras).collect()))
        }
        _ => None,
    })
}

pub fn uses_wayland(name: &str) -> bool {
    PORTS
        .iter()
        .any(|port| port.name == name && port.depends.contains(&"wayland"))
}

pub fn packaged() -> impl Iterator<Item = &'static Port> {
    PORTS.iter().filter(|p| p.package.is_some())
}

pub fn files_under(base: &Path) -> Vec<(String, PathBuf)> {
    let base = base.to_path_buf();
    let mut found = Vec::new();
    let mut stack = vec![base.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(listing) = std::fs::read_dir(&dir) else {
            continue;
        };
        for path in listing.filter_map(|e| e.ok().map(|e| e.path())) {
            if path.is_dir() {
                stack.push(path);
            } else if let Some(name) = path.strip_prefix(&base).ok().and_then(Path::to_str) {
                found.push((name.to_string(), path.clone()));
            }
        }
    }
    found.sort();
    found
}
