#![no_std]
#![no_main]

mod block;
mod chainload;
mod config;
mod console;
mod detect;
mod efi;
mod efimap;
mod error;
mod fs;
mod graphics;
mod handoff;
mod kernel;
mod key;
mod menu;
#[cfg(feature = "orangepi-zero2w")]
mod onboard;
#[cfg(target_arch = "x86_64")]
mod relocate;
mod slot;
mod splash;
mod uefi;

use uefi as platform;

use config::{Entry, Kind};
use efi::{Handle, Status, SystemTable};
use microhx_boot::PhysRange;
use uefi::Error;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const OPTIONS_MAX: usize = 512;
const WARNING_US: usize = 5_000_000;

#[unsafe(no_mangle)]
pub extern "efiapi" fn efi_main(image: Handle, system: *mut SystemTable) -> Status {
    if image.is_null() || system.is_null() {
        return efi::INVALID_PARAMETER;
    }
    uefi::init(image, system);
    uefi::on_own_stack(main, 0)
}

extern "efiapi" fn main(_: usize) -> Status {
    graphics::show_text();
    graphics::wake_virtual_screen();
    banner();
    #[cfg(feature = "orangepi-zero2w")]
    if let Err(e) = onboard::start_screen() {
        println!("hxboot: the screen stays dark: {e}");
    }
    graphics::status(format_args!("started"));
    match run() {
        Ok(never) => match never {},
        Err(e) => {
            println!("hxboot: {e}");
            graphics::status(format_args!("stopped, the reason is above"));
            match e {
                Error::Firmware(_, status) => status,
                _ => efi::LOAD_ERROR,
            }
        }
    }
}

enum Never {}

pub fn banner() {
    println!("hxboot {VERSION} (uefi, {})", handoff::ARCH);
}

fn stage(text: &str) {
    println!("hxboot: {text}");
    graphics::status(format_args!("{text}"));
}

fn parse_menu(file: &fs::Loaded) -> Result<config::Config<'static>, Error> {
    let text = core::str::from_utf8(file.bytes()).map_err(|_| Error::Config(0, "not UTF-8"))?;
    config::Config::parse(text)
}

fn run() -> Result<Never, Error> {
    uefi::disable_watchdog();
    stage("opening the boot volume");
    let boot_volume = fs::Volume::boot_volume()?;
    let mut options = [0u8; OPTIONS_MAX];
    let wanted_path =
        uefi::load_options(&mut options).and_then(|o| o.split_whitespace().find_map(|t| t.strip_prefix("config=")));
    stage("reading the menu");
    let (config_path, fallback_path) = match wanted_path {
        Some(path) => (path, None),
        None => {
            let marker = boot_volume.exists(slot::MARKER).then(|| boot_volume.read(slot::MARKER));
            let letter = marker
                .as_ref()
                .map(|read| read.as_ref().map_or(&[][..], |file| file.bytes()));
            slot::menus(letter)
        }
    };
    let menu_file = boot_volume.read(config_path);
    let menu = menu_file
        .as_ref()
        .map_err(|_| Error::Missing("the menu"))
        .and_then(parse_menu);
    let spare_file;
    let mut config = match (menu, fallback_path) {
        (Ok(config), _) => config,
        (Err(e), None) => return Err(e),
        (Err(e), Some(path)) => {
            println!("hxboot: {config_path}: {e}; trying {path}");
            spare_file = boot_volume.read(path)?;
            parse_menu(&spare_file)?
        }
    };
    stage("looking for other volumes");
    let volumes = fs::Volumes::scan();
    if let Some(spec) = volumes.spec_of(boot_volume.device()) {
        println!("hxboot: boot volume {spec}, {} volume(s)", volumes.iter().count());
    }
    if config.autodetect {
        detect::run(&mut config, &volumes, Some(boot_volume.device()));
    }
    config.finish()?;
    let mut cmdline = [0u8; menu::CMDLINE_MAX];
    let mut force_menu = false;
    loop {
        let entry = menu::choose(&config, &mut cmdline, force_menu);
        println!("hxboot: {}: {}", config.title, entry.name);
        if let Err(e) = start(&boot_volume, &volumes, &entry) {
            splash::Splash::end();
            println!("hxboot: {e}");
        }
        println!("hxboot: press any key to return to the menu");
        menu::wait_key();
        force_menu = true;
    }
}

fn start(boot_volume: &fs::Volume, volumes: &fs::Volumes, entry: &Entry) -> Result<(), Error> {
    let other;
    let volume = match entry.volume {
        None => boot_volume,
        Some(spec) => {
            let found = volumes.find(spec).ok_or(Error::Missing("the volume of this entry"))?;
            other = fs::Volume::open(found.handle)?;
            &other
        }
    };
    match entry.kind {
        Kind::Kernel => match boot_kernel(volume, entry)? {},
        Kind::Efi => {
            let status = chainload::start(volume, entry.path, entry.cmdline)?;
            println!(
                "hxboot: {} returned with status {:#x}",
                entry.path,
                status & !efi::ERROR_BIT
            );
            Ok(())
        }
        Kind::Chain => Err(Error::Kernel("chain loads a BIOS boot sector, it needs a legacy BIOS")),
    }
}

fn module_progress(percent: usize) -> u16 {
    let (from, to) = (microhx_boot::splash::KERNEL_READ, microhx_boot::splash::MODULE_READ);
    from + (to - from) * percent.min(100) as u16 / 100
}

fn boot_kernel(volume: &fs::Volume, entry: &Entry) -> Result<Never, Error> {
    graphics::choose_mode(entry.cmdline);
    let screen = graphics::framebuffer().unwrap_or_default();
    if screen.base == 0 {
        println!("hxboot: the firmware gives no framebuffer, the screen stays dark; try a legacy BIOS start");
        uefi::stall(WARNING_US);
    }
    stage("reading the kernel");
    let mut splash = splash::Splash::begin(&screen, entry.cmdline);
    let kernel_file = volume.read(entry.path)?;
    let kernel = kernel::load(kernel_file.bytes())?;
    if let Some(s) = &mut splash {
        s.advance(microhx_boot::splash::KERNEL_READ);
    }
    let is_in_place = kernel.loaded_at == kernel.base;
    if is_in_place {
        uefi::free(kernel_file.base, kernel_file.len.max(1));
    }
    println!(
        "hxboot: kernel {} at {:#x} (+{:#x}), entry {:#x}",
        entry.path, kernel.loaded_at, kernel.size, kernel.entry
    );

    let initrd = match entry.module {
        Some(path) => {
            graphics::status(format_args!("reading the system"));
            let mut shown = 0;
            let m = volume.read_with(path, entry.module_bytes, |done, total| {
                let percent = done * 100 / total;
                match &mut splash {
                    _ if percent == shown => {}
                    Some(s) => s.advance(module_progress(percent)),
                    None => graphics::status(format_args!("reading the system: {percent} %")),
                }
                shown = percent;
            })?;
            println!("hxboot: module {path} at {:#x} (+{:#x})", m.base, m.len);
            if let Some(s) = &mut splash {
                s.advance(microhx_boot::splash::MODULE_READ);
            }
            Some(PhysRange {
                base: m.base,
                size: m.len as u64,
            })
        }
        None => None,
    };

    let fdt = uefi::config_table(&efi::DEVICE_TREE).and_then(|p| efimap::fdt_from_table(p as *const u8));
    let acpi_rsdp = uefi::config_table(&efi::ACPI_20_TABLE)
        .or_else(|| uefi::config_table(&efi::ACPI_10_TABLE))
        .map_or(0, |p| p as u64);
    let boot_cpu = handoff::boot_cpu()?;

    let mut seed = [0u8; 32];
    let random = uefi::random(&mut seed);
    let seed: [u64; 4] = core::array::from_fn(|i| u64::from_le_bytes(seed[i * 8..i * 8 + 8].try_into().unwrap()));
    let loader = concat!("hxboot ", env!("CARGO_PKG_VERSION"));
    let wall_clock = uefi::wall_clock();
    let efi_block = efimap::build(&block::Inputs {
        loader,
        cmdline: entry.cmdline,
        fdt,
        initrd,
        acpi_rsdp,
        framebuffer: screen,
        seed,
        wall_clock,
    })?;
    let block = &efi_block.block;
    println!(
        "hxboot: boot block at {:#x} (+{:#x}), device tree {}, acpi {}, rng {}, clock {}",
        block.base,
        block.size,
        if fdt.is_some() { "yes" } else { "no" },
        if acpi_rsdp != 0 { "yes" } else { "no" },
        if random { "yes" } else { "no" },
        if wall_clock.is_some() { "yes" } else { "no" }
    );
    #[cfg(target_arch = "x86_64")]
    let relocation = relocate::Relocation::prepare(
        &kernel,
        &[
            (block.base, block.base + block.size as u64),
            efi_block.map_range(),
            initrd.map_or((0, 0), |r| (r.base, r.base + r.size)),
        ],
    )?;
    graphics::status(format_args!("leaving the firmware"));
    efi_block.exit_boot_services()?;
    #[cfg(target_arch = "x86_64")]
    if let Some(relocation) = relocation {
        relocation.jump(kernel.entry, block.base);
    }
    let ranges = [
        (kernel.base, kernel.size),
        (block.base, block.size),
        initrd.map_or((0, 0), |r| (r.base, r.size as usize)),
    ];
    handoff::jump(kernel.entry, block.base, boot_cpu, &ranges)
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("hxboot panic: {}", info.message());
    loop {
        core::hint::spin_loop();
    }
}
