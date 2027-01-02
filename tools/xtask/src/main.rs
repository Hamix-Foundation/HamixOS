mod abi;
mod battery;
mod board;
mod builder;
mod changed;
mod clean;
mod cpio;
mod font;
mod foreign;
mod gdbstub;
mod image;
mod iso;
#[path = "../../../microhx/kernel/config.rs"]
mod kconfig;
mod linux;
mod logo;
mod nook_browser;
mod pantry;
mod pe;
mod ports;
mod proto;
mod publish;
mod radio;
mod release;
mod rustport;
mod screen;
mod snapshot;
mod software;
mod stdport;
mod symbols;
mod system;
mod test_site;
mod userland;
mod volume;

use board::Board;
use changed::Affected;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Arch {
    X86_64,
    Aarch64,
    Riscv64,
}

impl Arch {
    const ACTIVE: [Arch; 2] = [Arch::X86_64, Arch::Aarch64];

    fn parse(s: &str) -> Option<Self> {
        match s {
            "x86_64" | "x86-64" | "amd64" | "x64" => Some(Self::X86_64),
            "aarch64" | "arm64" => Some(Self::Aarch64),
            "riscv64" | "rv64" | "risc-v" => Some(Self::Riscv64),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
            Self::Riscv64 => "riscv64",
        }
    }

    fn uefi_target(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64-unknown-uefi",
            Self::Aarch64 => "aarch64-unknown-uefi",
            Self::Riscv64 => "riscv64imac-unknown-none-elf",
        }
    }

    fn efi_name(self) -> &'static str {
        match self {
            Self::X86_64 => "BOOTX64.EFI",
            Self::Aarch64 => "BOOTAA64.EFI",
            Self::Riscv64 => "BOOTRISCV64.EFI",
        }
    }

    fn firmware(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::X86_64 => &[
                (
                    "/usr/share/edk2/x64/OVMF_CODE.4m.fd",
                    "/usr/share/edk2/x64/OVMF_VARS.4m.fd",
                ),
                ("/usr/share/OVMF/OVMF_CODE_4M.fd", "/usr/share/OVMF/OVMF_VARS_4M.fd"),
                ("/usr/share/OVMF/OVMF_CODE.fd", "/usr/share/OVMF/OVMF_VARS.fd"),
            ],
            Self::Aarch64 => &[
                (
                    "/usr/share/edk2/aarch64/QEMU_EFI.fd",
                    "/usr/share/edk2/aarch64/QEMU_VARS.fd",
                ),
                ("/usr/share/AAVMF/AAVMF_CODE.fd", "/usr/share/AAVMF/AAVMF_VARS.fd"),
            ],
            Self::Riscv64 => &[
                (
                    "/usr/share/edk2/riscv64/RISCV_VIRT_CODE.fd",
                    "/usr/share/edk2/riscv64/RISCV_VIRT_VARS.fd",
                ),
                (
                    "/usr/share/qemu-efi-riscv64/RISCV_VIRT_CODE.fd",
                    "/usr/share/qemu-efi-riscv64/RISCV_VIRT_VARS.fd",
                ),
            ],
        }
    }

    fn target(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64-unknown-none",
            Self::Aarch64 => "aarch64-unknown-none-softfloat",
            Self::Riscv64 => "riscv64imac-unknown-none-elf",
        }
    }

    fn kernel_target(self) -> PathBuf {
        match self {
            Self::Aarch64 => root().join("microhx/targets").join(format!("{}.json", self.target())),
            Self::X86_64 | Self::Riscv64 => self.target().into(),
        }
    }
}

#[derive(Clone)]
struct Profile {
    path: PathBuf,
    name: String,
    config: kconfig::Config,
}

impl Profile {
    fn load(arg: &str) -> Result<Self, String> {
        let candidate = if arg.contains('/') || arg.ends_with(".cfg") {
            PathBuf::from(arg)
        } else if !arg.is_empty() && arg.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            root().join("microhx").join("config").join(format!("{arg}.cfg"))
        } else {
            return Err(format!("bad config name `{arg}`"));
        };
        let path = candidate
            .canonicalize()
            .map_err(|e| format!("config {}: {e}", candidate.display()))?;
        let text = std::fs::read_to_string(&path).map_err(|e| format!("config {}: {e}", path.display()))?;
        let config = kconfig::Config::parse(&text).map_err(|e| format!("config {}: {e}", path.display()))?;
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(Self { path, name, config })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Boot {
    Direct,
    Hxboot,
    Bios,
    Iso(IsoStart),
    Installed(Firmware),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct IsoStart {
    firmware: Firmware,
    medium: Medium,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Firmware {
    Uefi,
    Bios,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Medium {
    Disc,
    Stick,
}

impl Boot {
    fn parse(name: &str) -> Option<Self> {
        let iso = |firmware, medium| Self::Iso(IsoStart { firmware, medium });
        Some(match name {
            "direct" => Self::Direct,
            "hxboot" => Self::Hxboot,
            "bios" => Self::Bios,
            "installed" => Self::Installed(Firmware::Uefi),
            "iso" => iso(Firmware::Uefi, Medium::Disc),
            "iso-usb" => iso(Firmware::Uefi, Medium::Stick),
            "iso-bios" => iso(Firmware::Bios, Medium::Disc),
            "iso-bios-usb" => iso(Firmware::Bios, Medium::Stick),
            _ => return None,
        })
    }

    fn needs_bios(self) -> bool {
        match self {
            Self::Bios => true,
            Self::Iso(start) => start.firmware == Firmware::Bios,
            Self::Installed(firmware) => firmware == Firmware::Bios,
            _ => false,
        }
    }

    fn uses_uefi(self) -> bool {
        self != Self::Direct && !self.needs_bios()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiskBus {
    Virtio,
    Nvme,
    Sata,
}

impl DiskBus {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "virtio" => Self::Virtio,
            "nvme" => Self::Nvme,
            "sata" => Self::Sata,
            _ => return None,
        })
    }

    fn devices(self, drive: &str) -> Vec<String> {
        match self {
            Self::Virtio => vec![format!("virtio-blk-pci,drive={drive}")],
            Self::Nvme => vec![format!("nvme,drive={drive},serial=hamix")],
            Self::Sata => vec!["ich9-ahci,id=sata".into(), format!("ide-hd,bus=sata.0,drive={drive}")],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SoundCard {
    Virtio,
    Hda,
}

impl SoundCard {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "virtio" => Self::Virtio,
            "hda" => Self::Hda,
            _ => return None,
        })
    }

    fn devices(self) -> &'static [&'static str] {
        match self {
            Self::Virtio => &["virtio-sound-pci,audiodev=snd0"],
            Self::Hda => &["ich9-intel-hda,id=hda", "hda-duplex,bus=hda.0,audiodev=snd0"],
        }
    }

    fn greeting(self) -> &'static str {
        match self {
            Self::Virtio => "hxaudio: virtio-sound at ",
            Self::Hda => "hxaudio: Intel HD Audio at ",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UsbBus {
    Xhci,
    Ehci,
    Ohci,
}

impl UsbBus {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "xhci" => Self::Xhci,
            "ehci" => Self::Ehci,
            "ohci" => Self::Ohci,
            _ => return None,
        })
    }

    fn device(self) -> &'static str {
        match self {
            Self::Xhci => "qemu-xhci,id=usb",
            Self::Ehci => "usb-ehci,id=usb",
            Self::Ohci => "pci-ohci,id=usb,num-ports=6",
        }
    }

    fn announced(self) -> &'static str {
        match self {
            Self::Xhci => "xHCI with",
            Self::Ehci => "EHCI with",
            Self::Ohci => "OHCI with",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NetCard {
    Virtio,
    E1000,
    E1000e,
    Igb,
    Radio,
}

impl NetCard {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "virtio" => Self::Virtio,
            "e1000" => Self::E1000,
            "e1000e" => Self::E1000e,
            "igb" => Self::Igb,
            "radio" => Self::Radio,
            _ => return None,
        })
    }

    fn device(self) -> &'static str {
        match self {
            Self::Virtio | Self::Radio => "virtio-net-pci",
            Self::E1000 => "e1000",
            Self::E1000e => "e1000e",
            Self::Igb => "igb",
        }
    }

    fn announced(self) -> &'static str {
        match self {
            Self::Virtio => "hxnet: virtio-net at ",
            Self::Radio => "hxnet: radio model at ",
            Self::E1000 => "hxnet: intel e1000 at ",
            Self::E1000e => "hxnet: intel e1000e at ",
            Self::Igb => "hxnet: intel igb at ",
        }
    }

    const fn features(self) -> &'static [&'static str] {
        match self {
            Self::Radio => &[radio::FEATURE],
            _ => &[],
        }
    }

    fn devices(self, netdev: &str) -> Vec<String> {
        let device = self.device();
        match self {
            Self::Virtio | Self::E1000 | Self::Radio => vec![format!("{device},netdev={netdev}")],
            Self::E1000e | Self::Igb => vec![
                "pcie-root-port,id=netport,chassis=9".into(),
                format!("{device},netdev={netdev},bus=netport"),
            ],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Iommu {
    Auto,
    None,
    Intel,
    Amd,
    Smmu,
    Riscv,
}

impl Iommu {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "none" => Self::None,
            "intel" => Self::Intel,
            "amd" => Self::Amd,
            "smmuv3" => Self::Smmu,
            "riscv" => Self::Riscv,
            _ => return None,
        })
    }

    fn resolve(self, arch: Arch, smp: u32, testing: bool, cpu: ArmCpu) -> Self {
        match (self, arch) {
            (Self::Auto, Arch::Aarch64) if cpu == ArmCpu::CortexA53 => Self::None,
            (Self::Auto, _) if !testing => Self::None,
            (Self::Auto, Arch::X86_64) if smp == 1 => Self::Intel,
            (Self::Auto, Arch::X86_64) => Self::Amd,
            (Self::Auto, Arch::Aarch64) if smp > 1 => Self::Smmu,
            (Self::Auto, Arch::Riscv64) if smp > 1 => Self::Riscv,
            (Self::Auto, _) => Self::None,
            (i, _) => i,
        }
    }

    fn for_system(self, arch: Arch) -> Self {
        match (self, arch) {
            (Self::Auto, Arch::X86_64) => Self::Intel,
            (Self::Auto, Arch::Aarch64) => Self::Smmu,
            (Self::Auto, Arch::Riscv64) => Self::None,
            (chosen, _) => chosen,
        }
    }

    fn is_present(self) -> bool {
        !matches!(self, Self::Auto | Self::None)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Auto | Self::None => "",
            Self::Intel => " intel-iommu",
            Self::Amd => " amd-iommu",
            Self::Smmu => " smmuv3",
            Self::Riscv => " riscv-iommu",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArmCpu {
    Max,
    CortexA53,
}

impl ArmCpu {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "max" => Some(Self::Max),
            "cortex-a53" => Some(Self::CortexA53),
            _ => None,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Max => "max",
            Self::CortexA53 => "cortex-a53",
        }
    }

    const fn interrupts(self, needs_messages: bool) -> &'static str {
        match (self, needs_messages) {
            (Self::CortexA53, _) => ",gic-version=2",
            (Self::Max, true) => ",gic-version=3",
            (Self::Max, false) => "",
        }
    }
}

#[derive(Clone)]
struct Options {
    single_screen: bool,
    needs_messages: bool,
    arch: Arch,
    board: Board,
    profile: Profile,
    boot: Boot,
    acpi: bool,
    cmdline: String,
    release: bool,
    smp: u32,
    memory: String,
    gdb: bool,
    gdbstub: bool,
    chainload: bool,
    menu_timeout: u32,
    iommu: Iommu,
    disk: DiskBus,
    sound: SoundCard,
    net: NetCard,
    usb: UsbBus,
    ps2_only: bool,
    desktop_only: bool,
    parts: Vec<system::Part>,
    kvm: bool,
    cpu: ArmCpu,
    serial_only: bool,
    first_start: bool,
    encrypted: bool,
    disk_secret: Option<String>,
    u_boot: Option<PathBuf>,
    ports: bool,
    system: bool,
    desktop: bool,
    graphics: bool,
    commands: Vec<String>,
    pages: Vec<String>,
    extra: Vec<String>,
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

fn cargo() -> Command {
    let mut cmd = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    cmd.current_dir(root());
    cmd
}

fn cargo_target(subcommand: &str, arch: Arch, profile: &Profile) -> Command {
    let mut cmd = cargo();
    cmd.env("RUSTC_BOOTSTRAP", "1")
        .env(kconfig::ENV, &profile.path)
        .args([subcommand, "-Zjson-target-spec", "--target"])
        .arg(arch.kernel_target())
        .args([
            "-Zbuild-std=core,compiler_builtins",
            "-Zbuild-std-features=compiler-builtins-mem",
        ]);
    cmd
}

fn kvm_usable() -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .is_ok()
}

fn cargo_build(opts: &Options, package: &str) -> Result<PathBuf, String> {
    let mut cmd = cargo_target("build", opts.arch, &opts.profile);
    cmd.args(["-p", package]);
    if opts.profile.config.coverage && package == "microhx" {
        cmd.arg("--config").arg(format!(
            "target.{}.rustflags=[\"-Cpasses=sancov-module\", \"-Cllvm-args=-sanitizer-coverage-level=3\", \"-Cllvm-args=-sanitizer-coverage-inline-bool-flag\"]",
            opts.arch.target()
        ));
    }
    if package == "microhx" && opts.board == Board::OrangePiZero2W {
        cmd.args(["--features", "orangepi-zero2w"]);
    }
    if opts.release {
        cmd.arg("--release");
    }
    let status = cmd.status().map_err(|e| format!("cargo: {e}"))?;
    if !status.success() {
        return Err(format!("building {package} for {} failed", opts.arch.name()));
    }
    let profile = if opts.release { "release" } else { "debug" };
    Ok(root()
        .join("target")
        .join(opts.arch.target())
        .join(profile)
        .join(package))
}

fn objcopy_binary(elf: &Path) -> Result<PathBuf, String> {
    let out = elf.with_extension("bin");
    let status = Command::new("llvm-objcopy")
        .args(["-O", "binary"])
        .arg(elf)
        .arg(&out)
        .status()
        .map_err(|e| format!("llvm-objcopy: {e}"))?;
    if !status.success() {
        return Err("llvm-objcopy failed".into());
    }
    Ok(out)
}

struct Images {
    elf: PathBuf,
    kernel: PathBuf,
    initrd: Option<PathBuf>,
    esp: Option<PathBuf>,
    disk: Option<PathBuf>,
    other: Option<PathBuf>,
    iso: Option<PathBuf>,
}

fn build_hxboot(opts: &Options) -> Result<PathBuf, String> {
    let target_dir = root().join("target").join("hxboot");
    let mut cmd = cargo();
    cmd.env("RUSTC_BOOTSTRAP", "1")
        .args(["build", "-p", "hxboot", "--target", opts.arch.uefi_target()])
        .arg("--target-dir")
        .arg(&target_dir)
        .args([
            "-Zbuild-std=core,compiler_builtins",
            "-Zbuild-std-features=compiler-builtins-mem",
        ]);
    if opts.board == Board::OrangePiZero2W {
        cmd.args(["--features", "orangepi-zero2w"]);
    }
    if opts.arch == Arch::Riscv64 {
        cmd.env(
            "CARGO_ENCODED_RUSTFLAGS",
            "-Crelocation-model=pie\x1f-Cforce-frame-pointers=yes",
        );
    }
    if opts.release {
        cmd.arg("--release");
    }
    let status = cmd.status().map_err(|e| format!("cargo: {e}"))?;
    if !status.success() {
        return Err(format!("building hxboot for {} failed", opts.arch.name()));
    }
    let dir = target_dir
        .join(opts.arch.uefi_target())
        .join(if opts.release { "release" } else { "debug" });
    if opts.arch != Arch::Riscv64 {
        return Ok(dir.join("hxboot.efi"));
    }
    let elf = std::fs::read(dir.join("hxboot")).map_err(|e| format!("hxboot: {e}"))?;
    let efi = pe::elf_to_efi(&elf).map_err(|e| format!("hxboot ELF to PE: {e}"))?;
    let out = dir.join("hxboot.efi");
    std::fs::write(&out, efi).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(out)
}

const ISO_MENU_SECONDS: u32 = 5;
const SPLASH_MODES: [&str; 3] = ["console", "logo", "mixed"];
const BIOS_TARGET: &str = "x86_64-unknown-none";
const PARTITION_START: u64 = 2048;
const SECTOR: u64 = 512;

fn hxboot_bios_cargo(subcommand: &str, release: bool) -> Command {
    let mut cmd = cargo();
    cmd.env("RUSTC_BOOTSTRAP", "1")
        .env(
            "CARGO_ENCODED_RUSTFLAGS",
            "-Crelocation-model=static\x1f-Ccode-model=small",
        )
        .args([
            subcommand,
            "-p",
            "hxboot",
            "--bin",
            "hxboot-bios",
            "--features",
            "bios",
            "--target",
            BIOS_TARGET,
        ])
        .arg("--target-dir")
        .arg(root().join("target").join("hxboot"))
        .args([
            "-Zbuild-std=core,compiler_builtins",
            "-Zbuild-std-features=compiler-builtins-mem",
        ]);
    if release {
        cmd.arg("--release");
    }
    cmd
}

fn build_hxboot_bios(opts: &Options) -> Result<PathBuf, String> {
    let status = hxboot_bios_cargo("build", opts.release)
        .status()
        .map_err(|e| format!("cargo: {e}"))?;
    if !status.success() {
        return Err("building hxboot for BIOS failed".into());
    }
    let elf = root()
        .join("target")
        .join("hxboot")
        .join(BIOS_TARGET)
        .join(if opts.release { "release" } else { "debug" })
        .join("hxboot-bios");
    let out = elf.with_extension("bin");
    let mut cmd = Command::new("llvm-objcopy");
    cmd.args(["-O", "binary"]);
    for s in [".stage1", ".entry16", ".text", ".rodata", ".data"] {
        cmd.arg(format!("--only-section={s}"));
    }
    let status = cmd
        .arg(&elf)
        .arg(&out)
        .status()
        .map_err(|e| format!("llvm-objcopy: {e}"))?;
    if !status.success() {
        return Err("llvm-objcopy failed for hxboot-bios".into());
    }
    Ok(out)
}

fn run_tool(cmd: &mut Command) -> Result<(), String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let out = cmd
        .output()
        .map_err(|e| format!("{name}: {e} (install dosfstools and mtools)"))?;
    if !out.status.success() {
        return Err(format!(
            "{name} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir).map_or(0, |entries| {
        entries
            .flatten()
            .map(|e| match e.metadata() {
                Ok(m) if m.is_dir() => dir_size(&e.path()),
                Ok(m) => m.len(),
                Err(_) => 0,
            })
            .sum()
    })
}

fn prepare_bios_disk(root_dir: &Path, loader: &Path) -> Result<PathBuf, String> {
    let code = std::fs::read(loader).map_err(|e| format!("{}: {e}", loader.display()))?;
    let gap = ((PARTITION_START - 1) * SECTOR) as usize;
    if code.len() < SECTOR as usize || code.len() - SECTOR as usize > gap {
        return Err(format!(
            "hxboot-bios is {} bytes, it must fit the first MiB",
            code.len()
        ));
    }
    if code[440..SECTOR as usize].iter().any(|&b| b != 0) {
        return Err("hxboot-bios stage 1 overlaps the partition table".into());
    }
    let mib = (dir_size(root_dir) * 2 / (1 << 20) + 34).next_multiple_of(16);
    let total = mib * (1 << 20) / SECTOR;
    let sectors = total - PARTITION_START;
    let mut mbr = vec![0u8; SECTOR as usize];
    mbr[..440].copy_from_slice(&code[..440]);
    mbr[440..444].copy_from_slice(&0x4858_4f53u32.to_le_bytes());
    let entry = &mut mbr[446..462];
    entry[0] = 0x80;
    entry[1..4].copy_from_slice(&[0xfe, 0xff, 0xff]);
    let fat16 = std::env::var("MICROHX_BIOS_FAT").is_ok_and(|v| v == "16");
    entry[4] = if fat16 { 0x0e } else { 0x0c };
    entry[5..8].copy_from_slice(&[0xfe, 0xff, 0xff]);
    entry[8..12].copy_from_slice(&(PARTITION_START as u32).to_le_bytes());
    entry[12..16].copy_from_slice(&(sectors as u32).to_le_bytes());
    mbr[510] = 0x55;
    mbr[511] = 0xaa;
    let image = root_dir.with_extension("img");
    let mut bytes = mbr;
    bytes.extend_from_slice(&code[SECTOR as usize..]);
    let file = std::fs::File::create(&image).map_err(|e| format!("{}: {e}", image.display()))?;
    file.set_len(total * SECTOR)
        .map_err(|e| format!("{}: {e}", image.display()))?;
    drop(file);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .open(&image)
        .map_err(|e| format!("{}: {e}", image.display()))?;
    std::io::Write::write_all(&mut f, &bytes).map_err(|e| format!("{}: {e}", image.display()))?;
    drop(f);
    run_tool(
        Command::new("mkfs.fat")
            .args(if fat16 {
                ["-F", "16", "-s", "4", "-n", "HAMIXOS"]
            } else {
                ["-F", "32", "-s", "1", "-n", "HAMIXOS"]
            })
            .arg(format!("--offset={PARTITION_START}"))
            .arg(&image)
            .arg((sectors / 2).to_string()),
    )?;
    let at = format!("{}@@{}", image.display(), PARTITION_START * SECTOR);
    run_tool(
        Command::new("mcopy")
            .env("MTOOLS_SKIP_CHECK", "1")
            .args(["-s", "-i", &at])
            .arg(root_dir.join("boot"))
            .arg("::/"),
    )?;
    Ok(image)
}

const ISO_FAT_RESERVE_MIB: u64 = 4;
const FAT32_LEAST_CLUSTERS: u64 = 66_000;
const FAT32_LARGEST_CLUSTER: u64 = 8;

fn fat_image(files: &Path) -> Result<PathBuf, String> {
    let image = files.with_extension("img");
    let mib = 1 << 20;
    let needed = dir_size(files) / mib * 101 / 100 + ISO_FAT_RESERVE_MIB;
    let sectors = (needed * mib / SECTOR).max(FAT32_LEAST_CLUSTERS + ISO_FAT_RESERVE_MIB * mib / SECTOR);
    let mut cluster = FAT32_LARGEST_CLUSTER;
    while cluster > 1 && sectors / cluster < FAT32_LEAST_CLUSTERS {
        cluster /= 2;
    }
    std::fs::File::create(&image)
        .and_then(|file| file.set_len(sectors * SECTOR))
        .map_err(|e| format!("{}: {e}", image.display()))?;
    run_tool(
        Command::new("mkfs.fat")
            .args(["-F", "32", "-n", "HAMIXOS", "-s", &cluster.to_string()])
            .arg(&image),
    )?;
    let mut copy = Command::new("mcopy");
    copy.env("MTOOLS_SKIP_CHECK", "1").args(["-s", "-i"]).arg(&image);
    let entries = std::fs::read_dir(files).map_err(|e| format!("{}: {e}", files.display()))?;
    copy.args(entries.flatten().map(|entry| entry.path()));
    run_tool(copy.arg("::/"))?;
    Ok(image)
}

fn prepare_iso(opts: &Options, kernel: &Path, initrd: Option<&Path>) -> Result<PathBuf, String> {
    let bios = match opts.arch {
        Arch::X86_64 => {
            let loader = build_hxboot_bios(opts)?;
            Some(std::fs::read(&loader).map_err(|e| format!("{}: {e}", loader.display()))?)
        }
        _ => None,
    };
    let files = prepare_esp(opts, kernel, initrd, &build_hxboot(opts)?)?;
    let image = fat_image(&files)?;
    let out = root().join("target/iso");
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let iso = out.join(format!(
        "hamixos-{}-{}.iso",
        env!("CARGO_PKG_VERSION"),
        opts.arch.name()
    ));
    iso::write(&iso, &image, bios.as_deref())?;
    std::fs::remove_file(&image).map_err(|e| format!("{}: {e}", image.display()))?;
    Ok(iso)
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::copy(from, to)
        .map(|_| ())
        .map_err(|e| format!("copy {} -> {}: {e}", from.display(), to.display()))
}

fn fresh_dir(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

fn write_file(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

fn module_line(initrd: Option<&Path>) -> &'static str {
    if initrd.is_some() { "module /boot/initrd\n" } else { "" }
}

fn root_task(cmdline: &str) -> Option<&str> {
    cmdline
        .split_ascii_whitespace()
        .find_map(|a| a.strip_prefix("roottask="))
}

fn entry_name(cmdline: &str) -> String {
    match root_task(cmdline) {
        None => "HamixOS".to_string(),
        Some(cpio::SELFTEST_PATH) => "MicroHX self test".to_string(),
        Some(program) => format!("MicroHX test: {program}"),
    }
}

fn chain_config(opts: &Options, initrd: Option<&Path>) -> String {
    format!(
        "title HamixOS (chainloaded)\nautodetect off\nentry {}\nkernel /boot/microhx {}\n{}",
        entry_name(&opts.cmdline),
        opts.cmdline,
        module_line(initrd)
    )
}

fn copy_system(dir: &Path, kernel: &Path, initrd: Option<&Path>) -> Result<PathBuf, String> {
    let boot = dir.join("boot");
    std::fs::create_dir_all(&boot).map_err(|e| format!("{}: {e}", boot.display()))?;
    copy(kernel, &boot.join("microhx"))?;
    if let Some(initrd) = initrd {
        copy(initrd, &boot.join("initrd"))?;
    }
    Ok(boot)
}

fn prepare_esp(opts: &Options, kernel: &Path, initrd: Option<&Path>, loader: &Path) -> Result<PathBuf, String> {
    let esp = root().join("target").join("esp").join(match opts.boot {
        Boot::Bios => "bios".to_string(),
        Boot::Iso(_) => format!("{}-iso", opts.arch.name()),
        _ => opts.arch.name().to_string(),
    });
    fresh_dir(&esp)?;
    let boot = copy_system(&esp, kernel, initrd)?;
    if opts.boot != Boot::Bios {
        let efi_boot = esp.join("EFI").join("BOOT");
        std::fs::create_dir_all(&efi_boot).map_err(|e| format!("{}: {e}", efi_boot.display()))?;
        copy(loader, &efi_boot.join(opts.arch.efi_name()))?;
    }
    let module = module_line(initrd);
    let default = match (opts.chainload, opts.boot) {
        (false, _) => "0",
        (true, Boot::Bios) => "Disk hd1",
        (true, _) => "Windows Boot Manager",
    };
    let mut cfg = format!("title HamixOS\ntimeout {}\ndefault {default}\n", opts.menu_timeout);
    if matches!(opts.boot, Boot::Iso(_)) {
        cfg.push_str("autodetect off\n");
    }
    let name = entry_name(&opts.cmdline);
    for (suffix, extra, last) in [("", "", ""), (" (debug log)", "loglevel=debug ", " splash=console")] {
        cfg.push_str(&format!(
            "entry {name}{suffix}\nkernel /boot/microhx {extra}{}{last}\n{module}",
            opts.cmdline
        ));
    }
    if initrd.is_some() && root_task(&opts.cmdline).is_none() {
        cfg.push_str(&format!(
            "entry {}\nkernel /boot/microhx {}\n{module}",
            entry_name(&with_selftest_root("")),
            with_selftest_root("")
        ));
    }
    if matches!(opts.boot, Boot::Iso(_)) && root_task(&opts.cmdline).is_none() {
        cfg.push_str(&format!(
            "entry {name} (without IOMMU protection)\nkernel /boot/microhx {} iommu=off\n{module}",
            opts.cmdline
        ));
    }
    if opts.boot == Boot::Hxboot {
        cfg.push_str(&format!(
            "entry hxboot (chainload)\nefi /EFI/BOOT/{} config=/boot/chain.cfg\n",
            opts.arch.efi_name()
        ));
    }
    write_file(&boot.join("chain.cfg"), &chain_config(opts, initrd))?;
    write_file(&boot.join("hxboot.cfg"), &cfg)?;
    Ok(esp)
}

fn prepare_other(opts: &Options, kernel: &Path, initrd: Option<&Path>, loader: &Path) -> Result<PathBuf, String> {
    let dir = root().join("target").join("esp").join(match opts.boot {
        Boot::Bios => "bios-other".to_string(),
        _ => format!("{}-other", opts.arch.name()),
    });
    fresh_dir(&dir)?;
    let boot = copy_system(&dir, kernel, initrd)?;
    if opts.boot != Boot::Bios {
        let ms = dir.join("EFI").join("Microsoft").join("Boot");
        std::fs::create_dir_all(&ms).map_err(|e| format!("{}: {e}", ms.display()))?;
        copy(loader, &ms.join("bootmgfw.efi"))?;
    }
    write_file(&boot.join("hxboot.cfg"), &chain_config(opts, initrd))?;
    Ok(dir)
}

fn firmware(arch: Arch) -> Result<(PathBuf, PathBuf), String> {
    if let (Ok(code), Ok(vars)) = (std::env::var("MICROHX_EFI_CODE"), std::env::var("MICROHX_EFI_VARS")) {
        return Ok((code.into(), vars.into()));
    }
    arch.firmware()
        .iter()
        .map(|&(c, v)| (PathBuf::from(c), PathBuf::from(v)))
        .find(|(c, v)| c.exists() && v.exists())
        .ok_or_else(|| {
            format!(
                "no UEFI firmware for {} (install edk2 or set MICROHX_EFI_CODE and MICROHX_EFI_VARS)",
                arch.name()
            )
        })
}

struct BuiltInitrd {
    arch: Arch,
    net: NetCard,
    board: Board,
    release: bool,
    system: bool,
    desktop: bool,
    path: PathBuf,
}

const PORTS_PREFIX: &str = "usr/local/";

static BUILT_INITRDS: Mutex<Vec<BuiltInitrd>> = Mutex::new(Vec::new());

fn selftest_initrd(opts: &Options) -> Result<PathBuf, String> {
    let mut built = BUILT_INITRDS.lock().map_err(|_| "initrd cache poisoned".to_string())?;
    let same = |b: &&BuiltInitrd| {
        b.arch == opts.arch
            && b.board == opts.board
            && b.net.features() == opts.net.features()
            && b.release == opts.release
            && b.system == opts.system
            && b.desktop == opts.desktop
    };
    if let Some(b) = built.iter().find(same) {
        return Ok(b.path.clone());
    }
    let mut programs = userland::build(opts.arch, opts.board, opts.net.features(), opts.release)?;
    programs.retain(|(path, _)| opts.system || !path.starts_with(PORTS_PREFIX));
    let init_config = match (opts.system, opts.desktop) {
        (true, true) => format!("{}{}", userland::SYSTEM_INIT_CONFIG, userland::DESKTOP_INIT_CONFIG),
        (true, false) => userland::SYSTEM_INIT_CONFIG.to_string(),
        (false, _) => userland::TEST_INIT_CONFIG.to_string(),
    };
    let path = cpio::selftest_initrd(&cargo_build(opts, "microhx-selftest")?, &programs, &init_config)?;
    built.retain(|b| b.path != path);
    built.push(BuiltInitrd {
        arch: opts.arch,
        board: opts.board,
        release: opts.release,
        system: opts.system,
        desktop: opts.desktop,
        net: opts.net,
        path: path.clone(),
    });
    Ok(path)
}

fn build_kernel(opts: &Options) -> Result<PathBuf, String> {
    kernel_image(opts.arch, cargo_build(opts, "microhx")?)
}

fn kernel_image(arch: Arch, elf: PathBuf) -> Result<PathBuf, String> {
    match arch {
        Arch::X86_64 => Ok(elf),
        Arch::Aarch64 | Arch::Riscv64 => objcopy_binary(&elf),
    }
}

fn build(opts: &Options, with_selftest: bool) -> Result<Images, String> {
    if opts.boot.needs_bios() && opts.arch != Arch::X86_64 {
        return Err("booting through BIOS is only for x86_64".into());
    }
    let elf = cargo_build(opts, "microhx")?;
    let kernel = kernel_image(opts.arch, elf.clone())?;
    let initrd = match with_selftest {
        true => Some(selftest_initrd(opts)?),
        false => None,
    };
    let mut iso = None;
    let (esp, disk, other) = match opts.boot {
        Boot::Direct => (None, None, None),
        Boot::Installed(_) => (None, Some(system::installed_volume(opts.arch)), None),
        Boot::Hxboot => {
            let loader = build_hxboot(opts)?;
            let esp = prepare_esp(opts, &kernel, initrd.as_deref(), &loader)?;
            let other = match opts.chainload {
                true => Some(prepare_other(opts, &kernel, initrd.as_deref(), &loader)?),
                false => None,
            };
            (Some(esp), None, other)
        }
        Boot::Bios => {
            let loader = build_hxboot_bios(opts)?;
            let files = prepare_esp(opts, &kernel, initrd.as_deref(), &loader)?;
            let other = match opts.chainload {
                true => {
                    let dir = prepare_other(opts, &kernel, initrd.as_deref(), &loader)?;
                    Some(prepare_bios_disk(&dir, &loader)?)
                }
                false => None,
            };
            (None, Some(prepare_bios_disk(&files, &loader)?), other)
        }
        Boot::Iso(_) => {
            let initrd = match (&initrd, opts.system) {
                (Some(initrd), true) => Some(builder::with_installer(opts, &kernel, initrd)?),
                _ => initrd.clone(),
            };
            iso = Some(prepare_iso(opts, &kernel, initrd.as_deref())?);
            (None, None, None)
        }
    };
    Ok(Images {
        elf,
        kernel,
        initrd,
        esp,
        disk,
        other,
        iso,
    })
}

fn host_audio() -> String {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let has = |name: &str| runtime.as_ref().is_some_and(|dir| dir.join(name).exists());
    let driver = match (has("pipewire-0"), has("pulse/native")) {
        (true, _) => "pipewire",
        (_, true) => "pa",
        _ => "none",
    };
    format!("{driver},id=snd0")
}

const TEST_MEMORY: &str = "512M";
const RISCV_TEST_MEMORY: &str = "1G";
const SYSTEM_MEMORY: &str = "1G";
const SYSTEM_MEMORY_WITH_PORTS: &str = "2G";

fn add_firmware(cmd: &mut Command, opts: &Options, vars_copy: &Path) -> Result<(), String> {
    let arch = opts.arch;
    if let Some(u_boot) = &opts.u_boot {
        cmd.arg("-bios").arg(u_boot);
        return Ok(());
    }
    let (code, vars) = firmware(arch)?;
    copy(&vars, vars_copy)?;
    let mut code_arg = std::ffi::OsString::from("if=pflash,format=raw,unit=0,readonly=on,file=");
    code_arg.push(&code);
    let mut vars_arg = std::ffi::OsString::from("if=pflash,format=raw,unit=1,file=");
    vars_arg.push(vars_copy);
    cmd.arg("-drive").arg(code_arg).arg("-drive").arg(vars_arg);
    if arch != Arch::X86_64 && !opts.serial_only {
        cmd.args(["-device", "ramfb"]);
    }
    Ok(())
}

fn add_iso(cmd: &mut Command, opts: &Options, start: IsoStart, iso: &Path) -> Result<(), String> {
    if start.firmware == Firmware::Uefi {
        add_firmware(cmd, opts, &root().join("target/esp/iso.vars.fd"))?;
    }
    let mut drive = std::ffi::OsString::from("if=none,id=iso,format=raw,readonly=on,file=");
    drive.push(iso);
    cmd.arg("-drive").arg(drive);
    match start.medium {
        Medium::Disc => cmd
            .args(["-device", "virtio-scsi-pci,id=discs"])
            .args(["-device", "scsi-cd,bus=discs.0,drive=iso,bootindex=0"]),
        Medium::Stick if opts.system => cmd.args(["-device", "usb-storage,bus=usb.0,drive=iso,bootindex=0"]),
        Medium::Stick => cmd.args(["-device", "virtio-blk-pci,drive=iso,bootindex=0"]),
    };
    Ok(())
}

const TRANSITIONAL_DEVICES: [&str; 3] = ["virtio-blk-pci", "virtio-net-pci", "virtio-scsi-pci"];

fn qemu_command(opts: &Options, images: &Images) -> Result<Command, String> {
    let firmware_acpi = if opts.boot.uses_uefi() && !opts.acpi {
        ",acpi=off"
    } else {
        ""
    };
    let mut cmd = match opts.arch {
        Arch::X86_64 => {
            let mut c = Command::new("qemu-system-x86_64");
            match opts.kvm {
                true => c.args(["-machine", "q35", "-accel", "kvm", "-cpu", "host"]),
                false => c.args(["-machine", "q35", "-cpu", "max"]),
            };
            match opts.iommu {
                Iommu::Intel => {
                    c.args(["-device", "intel-iommu,intremap=off"]);
                }
                Iommu::Amd => {
                    c.args(["-device", "amd-iommu,dma-remap=on"]);
                }
                _ => {}
            }
            c
        }
        Arch::Aarch64 => {
            let mut c = Command::new("qemu-system-aarch64");
            let smmu = if opts.iommu == Iommu::Smmu { ",iommu=smmuv3" } else { "" };
            let interrupts = opts.cpu.interrupts(opts.system || opts.needs_messages);
            c.args([
                "-machine",
                &format!("virt,virtualization=on{firmware_acpi}{smmu}{interrupts}"),
                "-cpu",
                opts.cpu.name(),
            ]);
            c
        }
        Arch::Riscv64 => {
            let mut c = Command::new("qemu-system-riscv64");
            c.args([
                "-machine",
                &format!(
                    "virt{firmware_acpi}{}{}",
                    if opts.iommu == Iommu::Riscv {
                        ",iommu-sys=on"
                    } else {
                        ""
                    },
                    if opts.system { ",aia=aplic-imsic" } else { "" }
                ),
                "-cpu",
                "rv64,v=true,zkr=true",
                "-bios",
                "default",
            ]);
            c
        }
    };
    if opts.system && opts.iommu.is_present() {
        for device in TRANSITIONAL_DEVICES {
            cmd.args(["-global", &format!("{device}.disable-legacy=on")]);
        }
        cmd.args(["-global", "virtio-device.iommu_platform=on"]);
    }
    let memory = match (opts.memory.as_str(), opts.system) {
        ("", true) => SYSTEM_MEMORY,
        ("", false) if opts.arch == Arch::Riscv64 => RISCV_TEST_MEMORY,
        ("", false) => TEST_MEMORY,
        (given, _) => given,
    };
    cmd.args(["-m", memory, "-smp", &opts.smp.to_string(), "-no-reboot"]);
    match opts.graphics {
        true => cmd.args(["-serial", "mon:stdio"]),
        false => cmd.arg("-nographic"),
    };
    if opts.system {
        cmd.args(["-device", opts.usb.device()]);
        if !opts.ps2_only && !opts.serial_only {
            cmd.args(["-device", "virtio-keyboard-pci"]);
            cmd.args(["-device", "virtio-tablet-pci,id=tablet"]);
            cmd.args(["-device", "usb-kbd,bus=usb.0,id=ukbd"]);
        }
    }
    match &images.esp {
        None if images.disk.is_some() => {
            if opts.boot == Boot::Installed(Firmware::Uefi) {
                add_firmware(&mut cmd, opts, &root().join("target/system/installed.vars.fd"))?;
            }
            for image in images.disk.iter().chain(images.other.iter()) {
                let mut drive = std::ffi::OsString::from("format=raw,file=");
                drive.push(image);
                if matches!(opts.boot, Boot::Installed(_)) {
                    drive.push(",if=none,id=installed");
                    cmd.args(["-device", "virtio-blk-pci,drive=installed,bootindex=0"]);
                }
                cmd.arg("-drive").arg(drive);
            }
        }
        None if images.iso.is_some() => {
            if let (Some(iso), Boot::Iso(start)) = (&images.iso, opts.boot) {
                add_iso(&mut cmd, opts, start, iso)?;
            }
        }
        None => {
            cmd.arg("-kernel").arg(&images.kernel);
            if let Some(initrd) = &images.initrd {
                cmd.arg("-initrd").arg(initrd);
            }
            if !opts.cmdline.is_empty() {
                cmd.arg("-append").arg(&opts.cmdline);
            }
        }
        Some(esp) => {
            add_firmware(&mut cmd, opts, &esp.with_extension("vars.fd"))?;
            let mut disk = std::ffi::OsString::from("if=none,id=esp,format=raw,readonly=on,file=fat:");
            disk.push(esp);
            cmd.arg("-drive")
                .arg(disk)
                .args(["-device", "virtio-blk-pci,drive=esp"])
                .args(["-boot", "menu=on,splash-time=0"]);
            if let Some(other) = &images.other {
                let mut disk = std::ffi::OsString::from("if=none,id=other,format=raw,readonly=on,file=fat:");
                disk.push(other);
                cmd.arg("-drive")
                    .arg(disk)
                    .args(["-device", "virtio-blk-pci,drive=other"]);
            }
        }
    }
    if opts.arch == Arch::X86_64 {
        cmd.args(["-device", "isa-debug-exit,iobase=0xf4,iosize=0x04"]);
    }
    cmd.args(["-device", "edu"]);
    if opts.gdb {
        cmd.args(["-s", "-S"]);
    }
    cmd.args(&opts.extra);
    if opts.system {
        if opts.parts.contains(&system::Part::Power) {
            cmd.arg("-acpitable")
                .arg(format!("sig=SSDT,rev=2,data={}", battery::table()?.display()));
        }
        if !opts.serial_only {
            let card = match opts.single_screen && opts.arch == Arch::X86_64 {
                true => "virtio-vga,id=vgpu",
                false => "virtio-gpu-pci,id=vgpu",
            };
            cmd.args(["-device", card]);
        }
        match opts.net {
            NetCard::Radio => cmd.args(radio::start(opts.arch, "net0")?),
            _ => cmd.args(["-netdev", "user,id=net0"]),
        };
        for device in opts.net.devices("net0") {
            cmd.args(["-device", &device]);
        }
        let mut disk = std::ffi::OsString::from("if=none,id=hxfs,format=raw,file=");
        disk.push(match opts.desktop || opts.graphics {
            true => volume::for_run()?,
            false => system::test_volume(opts.arch),
        });
        cmd.arg("-drive").arg(disk);
        for device in opts.disk.devices("hxfs") {
            cmd.args(["-device", &device]);
        }
        let audio = match opts.desktop {
            true => host_audio(),
            false => format!("wav,id=snd0,path={}", system::recorded_audio(opts.arch).display()),
        };
        cmd.args(["-audiodev", &audio]);
        for device in opts.sound.devices() {
            cmd.args(["-device", device]);
        }
    }
    Ok(cmd)
}

fn run(opts: &Options) -> Result<(), String> {
    let images = build(opts, true)?;
    let status = qemu_command(opts, &images)?
        .status()
        .map_err(|e| format!("qemu: {e}"))?;
    if status.success() || status.code() == Some(33) {
        Ok(())
    } else {
        Err(format!("qemu exited with {status}"))
    }
}

fn with_selftest_root(cmdline: &str) -> String {
    let cmdline = cmdline.trim();
    match cmdline.split_ascii_whitespace().any(|a| a.starts_with("roottask=")) {
        true => cmdline.to_string(),
        false => format!("roottask={} {cmdline}", cpio::SELFTEST_PATH).trim().to_string(),
    }
}

const PASS: &str = "MICROHX-SELFTEST: PASS";
const FAIL: &str = "MICROHX-SELFTEST: FAIL";
const SELFTEST_OUTPUT: &str = "selftest:";
const DEBUG_REJECTED: &str = "faulted with no handler: UnknownSyscall";
const PLATFORM_STOP: &str = "selftest: platform stop";
const STOP_GRACE: Duration = Duration::from_secs(15);

fn passed(log: &str, debug_syscalls: bool) -> bool {
    if debug_syscalls {
        log.contains(PASS)
    } else {
        log.contains(DEBUG_REJECTED)
    }
}

const CONSOLE_LEAK: &str = "selftest: kernel console still active";

fn failed(log: &str, debug_syscalls: bool) -> bool {
    log.contains(FAIL)
        || log.contains("microhx panic")
        || log.contains(CONSOLE_LEAK)
        || (!debug_syscalls && log.contains(SELFTEST_OUTPUT))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Suites {
    Kernel,
    User,
    All,
    One(&'static str),
}

impl Suites {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "kernel" => Some(Self::Kernel),
            "user" => Some(Self::User),
            "all" => Some(Self::All),
            _ => userland::SUITES
                .iter()
                .find(|s| s.name == name)
                .map(|s| Self::One(s.name)),
        }
    }

    fn kernel(self) -> bool {
        matches!(self, Self::Kernel | Self::All)
    }

    fn user(self, suite: &userland::Suite) -> bool {
        match self {
            Self::Kernel => false,
            Self::User | Self::All => true,
            Self::One(name) => suite.name == name,
        }
    }
}

const USER_SUITE_SMP: u32 = 4;

#[derive(Clone, Copy)]
enum Suite {
    Kernel,
    User(&'static userland::Suite),
}

impl Suite {
    fn passed(self, log: &str, debug_syscalls: bool) -> bool {
        match self {
            Self::Kernel => passed(log, debug_syscalls),
            Self::User(s) => s.pass.iter().all(|p| log.contains(p)),
        }
    }

    fn failed(self, log: &str, debug_syscalls: bool) -> bool {
        match self {
            Self::Kernel => failed(log, debug_syscalls),
            Self::User(s) => {
                s.fail.iter().any(|f| log.contains(f))
                    || log.contains("microhx panic")
                    || userland::FAILURES.iter().any(|f| log.contains(f))
            }
        }
    }

    fn stop(self) -> &'static str {
        match self {
            Self::Kernel => PLATFORM_STOP,
            Self::User(s) => s.stop,
        }
    }

    fn stops_itself(self, debug_syscalls: bool) -> bool {
        match self {
            Self::Kernel => debug_syscalls,
            Self::User(_) => true,
        }
    }
}

fn test_one(opts: &Options, suite: Suite) -> Result<(), String> {
    let images = build(opts, true)?;
    let mut child = qemu_command(opts, &images)?
        .stdin(if opts.gdbstub { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("qemu: {e}"))?;
    let mut stdout = child.stdout.take().unwrap();
    let mut stdin = child.stdin.take();
    let mut attached = None;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let debug_syscalls = opts.profile.config.debug_syscalls;
    let budget = if opts.boot == Boot::Direct { 60 } else { 180 };
    let mut deadline = Instant::now() + Duration::from_secs(budget);
    let mut log = String::new();
    let mut failing = false;
    let mut stopping = false;
    let verdict = loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(chunk) => {
                let text = String::from_utf8_lossy(&chunk);
                print!("{text}");
                log.push_str(&text);
                if let Some(mut pipe) = stdin.take_if(|_| log.contains(gdbstub::BANNER)) {
                    match gdbstub::session(&rx, &mut pipe, opts.arch, &images.elf) {
                        Ok(text) => log.push_str(&text),
                        Err(e) => break Err(e),
                    }
                    attached = Some(pipe);
                    deadline = Instant::now() + Duration::from_secs(budget);
                }
                if !failing && suite.failed(&log, debug_syscalls) {
                    failing = true;
                    deadline = Instant::now() + Duration::from_millis(500);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if !failing && suite.passed(&log, debug_syscalls) && !suite.stops_itself(debug_syscalls) {
                    break Ok(());
                }
                if !failing && !stopping && log.contains(suite.stop()) {
                    stopping = true;
                    deadline = Instant::now() + STOP_GRACE;
                }
                if Instant::now() > deadline {
                    break Err(format!(
                        "{}: {}",
                        opts.arch.name(),
                        match (failing, stopping) {
                            (true, _) => "self test failed",
                            (false, true) => "platform control did not stop the machine",
                            (false, false) => "timed out",
                        }
                    ));
                }
            }
            Err(_) => {
                if !failing
                    && suite.passed(&log, debug_syscalls)
                    && (!suite.stops_itself(debug_syscalls) || log.contains(suite.stop()))
                {
                    break Ok(());
                }
                break Err(format!(
                    "{}: {}",
                    opts.arch.name(),
                    if failing {
                        "self test failed"
                    } else {
                        "qemu exited before the self test finished"
                    }
                ));
            }
        }
    };
    drop(attached);
    let _ = child.kill();
    let _ = child.wait();
    verdict
}

const TARGET_PACKAGES: [&str; 5] = [
    "microhx",
    "microhx-abi",
    "microhx-boot",
    "microhx-sys",
    "microhx-selftest",
];

fn run_step(name: &str, cmd: &mut Command) -> Result<(), String> {
    println!("== {name} ==");
    let status = cmd.status().map_err(|e| format!("{name}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{name} failed"))
    }
}

const HOST_LINTED: [&str; 37] = [
    "hxparts",
    "hxinstall-plan",
    "hxip",
    "hxsunxi",
    "hxswap-store",
    "microhx-boot",
    "hxcipher",
    "hxvault",
    "xtask",
    "microhx-model",
    "hxcrypt",
    "hxsign",
    "hxpantry",
    "hxslots",
    "hxmath",
    "hxzone",
    "hxheap",
    "hxmem",
    "hxfs-volume",
    "hxinit-services",
    "hxaml",
    "hxhda",
    "hxhid",
    "hxnic",
    "hxwlan",
    "hxusbhost",
    "hxdraw",
    "hxfont",
    "hxkeymap",
    "nook-ui-framework",
    "hxpci-names",
    "nook-pictures-view",
    "hxregex",
    "hxwayland-wire",
    "hxinflate",
    "hximage",
    "hxfuzz",
];

const HOST_TESTED: [&str; 35] = [
    "hxparts",
    "hxinstall-plan",
    "hxip",
    "hxsunxi",
    "hxswap-store",
    "microhx-boot",
    "hxcipher",
    "hxvault",
    "xtask",
    "hxheap",
    "hxmem",
    "hxfs-volume",
    "hxinit-services",
    "hxcrypt",
    "hxsign",
    "hxpantry",
    "hxslots",
    "hxmath",
    "hxzone",
    "hxaml",
    "hxhda",
    "hxhid",
    "hxnic",
    "hxwlan",
    "hxusbhost",
    "hxdraw",
    "hxfont",
    "hxkeymap",
    "nook-ui-framework",
    "hxpci-names",
    "nook-pictures-view",
    "hxregex",
    "hxwayland-wire",
    "hxinflate",
    "hximage",
];

const STD_MEMBERS: [&str; 9] = [
    "hxinstall",
    "hxlibc-link",
    "hxposix",
    "hxsh",
    "hxutils",
    "hxauth",
    "hxtop",
    "pantry",
    "hxstd-test",
];
const STD_HOST_TESTED: [&str; 2] = ["hxutils", "pantry"];
const STD_HOST_TARGET_DIR: &str = "target/std-host";
const NO_ADDCHDIR_IN_GLIBC: &str = "-Clink-arg=-Wl,--defsym=posix_spawn_file_actions_addchdir=0";
const WLAN: &str = "hxwlan";
const WLAN_FEATURE: &str = "hxwlan/access-point";

fn host_step(name: &str, mut command: Command, packages: &[&str], rest: &[&str]) -> Result<(), String> {
    if packages.is_empty() {
        return Ok(());
    }
    for package in packages {
        command.args(["-p", package]);
    }
    if packages.contains(&WLAN) {
        command.args(["--features", WLAN_FEATURE]);
    }
    run_step(name, command.args(rest).env("RUSTC_BOOTSTRAP", "1"))
}

fn check(arches: &[Arch], profile: &Profile, affected: &Affected) -> Result<(), String> {
    run_step("rustfmt", cargo().args(["fmt", "--all", "--check"]))?;
    run_step(
        "rustfmt (std programs)",
        cargo().args(["fmt", "--all", "--check", "--manifest-path", userland::STD_WORKSPACE]),
    )?;
    if nook_browser::is_here() {
        for manifest in nook_browser::WORKSPACES {
            run_step(
                &format!("rustfmt ({manifest})"),
                cargo().args(["fmt", "--all", "--check", "--manifest-path", manifest]),
            )?;
        }
        userland::check_std_packages(&root(), nook_browser::STD_WORKSPACE)?;
    }
    abi::check(false)?;
    proto::check(false)?;
    symbols::check(false)?;
    userland::check_std_packages(&root(), userland::STD_WORKSPACE)?;
    let mut clippy = cargo();
    clippy.arg("clippy");
    let rest = ["--tests", "--", "-D", "warnings"];
    host_step("clippy (host)", clippy, &affected.pick(&HOST_LINTED), &rest)?;
    let mut tests = cargo();
    tests.args(["test", "-q", "--release"]);
    host_step("host tests", tests, &affected.pick(&HOST_TESTED), &[])?;
    let mut std_tests = cargo();
    std_tests.env("RUSTFLAGS", NO_ADDCHDIR_IN_GLIBC).args([
        "test",
        "-q",
        "--bins",
        "--manifest-path",
        userland::STD_WORKSPACE,
        "--target-dir",
        STD_HOST_TARGET_DIR,
    ]);
    host_step("std host tests", std_tests, &affected.pick(&STD_HOST_TESTED), &[])?;
    if nook_browser::is_here() {
        nook_browser::check_host(affected)?;
    }
    for &arch in arches {
        let kernel = affected.pick(&TARGET_PACKAGES);
        if !kernel.is_empty() {
            let mut cmd = cargo_target("clippy", arch, profile);
            for p in kernel {
                cmd.args(["-p", p]);
            }
            cmd.args(["--", "-D", "warnings"]);
            run_step(&format!("clippy ({})", arch.name()), &mut cmd)?;
        }
        let user = affected.pick(&userland::PACKAGES);
        if !user.is_empty() {
            let mut cmd = userland::cargo_user("clippy", arch);
            for p in user {
                cmd.args(["-p", p]);
            }
            cmd.args(["--", "-D", "warnings"]);
            run_step(&format!("clippy user space ({})", arch.name()), &mut cmd)?;
        }
        let std_programs = affected.pick(&STD_MEMBERS);
        if !std_programs.is_empty() {
            let mut cmd = userland::cargo_std(
                "clippy",
                arch,
                &userland::c_abi_libc(arch, false),
                userland::STD_WORKSPACE,
            )?;
            for p in std_programs {
                cmd.args(["-p", p]);
            }
            cmd.args(["--", "-D", "warnings"]);
            run_step(&format!("clippy std programs ({})", arch.name()), &mut cmd)?;
        }
        if nook_browser::is_here() {
            nook_browser::check_target(arch, affected)?;
        }
        if !affected.pick(&["hxboot"]).is_empty() {
            check_loader(arch)?;
        }
    }
    Ok(())
}

fn check_changed(asked: Option<Arch>, profile: &Profile) -> Result<(), String> {
    let files = changed::files(&root())?;
    let std_members = [&STD_MEMBERS[..], nook_browser::STD_PACKAGES].concat();
    let affected = changed::affected(&root(), &files, &std_members)?;
    let is_specific = files.iter().any(|f| f.contains("aarch64") || f.contains("riscv64"));
    let arches = match asked {
        Some(arch) => vec![arch],
        None if is_specific => Arch::ACTIVE.to_vec(),
        None => vec![Arch::X86_64],
    };
    match &affected {
        Affected::Everything => println!("changed: shared build files, checking everything"),
        Affected::Only(names) => {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            println!(
                "changed: {}",
                if names.is_empty() {
                    "no packages".into()
                } else {
                    names.join(" ")
                }
            );
        }
    }
    check(&arches, profile, &affected)
}

fn check_loader(arch: Arch) -> Result<(), String> {
    let mut cmd = cargo();
    cmd.env("RUSTC_BOOTSTRAP", "1")
        .args(["clippy", "-p", "hxboot", "--target", arch.uefi_target()])
        .arg("--target-dir")
        .arg(root().join("target").join("hxboot"))
        .args([
            "-Zbuild-std=core,compiler_builtins",
            "-Zbuild-std-features=compiler-builtins-mem",
            "--",
            "-D",
            "warnings",
        ]);
    if arch == Arch::Riscv64 {
        cmd.env(
            "CARGO_ENCODED_RUSTFLAGS",
            "-Crelocation-model=pie\x1f-Cforce-frame-pointers=yes",
        );
    }
    run_step(&format!("clippy hxboot ({})", arch.name()), &mut cmd)?;
    if arch == Arch::X86_64 {
        let mut cmd = hxboot_bios_cargo("clippy", false);
        cmd.args(["--", "-D", "warnings"]);
        run_step("clippy hxboot (bios)", &mut cmd)?;
    }
    Ok(())
}

fn model(extra: &[String]) -> Result<(), String> {
    run_step(
        "capability model",
        cargo()
            .args(["run", "-q", "--release", "-p", "microhx-model", "--"])
            .args(extra),
    )
}

fn usage() -> ExitCode {
    eprintln!(
        "usage: cargo xtask <command> [options]\n\n\
         commands:\n  \
         build    build the MicroHX kernel\n  \
         run      boot the system (hxboot, hxcon, hxsh) in a QEMU window; serial log in the terminal\n           \
         (--cmdline roottask=bin/microhx-selftest boots the kernel self test instead)\n  \
         test     boot the self test on every architecture and check the verdict\n  \
         check    rustfmt, the abi and protocol snapshots and clippy with warnings denied on every architecture\n  \
         abi      compare microhx-abi with microhx/abi/abi.snapshot (--update rewrites it after a version bump)\n  \
         proto    compare the hxproto protocols with userland/proto/proto.snapshot (same rules as abi)\n  \
         symbols  compare functions declared by hxlibc headers with userland/libc/functions.snapshot\n  \
         system   boot the system through hxboot, type shell commands with sendkey and check the log and the screen\n  \
         nook-browser  put Nook Browser into browser/, so that it is built with the system (nook-browser [git address])\n  \
         nook-browser-linux  open Nook Browser in a Wayland window of this computer (nook-browser-linux [address])\n  \
         builder  choose the architecture, hardware and software and build an ISO or an installed .img.xz\n           \
         (asks questions; cargo xtask builder --help lists the options)\n  \
         installed  build an installed system, log in, write files, start it again and read them back\n           \
         installer  start the live ISO, install it on an empty disk and start the result (--encrypted)\n  \
         iso      build a live image that boots from a disc, a USB stick and Ventoy, through UEFI and BIOS\n  \
         panic-screen  boot hxboot with panic_test and read the panic screen back from a QEMU screendump\n  \
         boot-screen   boot hxboot without hxcon and read the kernel log back from the screen\n  \
         font     convert Terminus BDF files (-- <terminus-font-4.49 directory>) into the hxcon PSF2 fonts\n  \
         logo     regenerate microhx/boot/src/logo.rs from logo.svg (--update), or check it is current\n  \
         linux    fetch the files of Linux that hxlkpi builds into target/ports/src/linux and check their licences\n  \
         port     fetch, patch and cross-build a third-party port with its dependencies (-- <name>, e.g. havoc);
           \
         the result goes to /usr/local in later images
  \
         pantry   build the signed pantry repository for --arch (clicker; with --ports also packaged ports)\n           \
         into target/pantry/repo or the directory after --\n  \
         pantry-key  replace the signing key of pantry and sign the new one with the root key
  \
         publish  build the pantry repository, verify it and copy it with rsync to the site: a directory or\n           \
         user@host:directory after --, or in ~/.config/hamixos/pantry/destination\n  \
         clean    delete build outputs in target/, keep firmware, images, sources of ports and the pantry repository
  \
         volume   create or check an hxfs disk image on the host\n           \
         (-- create <file> <MiB> [label], -- check <file>)\n  \
         model    exhaustive check of the capability derivation tree against its specification\n           \
         (-- --slots N --limit STATES; default 4 slots)\n\n\
         options:\n  \
         --arch <x86_64|aarch64|riscv64>   target architecture (default x86_64)\n  \
         --changed                         check: only the packages changed since the upstream branch and their\n                                           users, on x86_64 unless a changed path names another architecture\n  \
         --release                         optimised build\n  \
         --smp <n>                         number of CPUs (run: 1, test: both 1 and 4)\n  \
         --memory <size>                   guest memory (default 512M, 1G for the system and riscv64 tests, 2G with --ports)\n  \
         --gdb                             wait for a debugger on :1234\n  \
         --gdbstub                         test: drive the kernel gdb stub over the console\n  \
         --config <name|path>              kernel profile from microhx/config (default: default)\n  \
         --boot <direct|hxboot|bios|iso|iso-usb|iso-bios|iso-bios-usb>       QEMU loads the kernel itself, UEFI firmware runs hxboot,\n                                           or a legacy BIOS boots hxboot from an MBR disk (x86_64)\n  \
         --cmdline <text>                  kernel command line\n  \
         --splash <console|logo|mixed>     boot screen: the log only, the logo with a progress bar (system\n                                           default), or the logo over a dimmed log\n  \
         --acpi                            with --boot hxboot: firmware describes aarch64/riscv64 with ACPI\n  \
         --ports                           system: also run the ported programs (havoc); build them first with
                                           `cargo xtask port -- havoc`\n  \
         --suite <kernel|user|all|name>    test: the kernel self test, the user space suites, both (default)\n                                           or one user suite (hxrt, hxvfs, ...)\n  \
         --chainload                       with --boot hxboot or bios: a second disk is found by autodetection and\n                                           its loader (bootmgfw.efi or the MBR) boots MicroHX\n  \
         --iommu <none|intel|amd|smmuv3|riscv>\n                                           IOMMU for the guest (run: none; test: intel-iommu with 1 CPU and\n                                           amd-iommu with 4 on x86_64, smmuv3 and riscv-iommu with 4 CPUs)\n  \
         --net <virtio|e1000|e1000e|igb|radio>   system: the network card (default virtio); radio tests Wi-Fi against a model\n  \
         --usb <xhci|ehci|ohci>            system: the USB host controller (default xhci)\n  \
         --disk <virtio|nvme|sata>         system: how the hxfs volume is attached (default virtio)\n  \
         --sound <virtio|hda>              system: the sound card (default virtio)\n  \
         --desktop                         system: only the Nook desktop\n  \
         --part <settings|desktops|taskbar|tray|notepad|files|browser|terminal|sound|power>\n                                           system: start Nook and check this part alone (may be repeated)\n  \
         --one-screen                     system: one virtio-gpu screen, as in `run` (x86_64)\n  \
         --ps2                             system: x86_64 with only the PS/2 keyboard and mouse, input steps alone\n  \
         --kvm                             x86_64: run under KVM with the host CPU (needed for VMX guests)\n  \
         --cpu <max|cortex-a53>            aarch64: cortex-a53 also means GICv2, like small boards\n  \
         --first-start                     installed: an image without an account, made in the first start\n  \
         --encrypted                       installed: a system disk behind a password\n  \
         --serial                          installed: no screen and no keyboard, log in over the serial port\n  \
         --u-boot <u-boot.bin>             aarch64: start through this qemu_arm64 U-Boot instead of EDK2\n  \
         --tcg                             run: stay on TCG even when /dev/kvm is usable\n  \
         --nographic                       run: no window, the serial console only\n  \
         --run <command>                   with system: only run this shell command in the guest (repeatable)\n  \
         --built                           publish: copy the repository that is already built, as it is\n  \
         --dry-run                         publish: only show what would be copied\n  \
         --prune                           publish: remove archives the new lists do not name\n  \
         --browse <url>                    with system: only open this page in nook-browser (repeatable)\n  \
         -- <args>                         extra QEMU arguments"
    );
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(command) = args.next() else { return usage() };
    let own_args: Vec<String> = match command.as_str() {
        "builder" | "nook-browser" | "nook-browser-linux" => args.by_ref().collect(),
        _ => Vec::new(),
    };
    let mut config_arg = String::from("default");
    let mut opts = Options {
        arch: Arch::X86_64,
        board: Board::Generic,
        profile: Profile {
            path: PathBuf::new(),
            name: String::new(),
            config: kconfig::Config::DEFAULT,
        },
        boot: Boot::Direct,
        acpi: false,
        cmdline: String::new(),
        release: false,
        smp: 1,
        memory: String::new(),
        gdb: false,
        gdbstub: false,
        chainload: false,
        menu_timeout: 3,
        iommu: Iommu::Auto,
        needs_messages: false,
        single_screen: false,
        disk: DiskBus::Virtio,
        sound: SoundCard::Virtio,
        net: NetCard::Virtio,
        usb: UsbBus::Xhci,
        ps2_only: false,
        desktop_only: false,
        parts: Vec::new(),
        kvm: false,
        cpu: ArmCpu::Max,
        serial_only: false,
        first_start: false,
        encrypted: false,
        disk_secret: None,
        u_boot: None,
        ports: false,
        system: false,
        desktop: false,
        graphics: false,
        commands: Vec::new(),
        pages: Vec::new(),
        extra: Vec::new(),
    };
    let mut boot_given = false;
    let mut nographic = false;
    let mut all = true;
    let mut smp_given = false;
    let mut tcg = false;
    let mut update = false;
    let mut only_changed = false;
    let mut publishing = publish::Choices::default();
    let mut splash: Option<String> = None;
    let mut suites = Suites::All;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--arch" => match args.next().as_deref().and_then(Arch::parse) {
                Some(arch) => {
                    opts.arch = arch;
                    all = false;
                }
                None => return usage(),
            },
            "--release" => opts.release = true,
            "--built" => publishing.is_built = true,
            "--dry-run" => publishing.dry_run = true,
            "--prune" => publishing.prune = true,
            "--smp" => {
                opts.smp = args.next().and_then(|s| s.parse().ok()).unwrap_or(1);
                smp_given = true;
            }
            "--memory" => opts.memory = args.next().unwrap_or_else(|| "512M".into()),
            "--gdb" => opts.gdb = true,
            "--gdbstub" => opts.gdbstub = true,
            "--nographic" => nographic = true,
            "--boot" => match args.next().as_deref().inspect(|_| boot_given = true) {
                Some(name) => match Boot::parse(name) {
                    Some(boot) => opts.boot = boot,
                    None => return usage(),
                },
                None => return usage(),
            },
            "--suite" => match args.next().as_deref().and_then(Suites::parse) {
                Some(s) => suites = s,
                None => return usage(),
            },
            "--acpi" => opts.acpi = true,
            "--ps2" => opts.ps2_only = true,
            "--desktop" => opts.desktop_only = true,
            "--part" => match args.next().as_deref().and_then(system::Part::parse) {
                Some(part) => opts.parts.push(part),
                None => return usage(),
            },
            "--disk" => match args.next().as_deref().and_then(DiskBus::parse) {
                Some(disk) => opts.disk = disk,
                None => return usage(),
            },
            "--net" => match args.next().as_deref().and_then(NetCard::parse) {
                Some(net) => opts.net = net,
                None => return usage(),
            },
            "--sound" => match args.next().as_deref().and_then(SoundCard::parse) {
                Some(card) => opts.sound = card,
                None => return usage(),
            },
            "--usb" => match args.next().as_deref().and_then(UsbBus::parse) {
                Some(usb) => opts.usb = usb,
                None => return usage(),
            },
            "--kvm" => opts.kvm = true,
            "--one-screen" => opts.single_screen = true,
            "--first-start" => opts.first_start = true,
            "--encrypted" => opts.encrypted = true,
            "--serial" => opts.serial_only = true,
            "--cpu" => match args.next().as_deref().and_then(ArmCpu::parse) {
                Some(cpu) => opts.cpu = cpu,
                None => return usage(),
            },
            "--u-boot" => match args.next() {
                Some(path) => opts.u_boot = Some(path.into()),
                None => return usage(),
            },
            "--ports" => opts.ports = true,
            "--run" => match args.next() {
                Some(c) => opts.commands.push(c),
                None => return usage(),
            },
            "--browse" => match args.next() {
                Some(page) => opts.pages.push(page),
                None => return usage(),
            },
            "--tcg" => tcg = true,
            "--update" => update = true,
            "--changed" => only_changed = true,
            "--chainload" => opts.chainload = true,
            "--iommu" => match args.next().as_deref().and_then(Iommu::parse) {
                Some(i) => opts.iommu = i,
                None => return usage(),
            },
            "--cmdline" => match args.next() {
                Some(c) => opts.cmdline = c,
                None => return usage(),
            },
            "--splash" => match args.next().filter(|m| SPLASH_MODES.contains(&m.as_str())) {
                Some(m) => splash = Some(m),
                None => return usage(),
            },
            "--config" => match args.next() {
                Some(c) => config_arg = c,
                None => return usage(),
            },
            "--" => opts.extra.extend(args.by_ref()),
            _ => return usage(),
        }
    }
    if let Some(mode) = splash {
        opts.cmdline = format!("{} splash={mode}", opts.cmdline).trim().to_string();
    }
    opts.profile = match Profile::load(&config_arg) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("xtask: {e}");
            return ExitCode::FAILURE;
        }
    };
    if opts.gdbstub {
        opts.cmdline = format!("{} gdb", opts.cmdline).trim().to_string();
    }
    println!("config {}: {}", opts.profile.name, opts.profile.config.describe());
    let arches: Vec<Arch> = if all { Arch::ACTIVE.to_vec() } else { vec![opts.arch] };
    let result = match command.as_str() {
        "build" => arches.into_iter().try_for_each(|arch| {
            let o = Options {
                arch,
                profile: opts.profile.clone(),
                cmdline: opts.cmdline.clone(),
                extra: Vec::new(),
                memory: opts.memory.clone(),
                commands: opts.commands.clone(),
                pages: opts.pages.clone(),
                ..opts.clone()
            };
            build(&o, o.boot == Boot::Bios)
                .map(|i| println!("{}: {}", arch.name(), i.disk.as_ref().unwrap_or(&i.kernel).display()))
        }),
        "run" => {
            let system = !opts
                .cmdline
                .split_ascii_whitespace()
                .any(|a| a.starts_with("roottask="));
            let starts = opts.cmdline.contains("hxroot.start=");
            run(&Options {
                iommu: opts.iommu.resolve(opts.arch, opts.smp, false, opts.cpu),
                profile: opts.profile.clone(),
                boot: if system && !boot_given { Boot::Hxboot } else { opts.boot },
                cmdline: match system && !starts {
                    true => format!("{} {}", userland::SYSTEM_CMDLINE, opts.cmdline)
                        .trim()
                        .to_string(),
                    false => opts.cmdline.clone(),
                },
                menu_timeout: 1,
                system,
                single_screen: true,
                desktop: system && !nographic,
                graphics: !nographic,
                commands: opts.commands.clone(),
                pages: opts.pages.clone(),
                extra: opts.extra.clone(),
                memory: opts.memory.clone(),
                kvm: opts.kvm || (!tcg && opts.arch == Arch::X86_64 && kvm_usable()),
                ..opts.clone()
            })
        }
        "builder" => builder::command(&own_args, &opts),
        "installed" => arches.into_iter().try_for_each(|arch| {
            let o = Options {
                arch,
                smp: if smp_given { opts.smp } else { 2 },
                iommu: opts.iommu.for_system(arch),
                system: true,
                ..opts.clone()
            };
            let r = system::installed(&o, root().join("target/system"));
            match &r {
                Ok(()) => println!("\n== {} installed system: PASS ==\n", arch.name()),
                Err(e) => println!("\n== {} installed system: {e} ==\n", arch.name()),
            }
            r
        }),
        "installer" => arches.into_iter().try_for_each(|arch| {
            let o = Options {
                arch,
                smp: if smp_given { opts.smp } else { 2 },
                iommu: opts.iommu.for_system(arch),
                system: true,
                menu_timeout: 0,
                ..opts.clone()
            };
            let r = system::installer(&o, &root().join("target/system"));
            match &r {
                Ok(()) => println!("\n== {} installer: PASS ==\n", arch.name()),
                Err(e) => println!("\n== {} installer: {e} ==\n", arch.name()),
            }
            r
        }),
        "system" => arches.into_iter().try_for_each(|arch| {
            let o = Options {
                arch,
                smp: if smp_given { opts.smp } else { 2 },
                boot: if boot_given { opts.boot } else { Boot::Hxboot },
                menu_timeout: system::MENU_TIMEOUT,
                iommu: opts.iommu.for_system(arch),
                profile: opts.profile.clone(),
                cmdline: format!("{} {}", userland::system_test_cmdline(), opts.cmdline)
                    .trim()
                    .to_string(),
                system: true,
                commands: opts.commands.clone(),
                pages: opts.pages.clone(),
                extra: opts.extra.clone(),
                memory: match (opts.memory.as_str(), opts.ports) {
                    ("", true) => SYSTEM_MEMORY_WITH_PORTS.to_string(),
                    _ => opts.memory.clone(),
                },
                ..opts.clone()
            };
            let r = system::system(&o, root().join("target/system"));
            match &r {
                Ok(()) => println!("\n== {} system: PASS ==\n", arch.name()),
                Err(e) => println!("\n== {} system: {e} ==\n", arch.name()),
            }
            r
        }),
        "iso" => arches.into_iter().try_for_each(|arch| {
            let o = Options {
                arch,
                boot: Boot::Iso(IsoStart {
                    firmware: Firmware::Uefi,
                    medium: Medium::Disc,
                }),
                profile: opts.profile.clone(),
                cmdline: format!("{} {}", userland::SYSTEM_CMDLINE, opts.cmdline)
                    .trim()
                    .to_string(),
                menu_timeout: ISO_MENU_SECONDS,
                system: true,
                desktop: true,
                commands: Vec::new(),
                pages: Vec::new(),
                extra: Vec::new(),
                memory: String::new(),
                ..opts.clone()
            };
            build(&o, true).map(|images| {
                if let Some(iso) = images.iso {
                    println!("{}: {}", arch.name(), iso.display());
                }
            })
        }),
        "panic-screen" => arches.into_iter().try_for_each(|arch| {
            let o = Options {
                arch,
                smp: 1,
                boot: Boot::Hxboot,
                menu_timeout: 1,
                iommu: opts.iommu.resolve(arch, 1, false, opts.cpu),
                profile: opts.profile.clone(),
                cmdline: format!("{} panic_test", opts.cmdline).trim().to_string(),
                commands: opts.commands.clone(),
                pages: opts.pages.clone(),
                extra: opts.extra.clone(),
                memory: opts.memory.clone(),
                ..opts.clone()
            };
            let r = screen::panic_screen(&o, root().join("target/panic-screen"));
            match &r {
                Ok(()) => println!("\n== {} panic screen: PASS ==\n", arch.name()),
                Err(e) => println!("\n== {} panic screen: {e} ==\n", arch.name()),
            }
            r
        }),
        "boot-screen" => arches.into_iter().try_for_each(|arch| {
            let o = Options {
                arch,
                smp: 1,
                boot: Boot::Hxboot,
                menu_timeout: 1,
                iommu: opts.iommu.resolve(arch, 1, false, opts.cpu),
                profile: opts.profile.clone(),
                cmdline: format!("{} {}", screen::BOOT_SCREEN_CMDLINE, opts.cmdline)
                    .trim()
                    .to_string(),
                commands: opts.commands.clone(),
                pages: opts.pages.clone(),
                extra: opts.extra.clone(),
                memory: opts.memory.clone(),
                ..opts.clone()
            };
            let r = screen::boot_screen(&o, root().join("target/boot-screen"));
            match &r {
                Ok(()) => println!("\n== {} boot screen: PASS ==\n", arch.name()),
                Err(e) => println!("\n== {} boot screen: {e} ==\n", arch.name()),
            }
            r
        }),
        "abi" => abi::check(update),
        "font" => match opts.extra.first() {
            Some(source) => font::convert(&root(), Path::new(source)),
            None => Err("font: give the Terminus source directory after --".into()),
        },
        "proto" => proto::check(update),
        "symbols" => symbols::check(update),
        "logo" => logo::generate(&root(), update),
        "clean" => clean::build_outputs(&root().join("target")),
        "volume" => volume::command(&opts.extra),
        "model" => model(&opts.extra),
        "pantry" => {
            let out = opts
                .extra
                .first()
                .map(PathBuf::from)
                .unwrap_or_else(pantry::default_output);
            pantry::build(&opts, release::version(), &out).map(drop)
        }
        "pantry-key" => pantry::replace_key(),
        "publish" => publish::command(&arches, &opts, publishing),
        "linux" => linux::import(),
        "port" => match opts.extra.first() {
            Some(name) if foreign::known(name) => foreign::build(opts.arch, name),
            Some(name) => ports::build(opts.arch, name),
            None => Err(format!("ports: {}", ports::PORTS.map(|p| p.name).join(", "))),
        },
        "nook-browser-linux" => nook_browser::open(&own_args),
        "nook-browser" => nook_browser::fetch(own_args.first().map(String::as_str)),
        "check" if only_changed => check_changed((!all).then_some(opts.arch), &opts.profile),
        "check" => check(&arches, &opts.profile, &Affected::Everything),
        "test" => {
            let runs: Vec<(u32, &str)> = if smp_given {
                vec![(opts.smp, "")]
            } else {
                vec![(1, ""), (4, ""), (4, "clusters=2")]
            };
            let mut failed = Vec::new();
            let mut record = |name: String, r: Result<(), String>| match r {
                Ok(()) => println!("\n== {name}: PASS ==\n"),
                Err(e) => {
                    println!("\n== {name}: {e} ==\n");
                    failed.push(name);
                }
            };
            for arch in arches {
                let kvm = if opts.kvm && arch == Arch::X86_64 { " kvm" } else { "" };
                for &(smp, extra) in runs.iter().filter(|_| suites.kernel()) {
                    let o = Options {
                        arch,
                        smp,
                        menu_timeout: 1,
                        iommu: opts.iommu.resolve(arch, smp, true, opts.cpu),
                        profile: opts.profile.clone(),
                        cmdline: with_selftest_root(&format!("{} {extra}", opts.cmdline)),
                        commands: opts.commands.clone(),
                        pages: opts.pages.clone(),
                        extra: opts.extra.clone(),
                        memory: opts.memory.clone(),
                        ..opts.clone()
                    };
                    let clusters = if extra.is_empty() {
                        String::new()
                    } else {
                        format!(" {extra}")
                    };
                    let name = format!("{} smp {}{}{clusters}{kvm}", arch.name(), smp, o.iommu.name());
                    record(name, test_one(&o, Suite::Kernel));
                }
                if !userland::SUITES.iter().any(|s| suites.user(s)) {
                    continue;
                }
                let smp = if smp_given { opts.smp } else { USER_SUITE_SMP };
                for suite in userland::SUITES.iter().filter(|s| suites.user(s)) {
                    let name = format!("{} {} smp {smp}{kvm}", arch.name(), suite.name);
                    if !opts.profile.config.debug_syscalls {
                        println!(
                            "\n== {name}: skipped, the {} profile has no debug console ==\n",
                            opts.profile.name
                        );
                        continue;
                    }
                    let needs_firmware = suite.drives_pci && arch == Arch::Aarch64;
                    let o = Options {
                        arch,
                        smp,
                        boot: if needs_firmware { Boot::Hxboot } else { opts.boot },
                        needs_messages: needs_firmware,
                        menu_timeout: 1,
                        iommu: opts.iommu.resolve(arch, smp, true, opts.cpu),
                        profile: opts.profile.clone(),
                        cmdline: format!("{} {}", opts.cmdline, suite.cmdline).trim().to_string(),
                        commands: opts.commands.clone(),
                        pages: opts.pages.clone(),
                        extra: suite.with_devices(&opts.extra),
                        memory: opts.memory.clone(),
                        ..opts.clone()
                    };
                    record(name, test_one(&o, Suite::User(suite)));
                }
            }
            if failed.is_empty() {
                Ok(())
            } else {
                Err(format!("failed: {}", failed.join(", ")))
            }
        }
        _ => return usage(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::FAILURE
        }
    }
}
