#![no_std]
#![no_main]

pub mod arch;
pub mod backtrace;
pub mod boot;
pub mod boot_screen;
pub mod cap;
pub mod cluster;
pub mod config {
    include!(concat!(env!("OUT_DIR"), "/config.rs"));
}
pub mod console;
pub mod coverage;
pub mod domain;
pub mod drivers;
pub mod entropy;
pub mod entry;
pub mod fastpath;
pub mod fault;
pub mod fpu;
pub mod framebuffer;
pub mod gdb;
pub mod idle;
pub mod iommu;
pub mod ipc;
pub mod kaslr;
pub mod log;
pub mod mem;
pub mod nospec;
pub mod object;
pub mod panic_screen;
pub mod preempt;
pub mod rootserver;
pub mod sched;
pub mod smp;
pub mod sync;
pub mod syscall;
pub mod time;
pub mod trace;
pub mod virt;

use boot::{BootParams, Region};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn early_init(params: &BootParams, window: Region) {
    let mut free = params.ram.clone();
    params.reserved.iter().for_each(|r| free.remove(*r));
    free.remove(mem::kernel_phys_region());
    if let Some(initrd) = params.initrd {
        free.remove(initrd);
    }
    let mut aligned = boot::RegionSet::new();
    free.iter().map(|r| r.align_inward(mem::PAGE_SIZE)).for_each(|r| {
        aligned.add(r);
    });
    mem::frames::init(aligned, window);
}

pub fn kmain(mut params: BootParams) -> ! {
    log::configure(params.cmdline);
    time::configure(params.cmdline);
    trace::configure(params.cmdline);
    gdb::configure(params.cmdline);
    fpu::configure(params.cmdline);
    idle::configure(params.cmdline);
    iommu::configure(params.cmdline);
    cluster::configure(params.cmdline);
    boot_screen::configure(params.cmdline);
    kprintln!();
    kdebug!("log level {:?}", log::level());
    kprintln!(
        "MicroHX {} ({}) - HamixOS microkernel, abi {}.{}",
        VERSION,
        arch::NAME,
        microhx_abi::VERSION_MAJOR,
        microhx_abi::VERSION_MINOR
    );
    kprintln!("config {}: {}", config::NAME, config::SUMMARY);
    if params.loader.is_empty() {
        kprintln!("boot protocol: {}", params.protocol);
    } else {
        kprintln!("boot protocol: {} from {}", params.protocol, params.loader);
    }
    if let Some(fb) = params.framebuffer {
        kprintln!(
            "framebuffer {}x{} at {:#x}, stride {}, format {}",
            fb.width,
            fb.height,
            fb.base,
            fb.stride,
            fb.format
        );
    }
    if !params.cmdline.is_empty() {
        kprintln!("cmdline: {}", params.cmdline);
    }
    kaslr::report();
    for r in params.ram.iter() {
        kdebug!("ram      [{:#014x} - {:#014x}]", r.start, r.end);
    }
    for r in params.reserved.iter() {
        kdebug!("reserved [{:#014x} - {:#014x}]", r.start, r.end);
    }
    if let Some(r) = params.initrd {
        kprintln!("initrd   [{:#014x} - {:#014x}]", r.start, r.end);
    }
    mem::kspace::build_final(&mut params);
    framebuffer::init(params.framebuffer);
    log::attach_screen();
    if params.cmdline.split_ascii_whitespace().any(|a| a == PANIC_TEST) {
        panic!("requested by {PANIC_TEST} on the command line");
    }
    kprintln!(
        "kernel address space active, {} KiB free, physmap at {:#x}, device window at {:#x}",
        mem::frames::free_regions().total() / 1024,
        mem::physmap_base(),
        mem::kspace::device_window().start
    );
    arch::init(&params);
    fpu::init();
    kprintln!("fpu: {}, {} switching", arch::fpu::describe(), fpu::mode().name());
    gdb::boot();
    object::vspace::init();
    iommu::init(&params);
    virt::init(&params);
    smp::init_boot(&params);
    smp::start_secondaries(&params);
    cluster::setup();
    log::advance_screen(microhx_boot::splash::ROOT_TASK);
    rootserver::create(&params);
    sched::exit_kernel()
}

const PANIC_TEST: &str = "panic_test";

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    console::reclaim_for_panic();
    match info.location() {
        Some(l) => {
            kerror!("\n*** microhx panic at {}:{}: {}", l.file(), l.line(), info.message());
            panic_screen::show(format_args!(
                "panicked at {}:{}: {}",
                l.file(),
                l.line(),
                info.message()
            ));
        }
        None => {
            kerror!("\n*** microhx panic: {}", info.message());
            panic_screen::show(format_args!("panicked: {}", info.message()));
        }
    }
    gdb::panicked();
    arch::halt()
}
