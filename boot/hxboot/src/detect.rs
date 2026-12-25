use crate::config::{Config, Entry, Kind, format_into, intern};
use crate::fs::{Volume, Volumes};

#[cfg(target_arch = "x86_64")]
const SUFFIX: &str = "x64";
#[cfg(target_arch = "aarch64")]
const SUFFIX: &str = "aa64";
#[cfg(target_arch = "riscv64")]
const SUFFIX: &str = "riscv64";
#[cfg(target_arch = "x86_64")]
const FALLBACK: &str = "/EFI/BOOT/BOOTX64.EFI";
#[cfg(target_arch = "aarch64")]
const FALLBACK: &str = "/EFI/BOOT/BOOTAA64.EFI";
#[cfg(target_arch = "riscv64")]
const FALLBACK: &str = "/EFI/BOOT/BOOTRISCV64.EFI";

const WINDOWS: &str = "/EFI/Microsoft/Boot/bootmgfw.efi";
const SKIP_DIRS: [&str; 3] = ["BOOT", "Microsoft", "Linux"];
const LOADERS: [&str; 3] = ["shim", "grub", "systemd-boot"];

fn add(cfg: &mut Config<'static>, volume: &'static str, name: core::fmt::Arguments, path: &'static str) -> bool {
    if cfg.has(volume, Kind::Efi, path) {
        return true;
    }
    let Some(name) = intern(name) else { return false };
    cfg.add(Entry {
        name,
        kind: Kind::Efi,
        path,
        volume: Some(volume),
        ..Entry::default()
    })
}

fn scan(cfg: &mut Config<'static>, volume: &Volume, spec: &'static str, boot: bool) -> bool {
    if volume.exists(WINDOWS) && !add(cfg, spec, format_args!("Windows Boot Manager ({spec})"), WINDOWS) {
        return false;
    }
    let mut ok = true;
    volume.list("/EFI", |dir, is_dir| {
        if !ok || !is_dir || SKIP_DIRS.iter().any(|s| s.eq_ignore_ascii_case(dir)) {
            return;
        }
        for loader in LOADERS {
            let mut buf = [0u8; 256];
            let Some(path) = format_into(&mut buf, format_args!("/EFI/{dir}/{loader}{SUFFIX}.efi")) else {
                continue;
            };
            if volume.exists(path) {
                ok = intern(format_args!("{path}"))
                    .is_some_and(|p| add(cfg, spec, format_args!("Linux: {dir} ({spec})"), p));
                return;
            }
        }
    });
    volume.list("/EFI/Linux", |file, is_dir| {
        let Some(stem) = file.strip_suffix(".efi").or_else(|| file.strip_suffix(".EFI")) else {
            return;
        };
        if !ok || is_dir {
            return;
        }
        match intern(format_args!("/EFI/Linux/{file}")) {
            Some(path) => ok = add(cfg, spec, format_args!("Linux: {stem} ({spec})"), path),
            None => ok = false,
        }
    });
    if !boot && ok && volume.exists(FALLBACK) {
        ok = add(cfg, spec, format_args!("EFI boot loader ({spec})"), FALLBACK);
    }
    ok
}

pub fn run(cfg: &mut Config<'static>, volumes: &Volumes, boot: Option<crate::efi::Handle>) {
    let mut found = 0;
    let before = cfg.count;
    for v in volumes.iter() {
        let Ok(volume) = Volume::open(v.handle) else { continue };
        let Some(spec) = intern(format_args!("{}", v.spec)) else {
            break;
        };
        if !scan(cfg, &volume, spec, Some(v.handle) == boot) {
            crate::println!("hxboot: autodetect: the menu is full");
            break;
        }
        found += 1;
    }
    if cfg.count > before {
        crate::println!(
            "hxboot: autodetect: {} entr{} on {found} volume(s)",
            cfg.count - before,
            if cfg.count - before == 1 { "y" } else { "ies" }
        );
    }
}
