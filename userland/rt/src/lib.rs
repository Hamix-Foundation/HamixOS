#![no_std]
#![feature(thread_local)]

extern crate alloc;

pub mod cache;
pub mod context;
pub mod cpu;
pub mod cputime;
mod elf;
pub mod fault;
pub mod fork;
pub mod heap;
pub mod io;
pub mod ipc;
pub mod pages;
pub mod paging;
pub mod random;
mod reloc;
pub mod signal;
pub mod space;
mod start;
pub mod sync;
pub mod thread;
pub mod time;
pub mod tls;

pub use heap::{Usage, usage as heap_usage};
pub use hxabi;
pub use microhx_sys as sys;
pub use start::{abort, args, boot_info, environment, exit, lookup, main_stack, names, start_info};

#[inline(always)]
fn trap() -> ! {
    loop {
        unsafe {
            #[cfg(target_arch = "x86_64")]
            core::arch::asm!("ud2", options(nomem, nostack));
            #[cfg(target_arch = "aarch64")]
            core::arch::asm!("udf #0", options(nomem, nostack));
            #[cfg(target_arch = "riscv64")]
            core::arch::asm!("unimp", options(nomem, nostack));
        }
    }
}

#[macro_export]
macro_rules! main {
    ($entry:path) => {
        #[unsafe(no_mangle)]
        fn hxrt_main() -> i32 {
            $entry()
        }
    };
}
