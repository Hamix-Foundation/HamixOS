<p align="center">
  <img src="docs/images/banner.svg" alt="HamixOS: a Unix-like system in Rust on its own microkernel">
</p>

<p align="center">
  <a href="#try-it">Try it</a> ·
  <a href="#whats-inside">What's inside</a> ·
  <a href="#build">Build</a> ·
  <a href="#status">Status</a> ·
  <a href="docs/ROADMAP.md">Roadmap</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center">
  <img src="docs/images/desktop.png" alt="The Nook desktop with a terminal and the file manager">
</p>

HamixOS keeps the kernel small. Drivers, file systems, the network and the display run as ordinary processes, and each
one can touch only what it was given. On top is a POSIX system in the BSD spirit with its own C library, shell and
desktop. The base has no GNU code and no third-party crates.

> [!WARNING]
> This is an early system for experiments. Do not keep data you care about on it.

<table>
  <tr>
    <td width="50%"><img src="docs/images/overview.png" alt="The overview of virtual desktops with all windows arranged side by side"></td>
    <td width="50%"><img src="docs/images/settings.png" alt="Settings with the choice of themes"></td>
  </tr>
  <tr>
    <td align="center"><sub>Virtual desktops: <kbd>Super</kbd> + <kbd>Tab</kbd></sub></td>
    <td align="center"><sub>Settings</sub></td>
  </tr>
  <tr>
    <td><img src="docs/images/doom.png" alt="Doom in a window"></td>
    <td><img src="docs/images/hxtop.png" alt="hxtop with processes and system servers"></td>
  </tr>
  <tr>
    <td align="center"><sub>Doom in a Wayland window</sub></td>
    <td align="center"><sub>hxtop: programs next to system servers</sub></td>
  </tr>
  <tr>
    <td><img src="docs/images/theme-paper.png" alt="The same desktop with the Ink and Paper theme"></td>
    <td><img src="docs/images/theme-slate.png" alt="The same desktop with the Slate theme"></td>
  </tr>
  <tr>
    <td align="center"><sub>Ink &amp; Paper theme</sub></td>
    <td align="center"><sub>Slate theme</sub></td>
  </tr>
</table>
## What's inside

| | |
|---|---|
| **MicroHX** | a capability microkernel in the style of seL4: no heap, no global names, every right can be revoked |
| **hxlibc, hxsh, hxutils** | a C library written in Rust, a POSIX shell and the standard utilities |
| **hxfs** | a copy-on-write file system |
| **Nook** | a desktop without GTK or Qt: CSS themes, virtual desktops, window snapping, inertial scrolling |
| **Nook Browser** | a web browser with its own engine and JavaScript; it lives in a repository of its own, `cargo xtask nook-browser` adds it to the system |
| **hxwayland** | a Wayland server for everything else: SDL2, Mesa, Doom |
| **hxboot** | a boot loader for UEFI and legacy BIOS |

## Try it

Build the live image, then start it in QEMU:

```sh
cargo xtask iso --arch x86_64
qemu-system-x86_64 -machine q35 -accel kvm -cpu host -m 2G -smp 2 -cdrom target/iso/hamixos-0.1.0-x86_64.iso
```

On a real computer, turn Secure Boot off and start the same ISO from a [Ventoy](https://www.ventoy.net) stick. The live
system leaves your disks alone. There is also an image for the [Orange Pi Zero 2W](docs/ORANGE_PI_ZERO_2W.md).

## Build

You need Rust 1.100 with `rust-src`, LLVM 19 or newer (`ld.lld`, `lld-link`, `llvm-objcopy`), QEMU with edk2 firmware,
dosfstools and mtools.

```sh
git clone https://github.com/Hamix-Foundation/HamixOS.git && cd HamixOS
cargo xtask run      # start the system in a QEMU window
cargo xtask check    # formatting, clippy, ABI and protocol snapshots, host tests
cargo xtask system   # start the system, use it and check the screen
```

`cargo xtask` alone lists every command. Before you change code, read [AGENTS.md](AGENTS.md).

## Status

| | |
|---|---|
| **Works** | x86_64 and aarch64 in QEMU; Nook on x86_64 and on the Orange Pi Zero 2W board |
| **Experimental** | Intel I217 to I226 and Realtek network cards, Atheros Wi-Fi, touchpads: not yet tried on real devices |
| **Paused** | riscv64 |
| **Missing** | Bluetooth, GPU acceleration on real hardware, Secure Boot |

## Documentation

In Ukrainian: [kernel](docs/microhx/ARCHITECTURE.md) · [drivers](docs/DRIVERS.md) · [live ISO](docs/ISO.md) ·
[hxlibc](docs/userland/HXLIBC.md) · [Nook](docs/userland/NOOK.md) · [Wayland](docs/userland/HXWAYLAND.md) ·
[ports](docs/userland/PORTS.md) · [everything else](docs/userland)

## License

The system is under the [GPL, version 3 or later](LICENSE). Libraries that become part of other programs are under the
[MPL 2.0](LICENSES/MPL-2.0.txt), so programs for HamixOS can use any license. Ports keep their own, the Terminus fonts
are under the [OFL 1.1](userland/font/fonts/OFL.TXT), and the paintings among the
[wallpapers](docs/userland/NOOK.md) are in the public domain. DOOM is a trademark of id Software; the screenshot shows
the shareware episode.
