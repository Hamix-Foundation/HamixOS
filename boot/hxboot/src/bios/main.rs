#![no_std]
#![no_main]

#[path = "../block.rs"]
mod block;
#[path = "../config.rs"]
mod config;
#[path = "../console.rs"]
mod console;
mod disk;
#[path = "../error.rs"]
mod error;
mod fat;
mod global;
#[path = "../kernel.rs"]
mod kernel;
#[path = "../key.rs"]
mod key;
mod memory;
#[path = "../menu.rs"]
mod menu;
mod platform;
mod rm;
mod screen;
#[path = "../slot.rs"]
mod slot;
mod video;
mod volumes;

use core::arch::asm;
use core::arch::x86_64::{__cpuid, _rdtsc};

use config::{Entry, Kind};
use error::Error;
use microhx_boot::PhysRange;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const SPARE_REGIONS: usize = 8;

enum Never {}

pub fn banner() {
    println!("hxboot {VERSION} (bios, x86_64)");
}

#[unsafe(no_mangle)]
extern "C" fn hxboot_bios_main(drive: u32) -> ! {
    screen::init();
    banner();
    match run(drive as u8) {
        Ok(never) => match never {},
        Err(e) => println!("hxboot: {e}"),
    }
    println!("hxboot: cannot continue, halting");
    loop {
        unsafe { asm!("cli", "hlt", options(nostack, nomem)) };
    }
}

fn read_menu(fs: &fat::Fat, path: &str) -> Result<config::Config<'static>, Error> {
    let file = fs.read(path)?;
    let text = core::str::from_utf8(file.bytes()).map_err(|_| Error::Config(0, "not UTF-8"))?;
    config::Config::parse(text)
}

fn run(drive: u8) -> Result<Never, Error> {
    let regions = memory::init()?;
    let disk = disk::Disk::open(drive)?;
    let fs = fat::Fat::mount(&disk)?;
    println!(
        "hxboot: disk {:#x}, FAT{} at sector {}, {regions} memory regions, {} disk(s)",
        disk.drive,
        if fs.fat32 { 32 } else { 16 },
        fs.start,
        volumes::disks()
    );
    let marker = fs.read(slot::MARKER).ok();
    let (path, spare_path) = slot::menus(marker.as_ref().map(fat::Loaded::bytes));
    let mut config = match (read_menu(&fs, path), spare_path) {
        (Ok(config), _) => config,
        (Err(e), None) => return Err(e),
        (Err(e), Some(spare)) => {
            println!("hxboot: {path}: {e}; trying {spare}");
            read_menu(&fs, spare)?
        }
    };
    if config.autodetect {
        volumes::detect(&mut config, drive);
    }
    config.finish()?;
    let mut cmdline = [0u8; menu::CMDLINE_MAX];
    let mut force_menu = false;
    loop {
        let entry = menu::choose(&config, &mut cmdline, force_menu);
        println!("hxboot: {}: {}", config.title, entry.name);
        if let Err(e) = start(&fs, &entry) {
            println!("hxboot: {e}");
        }
        println!("hxboot: press any key to return to the menu");
        menu::wait_key();
        force_menu = true;
    }
}

fn start(boot_fs: &fat::Fat, entry: &Entry) -> Result<(), Error> {
    match (entry.kind, entry.volume) {
        (Kind::Kernel, None) => match boot_kernel(boot_fs, entry)? {},
        (Kind::Kernel, Some(spec)) => {
            let (disk, partition) = volumes::resolve(spec)?;
            let fs = match partition {
                Some(p) => fat::Fat::mount_at(&disk, p.lba)?,
                None => fat::Fat::mount(&disk)?,
            };
            match boot_kernel(&fs, entry)? {}
        }
        (Kind::Chain, Some(spec)) => {
            let (disk, partition) = volumes::resolve(spec)?;
            volumes::chain(&disk, partition)
        }
        (Kind::Chain, None) => Err(Error::Kernel("a chain entry needs a volume")),
        (Kind::Efi, _) => Err(Error::Kernel("this is an EFI application, it needs UEFI firmware")),
    }
}

fn find_rsdp() -> u64 {
    let ebda = u64::from(unsafe { (0x40e as *const u16).read_volatile() }) << 4;
    let areas = [(ebda, ebda + 1024), (0xe_0000, 0x10_0000)];
    for (lo, hi) in areas.into_iter().filter(|&(lo, _)| lo >= 0x500) {
        for at in (lo..hi).step_by(16) {
            let bytes = unsafe { core::slice::from_raw_parts(at as *const u8, 20) };
            if &bytes[..8] == b"RSD PTR " && bytes.iter().fold(0u8, |s, &b| s.wrapping_add(b)) == 0 {
                return at;
            }
        }
    }
    0
}

fn rdrand() -> Option<u64> {
    for _ in 0..16 {
        let (v, ok): (u64, u8);
        unsafe { asm!("rdrand {}", "setc {}", out(reg) v, out(reg_byte) ok, options(nostack, nomem)) };
        if ok != 0 {
            return Some(v);
        }
    }
    None
}

fn seed() -> ([u64; 4], bool) {
    let hardware = __cpuid(1).ecx & (1 << 30) != 0;
    let mut mix = unsafe { _rdtsc() };
    let mut out = [0u64; 4];
    let mut random = hardware;
    for v in &mut out {
        let r = if hardware { rdrand() } else { None };
        random &= r.is_some();
        mix = mix.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = mix ^ unsafe { _rdtsc() }.rotate_left(17);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        *v = r.unwrap_or(0) ^ z ^ (z >> 31);
    }
    (out, random)
}

fn boot_kernel(fs: &fat::Fat, entry: &Entry) -> Result<Never, Error> {
    let kernel_file = fs.read(entry.path)?;
    let kernel = kernel::load(kernel_file.bytes())?;
    kernel_file.free();
    println!(
        "hxboot: kernel {} at {:#x} (+{:#x}), entry {:#x}",
        entry.path, kernel.loaded_at, kernel.size, kernel.entry
    );
    let initrd = match entry.module {
        Some(path) => {
            let mut m = fs.read(path)?;
            m.len = entry.module_bytes.map_or(m.len, |bytes| bytes.min(m.len));
            println!("hxboot: module {path} at {:#x} (+{:#x})", m.base, m.len);
            Some(PhysRange {
                base: m.base,
                size: m.len as u64,
            })
        }
        None => None,
    };
    let acpi_rsdp = find_rsdp();
    let framebuffer = video::enter(entry.cmdline);
    let (seed, random) = seed();
    let loader = concat!("hxboot ", env!("CARGO_PKG_VERSION"), " bios");
    let block = block::build(
        &block::Inputs {
            loader,
            cmdline: entry.cmdline,
            fdt: None,
            initrd,
            acpi_rsdp,
            framebuffer,
            seed,
            wall_clock: None,
        },
        memory::count() + SPARE_REGIONS,
    )?;
    block.write_map(memory::regions());
    println!(
        "hxboot: boot block at {:#x} (+{:#x}), acpi {}, rng {}",
        block.base,
        block.size,
        if acpi_rsdp != 0 { "yes" } else { "no" },
        if random { "rdrand" } else { "tsc" }
    );
    unsafe {
        asm!(
            "cli",
            "cld",
            "jmp {entry}",
            entry = in(reg) kernel.entry,
            in("rdi") block.base,
            options(noreturn)
        )
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("hxboot panic: {}", info.message());
    loop {
        unsafe { asm!("cli", "hlt", options(nostack, nomem)) };
    }
}
