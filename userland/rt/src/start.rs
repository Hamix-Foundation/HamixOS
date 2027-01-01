use core::sync::atomic::{AtomicUsize, Ordering};

use hxabi::start::{self, MAIN_STACK_ABOVE_IPC_BUFFER, MAIN_STACK_PAGES, StartInfo};
use microhx_sys::Msg;
use microhx_sys::abi::bootinfo::extra::{ENTROPY, ENTROPY_BYTES};
use microhx_sys::abi::bootinfo::{BOOTINFO_MAGIC, SLOT_TCB};
use microhx_sys::abi::{self, BootInfo, CPtr};

use crate::elf::Image;
use crate::space::PAGE_SIZE;

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".section .text._start, \"ax\"",
    ".global _start",
    "_start:",
    "xor ebp, ebp",
    "mov r12, rdi",
    "and rsp, -16",
    "lea rdi, [rip + __ehdr_start]",
    "lea rsi, [rip + _DYNAMIC]",
    "call {relocate}",
    "lea rdi, [rip + __ehdr_start]",
    "mov rsi, r12",
    "call {start}",
    "ud2",
    relocate = sym crate::reloc::relocate,
    start = sym start,
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".section .text._start, \"ax\"",
    ".global _start",
    "_start:",
    "mov x29, xzr",
    "mov x30, xzr",
    "mov x19, x0",
    "adrp x0, __ehdr_start",
    "add x0, x0, :lo12:__ehdr_start",
    "adrp x1, _DYNAMIC",
    "add x1, x1, :lo12:_DYNAMIC",
    "bl {relocate}",
    "adrp x0, __ehdr_start",
    "add x0, x0, :lo12:__ehdr_start",
    "mov x1, x19",
    "bl {start}",
    "udf #0",
    relocate = sym crate::reloc::relocate,
    start = sym start,
);

#[cfg(target_arch = "riscv64")]
core::arch::global_asm!(
    ".section .text._start, \"ax\"",
    ".global _start",
    "_start:",
    "mv fp, zero",
    "mv ra, zero",
    "mv s1, a0",
    "andi sp, sp, -16",
    "lla a0, __ehdr_start",
    "lla a1, _DYNAMIC",
    "call {relocate}",
    "lla a0, __ehdr_start",
    "mv a1, s1",
    "call {start}",
    "unimp",
    relocate = sym crate::reloc::relocate,
    start = sym start,
);

unsafe extern "Rust" {
    fn hxrt_main() -> i32;
}

static BOOT_INFO: AtomicUsize = AtomicUsize::new(0);
static START_INFO: AtomicUsize = AtomicUsize::new(0);

pub fn boot_info() -> Option<&'static BootInfo> {
    match BOOT_INFO.load(Ordering::Acquire) {
        0 => None,
        bi => Some(unsafe { &*(bi as *const BootInfo) }),
    }
}

pub fn main_stack(start: &StartInfo) -> core::ops::Range<usize> {
    let bottom = start.ipc_buffer + MAIN_STACK_ABOVE_IPC_BUFFER;
    bottom..bottom + MAIN_STACK_PAGES * PAGE_SIZE
}

pub fn start_info() -> Option<&'static StartInfo> {
    match START_INFO.load(Ordering::Acquire) {
        0 => None,
        si => Some(unsafe { &*(si as *const StartInfo) }),
    }
}

pub fn args() -> impl Iterator<Item = &'static [u8]> {
    start_info().into_iter().flat_map(StartInfo::args)
}

pub fn names() -> impl Iterator<Item = (&'static [u8], CPtr)> {
    start_info().into_iter().flat_map(StartInfo::names)
}

pub fn lookup(name: &str) -> Option<CPtr> {
    start_info()?.lookup(name.as_bytes())
}

#[derive(Clone, Copy)]
enum Origin {
    Root(&'static BootInfo),
    Child(&'static StartInfo),
}

impl Origin {
    fn from_arg(arg: usize) -> Self {
        if arg == 0 || !arg.is_multiple_of(align_of::<BootInfo>().max(align_of::<StartInfo>())) {
            crate::trap()
        }
        match unsafe { core::ptr::read(arg as *const usize) } {
            BOOTINFO_MAGIC => {
                let bi = unsafe { &*(arg as *const BootInfo) };
                if !abi::compatible(bi.abi_version) {
                    crate::trap()
                }
                Self::Root(bi)
            }
            start::MAGIC => {
                let si = unsafe { &*(arg as *const StartInfo) };
                if !si.is_valid() {
                    crate::trap()
                }
                Self::Child(si)
            }
            _ => crate::trap(),
        }
    }

    fn sched_context(self) -> CPtr {
        match self {
            Self::Root(_) => microhx_sys::abi::bootinfo::SLOT_SCHED_CONTEXT,
            Self::Child(si) => si.sched_context,
        }
    }

    fn tcb(self) -> CPtr {
        match self {
            Self::Root(_) => SLOT_TCB,
            Self::Child(si) => si.tcb,
        }
    }

    fn ipc_buffer(self) -> usize {
        match self {
            Self::Root(bi) => bi.ipc_buffer,
            Self::Child(si) => si.ipc_buffer,
        }
    }

    fn publish(self) {
        match self {
            Self::Root(bi) => BOOT_INFO.store(bi as *const BootInfo as usize, Ordering::Release),
            Self::Child(si) => START_INFO.store(si as *const StartInfo as usize, Ordering::Release),
        }
    }

    fn seed(self) -> Option<&'static [u8]> {
        match self {
            Self::Root(bi) => microhx_sys::boot_records(bi)
                .record(ENTROPY)
                .filter(|e| e.len() >= ENTROPY_BYTES),
            Self::Child(si) => Some(&si.seed),
        }
    }

    fn init_space(self) -> Result<(), abi::Error> {
        match self {
            Self::Root(bi) => crate::space::init_root(bi),
            Self::Child(si) => crate::space::init_child(si),
        }
    }

    fn finish(self, code: i32) -> ! {
        match self {
            Self::Root(_) => crate::println!("hxrt: main returned {code}"),
            Self::Child(si) => microhx_sys::send(si.exit, &Msg::new(start::EXIT, &[code as isize as usize])),
        }
        let _ = microhx_sys::invoke::tcb_suspend(self.tcb());
        loop {
            let _ = microhx_sys::invoke::tcb_suspend(crate::thread::current_tcb());
        }
    }
}

extern "C" fn start(header: usize, arg: usize) -> ! {
    let image = unsafe { Image::at(header) };
    let origin = Origin::from_arg(arg);
    crate::tls::init_main(image, origin.tcb());
    run(origin)
}

#[inline(never)]
fn run(origin: Origin) -> ! {
    microhx_sys::set_ipc_buffer(origin.ipc_buffer());
    origin.publish();
    crate::thread::set_current(origin.tcb());
    crate::signal::set_main(origin.tcb());
    crate::random::seed(origin.seed());
    hxmem::select();
    let ready = origin
        .init_space()
        .and_then(|()| crate::random::attach())
        .and_then(|()| crate::heap::init())
        .and_then(|()| crate::pages::init())
        .and_then(|()| crate::io::init())
        .and_then(|()| crate::thread::init())
        .and_then(|()| crate::cputime::init())
        .and_then(|()| crate::time::init());
    if let Err(e) = ready {
        microhx_sys::println!("hxrt: cannot start: {e:?}");
        crate::trap()
    }
    crate::sync::set_processor_count(crate::space::cpus());
    crate::cputime::lead(origin.sched_context());
    crate::cputime::register(origin.sched_context(), crate::cputime::every_cpu());
    crate::cputime::own(origin.sched_context());
    let code = unsafe { hxrt_main() };
    origin.finish(code)
}

pub fn exit(code: i32) -> ! {
    let origin = match (start_info(), boot_info()) {
        (Some(si), _) => Origin::Child(si),
        (None, Some(bi)) => Origin::Root(bi),
        (None, None) => crate::trap(),
    };
    origin.finish(code)
}

pub fn abort() -> ! {
    crate::trap()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    microhx_sys::println!("hxrt: panic in thread {}: {info}", crate::thread::current_tcb());
    crate::trap()
}

pub fn environment() -> impl Iterator<Item = &'static [u8]> {
    start_info().into_iter().flat_map(StartInfo::environment)
}
