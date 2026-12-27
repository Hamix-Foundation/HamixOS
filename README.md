<p align="center">
  <img src="docs/images/logo.svg" width="128" alt="HamixOS logo">
</p>

<h1 align="center">HamixOS</h1>

<p align="center">
  <b>A Unix-like operating system written in Rust, built on the MicroHX capability microkernel.</b>
</p>

<p align="center">
  <img alt="Version 0.1.0" src="https://img.shields.io/badge/version-0.1.0-8e95a0?style=flat-square">
  <img alt="Written in Rust" src="https://img.shields.io/badge/written_in-Rust-b7410e?style=flat-square">
  <img alt="x86_64, aarch64, riscv64" src="https://img.shields.io/badge/arch-x86__64_%7C_aarch64_%7C_riscv64-4c7a9c?style=flat-square">
  <img alt="License: GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-5a8f5a?style=flat-square">
</p>

<p align="center">
  <a href="#screenshots">Screenshots</a> ·
  <a href="#highlights">Highlights</a> ·
  <a href="#try-it">Try it</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#project-status">Status</a> ·
  <a href="#documentation">Docs</a>
</p>

<p align="center">
  <img src="docs/images/desktop.png" width="900" alt="The Nook desktop in the Classic Dark theme with a terminal and the file manager">
</p>

HamixOS keeps its kernel small and moves everything else out of it. Drivers, file systems, the network stack and the
display server are ordinary user-space processes, and each one can touch only what it was explicitly given. On top of
that sits a familiar POSIX system in the BSD spirit, with its own C library, shell, utilities and desktop.

The base system uses no GNU code and no third-party crates.

> [!WARNING]
> HamixOS 0.1.0 is an early release for experiments. It runs as a live system, is tested mostly in QEMU, and should not
> hold data you care about.

## Screenshots

<p align="center">
  <img src="docs/images/doom.png" width="900" alt="Doom running in a window on the Nook desktop">
  <br>
  <sub><b>DOOM HX Edition</b>, a Doom engine in Rust, drawing through <code>wgpu</code> and Vulkan (Mesa lavapipe) in a Wayland window</sub>
</p>

<table>
  <tr>
    <td width="50%"><img src="docs/images/settings.png" alt="Settings with the Classic Dark theme selected"></td>
    <td width="50%"><img src="docs/images/hxtop.png" alt="hxtop showing processes and system servers"></td>
  </tr>
  <tr>
    <td align="center"><sub><b>Settings</b>: themes and accent colours</sub></td>
    <td align="center"><sub><b>hxtop</b>: processes next to the system servers</sub></td>
  </tr>
</table>

<p align="center">
  <img src="docs/images/menu.png" width="900" alt="The start menu of the Nook desktop">
  <br>
  <sub>The <b>Nook</b> desktop and its start menu</sub>
</p>

All screenshots show the x86_64 live image in QEMU with the default Classic Dark theme.

## Highlights

**MicroHX, the kernel**
- seL4-style design: every right is a capability that can be delegated and revoked
- no heap in the kernel; all memory is handed to user space as untyped memory
- synchronous IPC with explicit reply objects, CPU time budgets through scheduling contexts, tickless, SMP
- one code base for x86_64, aarch64 and riscv64

**A POSIX system in user space**
- `hxlibc`, a C library written in Rust with a C ABI, and a port of the Rust standard library
- `hxsh`, a POSIX shell, and `hxutils`, the standard utilities
- users, groups and permissions, with `login`, `su`, `passwd`, `pw`, `who` and `last`
- `hxfs`, a copy-on-write file system

**A desktop of its own**
- `hxwayland`, a Wayland server, and **Nook**, a desktop environment without GTK or Qt
- Terminal, Files, Notepad and Settings, themed with plain CSS
- ports of SDL2, Mesa lavapipe and fastfetch (x86_64)

**Isolation by default**
- each driver class receives only its own devices, memory and interrupts
- the kernel can confine driver DMA with an IOMMU (Intel VT-d, AMD-Vi, SMMUv3); see [Project status](#project-status)

**One image, many ways to boot**
- `hxboot`, our own boot loader for UEFI, plus legacy BIOS on x86_64
- a live ISO that works from a disc, a USB stick or [Ventoy](https://www.ventoy.net)

## Try it

You need a 64-bit machine or QEMU with at least 1 GB of RAM (2 GB for the image with the desktop ports). Build the ISO
as shown [below](#build-from-source), then start it:

```sh
qemu-system-x86_64 -machine q35 -accel kvm -cpu host -m 2G -smp 2 \
    -cdrom target/iso/hamixos-0.1.0-x86_64.iso
```

To use a real computer, copy the ISO to a Ventoy stick, or write it to a whole USB stick. **This erases the stick:**

```sh
dd if=target/iso/hamixos-0.1.0-x86_64.iso of=/dev/sdX bs=4M
```

Turn Secure Boot off first, because `hxboot` is not signed. The live system does not change the disks in your computer.

## Build from source

**Requirements**

| For | You need |
|---|---|
| Everything | Rust 1.100 (the patch of `std` is made for it) with `rust-src`, `ld.lld` and `llvm-objcopy` from LLVM 19 or newer |
| Running and testing | QEMU for the architectures you want |
| UEFI boot | edk2 firmware (OVMF, AAVMF, RISC-V virt) and `lld-link` |
| ISO images and BIOS boot | dosfstools and mtools |

`rustup` is optional: unstable compiler features are enabled through `RUSTC_BOOTSTRAP`.

**Get the source**

```sh
git clone https://github.com/Hamix-Foundation/HamixOS.git
cd HamixOS
```

**Common commands**

```sh
cargo xtask run                       # boot the system in a QEMU window
cargo xtask run --arch aarch64        # the same on another architecture
cargo xtask iso --arch x86_64         # build the live image in target/iso/
cargo xtask test                      # kernel self-test and user-space suites on all architectures
cargo xtask system                    # boot the system, type commands and check the screen
cargo xtask clean                     # delete build outputs when target/ grows too big
cargo xtask check                     # rustfmt, clippy, ABI and protocol snapshots
```

Arguments after `--` go to QEMU. Run `cargo xtask` without arguments to see every command and option.

Third-party ports are built separately with `cargo xtask port`; see [Ports](docs/userland/PORTS.md).
The Doom port also needs the source of its engine in a `doom_rust_edition` directory next to this repository.

## Architecture

```mermaid
flowchart TB
    apps["Applications<br>Nook, hxsh, hxutils, ports"]
    libc["hxlibc and Rust std"]
    subgraph servers["User-space servers and drivers"]
        direction LR
        proc["hxproc<br>processes"]
        vfs["hxvfs, hxfs<br>files"]
        net["hxnet<br>network"]
        display["hxdisplay, hxwayland<br>graphics"]
        dev["hxdev<br>devices"]
    end
    root["hxroot<br>root task: memory, programs, namespace"]
    kernel["MicroHX<br>capabilities, IPC, scheduling, address spaces"]
    apps --> libc --> servers --> root --> kernel
```

| Path | Contents |
|---|---|
| [`microhx/`](microhx) | the kernel, its ABI, system call wrappers, self-test and capability model |
| [`boot/hxboot/`](boot/hxboot) | the boot loader for UEFI and BIOS |
| [`userland/servers/`](userland/servers) | system servers: processes, files, devices, network, display, audio |
| [`userland/drivers/`](userland/drivers) | user-space drivers: storage, network cards, USB, input |
| [`userland/libc/`](userland/libc) | `hxlibc` and its headers |
| [`userland/nook/`](userland/nook) | the Nook desktop, its toolkit, applications and themes |
| [`userland/`](userland) | shell, utilities, runtime, `hxfs`, cryptography and other libraries |
| [`ports/`](ports) | patches for third-party software |
| [`tools/xtask/`](tools/xtask) | builds, images, QEMU and tests |

## Project status

| Area | State in 0.1.0 |
|---|---|
| Kernel and system | tested in QEMU on x86_64, aarch64 and riscv64 |
| Desktop ports, including Doom | x86_64 only |
| Input | PS/2, USB (xHCI and EHCI) and virtio; no USB hubs behind xHCI |
| Network | virtio and Intel e1000, e1000e and igb, tested in QEMU |
| Newer Intel and Realtek cards | I217–I219, I225, I226, RTL8169, RTL8111 and RTL8125 drivers are **experimental**: tested only against a model |
| IOMMU protection | off by default in the ISO, available from the boot menu, tested only in QEMU |

**Not there yet:** installation to a disk, Wi-Fi, Bluetooth, GPU acceleration on real hardware and Secure Boot. The live
accounts have no passwords, so do not expose the live system to a network you do not trust.

The [roadmap](docs/ROADMAP.md) lists what is done and what comes next, and the [changelog](CHANGELOG.md) covers each
release.

## Documentation

The detailed documentation is currently in Ukrainian.

- **Kernel:** [MicroHX architecture](docs/microhx/ARCHITECTURE.md)
- **Hardware and boot:** [drivers](docs/DRIVERS.md), [live ISO and Ventoy](docs/ISO.md), [USB](docs/userland/USB.md)
- **System:** [hxroot](docs/userland/HXROOT.md), [hxproc and hxinit](docs/userland/HXPROC.md),
  [hxvfs](docs/userland/HXVFS.md), [hxfs](docs/userland/HXFS.md), [hxdev](docs/userland/HXDEV.md)
- **Programs:** [hxlibc](docs/userland/HXLIBC.md), [shell and utilities](docs/userland/HXSH.md),
  [users and login](docs/userland/HXAUTH.md), [hxtop](docs/userland/HXTOP.md)
- **Desktop:** [Nook](docs/userland/NOOK.md), [web browser](browser/README.md), [Wayland server](docs/userland/HXWAYLAND.md),
  [ports](docs/userland/PORTS.md)

Working on the code? Start with the project rules in [AGENTS.md](AGENTS.md).

## License

HamixOS is free software under the [GNU GPL, version 3 or later](LICENSE).

The libraries that become part of other programs (`hxlibc` with its headers, `hxrt`, `hxproto`, the Nook UI framework
and their dependencies) are under the [Mozilla Public License 2.0](LICENSES/MPL-2.0.txt). Programs for HamixOS can
therefore use any license, including a proprietary one. The `license` field in each `Cargo.toml` is authoritative.

Ports keep their own licenses, and patches in `ports/` follow the license of the project they change. The Terminus fonts
(© Dimitar Toshkov Zhekov) are under the [SIL Open Font License 1.1](userland/font/fonts/OFL.TXT). DOOM is a trademark of
id Software; the screenshot shows the shareware episode.
