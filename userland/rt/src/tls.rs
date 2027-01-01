use core::alloc::Layout as Allocation;
use core::sync::atomic::{AtomicUsize, Ordering};

use microhx_sys::abi::{CPtr, Error};

use crate::elf::{Image, PT_TLS};

const MIN_ALIGN: usize = 16;
const MAIN_BLOCK_BYTES: usize = 32 * 1024;
const MAIN_BLOCK_ALIGN: usize = 4096;

#[cfg(target_arch = "x86_64")]
const THREAD_CONTROL_BYTES: usize = 64;
#[cfg(target_arch = "aarch64")]
const THREAD_CONTROL_BYTES: usize = 16;
#[cfg(target_arch = "aarch64")]
const THREAD_DATA_AT: usize = THREAD_CONTROL_BYTES;
#[cfg(target_arch = "riscv64")]
const THREAD_DATA_AT: usize = 0;

#[derive(Clone, Copy)]
struct Template {
    image: usize,
    filesz: usize,
    memsz: usize,
    align: usize,
}

static IMAGE: AtomicUsize = AtomicUsize::new(0);
static FILESZ: AtomicUsize = AtomicUsize::new(0);
static MEMSZ: AtomicUsize = AtomicUsize::new(0);
static ALIGN: AtomicUsize = AtomicUsize::new(MIN_ALIGN);

static LOADED_IMAGE: AtomicUsize = AtomicUsize::new(0);
static LOADED_FILESZ: AtomicUsize = AtomicUsize::new(0);
static LOADED_OFFSET: AtomicUsize = AtomicUsize::new(0);

impl Template {
    fn from_image(image: Image) -> Self {
        match image.segment(PT_TLS) {
            Some(s) => Self {
                image: image.bias().wrapping_add(s.vaddr),
                filesz: s.filesz,
                memsz: s.memsz,
                align: s.align.max(1),
            },
            None => Self {
                image: 0,
                filesz: 0,
                memsz: 0,
                align: MIN_ALIGN,
            },
        }
    }

    fn load() -> Self {
        Self {
            image: IMAGE.load(Ordering::Relaxed),
            filesz: FILESZ.load(Ordering::Relaxed),
            memsz: MEMSZ.load(Ordering::Relaxed),
            align: ALIGN.load(Ordering::Relaxed),
        }
    }

    fn store(self) {
        IMAGE.store(self.image, Ordering::Relaxed);
        FILESZ.store(self.filesz, Ordering::Relaxed);
        MEMSZ.store(self.memsz, Ordering::Relaxed);
        ALIGN.store(self.align, Ordering::Relaxed);
    }

    fn valid(self) -> bool {
        self.filesz <= self.memsz && self.align.is_power_of_two() && self.memsz < isize::MAX as usize / 2
    }
}

#[derive(Clone, Copy)]
struct Shape {
    size: usize,
    align: usize,
    pointer: usize,
    data: usize,
}

impl Shape {
    #[cfg(target_arch = "x86_64")]
    fn of(t: Template) -> Self {
        let align = t.align.max(MIN_ALIGN);
        let span = t.memsz.next_multiple_of(t.align);
        let pointer = span.next_multiple_of(align);
        Self {
            size: pointer + THREAD_CONTROL_BYTES,
            align,
            pointer,
            data: pointer - span,
        }
    }

    #[cfg(target_arch = "aarch64")]
    fn of(t: Template) -> Self {
        let data = THREAD_CONTROL_BYTES.next_multiple_of(t.align);
        Self {
            size: data + t.memsz,
            align: t.align.max(MIN_ALIGN),
            pointer: 0,
            data,
        }
    }

    #[cfg(target_arch = "riscv64")]
    fn of(t: Template) -> Self {
        Self {
            size: t.memsz.max(1),
            align: t.align.max(MIN_ALIGN),
            pointer: 0,
            data: 0,
        }
    }
}

unsafe fn install(block: *mut u8, shape: Shape, t: Template) -> usize {
    unsafe {
        core::ptr::write_bytes(block, 0, shape.size);
        if t.filesz != 0 {
            core::ptr::copy_nonoverlapping(t.image as *const u8, block.add(shape.data), t.filesz);
        }
        let pointer = block.add(shape.pointer) as usize;
        copy_loaded_program(pointer);
        if cfg!(target_arch = "x86_64") {
            core::ptr::write(pointer as *mut usize, pointer);
        }
        pointer
    }
}

#[repr(C, align(4096))]
struct MainBlock([u8; MAIN_BLOCK_BYTES]);

static mut MAIN_BLOCK: MainBlock = MainBlock([0; MAIN_BLOCK_BYTES]);

pub(crate) fn init_main(image: Image, tcb: CPtr) {
    let t = Template::from_image(image);
    let shape = Shape::of(t);
    if !t.valid() || shape.size > MAIN_BLOCK_BYTES || shape.align > MAIN_BLOCK_ALIGN {
        crate::trap()
    }
    t.store();
    let pointer = unsafe { install((&raw mut MAIN_BLOCK).cast(), shape, t) };
    if microhx_sys::invoke::tcb_set_tls_base(tcb, pointer).is_err() {
        crate::trap()
    }
}

pub(crate) struct Block {
    memory: *mut u8,
    allocation: Allocation,
    pointer: usize,
}

unsafe impl Send for Block {}

impl Block {
    pub fn new() -> Result<Self, Error> {
        let t = Template::load();
        let shape = Shape::of(t);
        let allocation = Allocation::from_size_align(shape.size, shape.align).map_err(|_| Error::RangeError)?;
        let memory = unsafe { alloc::alloc::alloc(allocation) };
        if memory.is_null() {
            return Err(Error::NotEnoughMemory);
        }
        let pointer = unsafe { install(memory, shape, t) };
        Ok(Self {
            memory,
            allocation,
            pointer,
        })
    }

    pub fn pointer(&self) -> usize {
        self.pointer
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        unsafe { alloc::alloc::dealloc(self.memory, self.allocation) };
    }
}

unsafe fn copy_loaded_program(pointer: usize) {
    let filesz = LOADED_FILESZ.load(Ordering::Acquire);
    if filesz == 0 {
        return;
    }
    let image = LOADED_IMAGE.load(Ordering::Relaxed) as *const u8;
    let into = pointer.wrapping_add(LOADED_OFFSET.load(Ordering::Relaxed)) as *mut u8;
    unsafe { core::ptr::copy_nonoverlapping(image, into, filesz) };
}

pub struct StaticData {
    pub image: usize,
    pub filesz: usize,
    pub memsz: usize,
    pub align: usize,
}

#[cfg(target_arch = "x86_64")]
fn static_offset(data: &StaticData) -> usize {
    0usize.wrapping_sub(data.memsz.next_multiple_of(data.align))
}

#[cfg(not(target_arch = "x86_64"))]
fn static_offset(data: &StaticData) -> usize {
    THREAD_DATA_AT.next_multiple_of(data.align)
}

pub unsafe fn adopt_program_data(data: StaticData, reserve: *mut u8, reserve_bytes: usize) -> Result<(), Error> {
    let fits = data.align.is_power_of_two()
        && data.filesz <= data.memsz
        && data.memsz <= reserve_bytes
        && data.align <= Template::load().align.max(MIN_ALIGN);
    if !fits {
        return Err(Error::RangeError);
    }
    let pointer = current_pointer();
    let offset = static_offset(&data);
    let start = pointer.wrapping_add(offset);
    let end = start.wrapping_add(data.memsz);
    let limit = if cfg!(target_arch = "x86_64") {
        pointer
    } else {
        reserve as usize + reserve_bytes
    };
    let lowest = if cfg!(target_arch = "x86_64") {
        reserve as usize
    } else {
        pointer
    };
    if start < lowest || end > limit {
        return Err(Error::RangeError);
    }
    LOADED_IMAGE.store(data.image, Ordering::Relaxed);
    LOADED_OFFSET.store(offset, Ordering::Relaxed);
    LOADED_FILESZ.store(data.filesz, Ordering::Release);
    unsafe { copy_loaded_program(pointer) };
    Ok(())
}

pub fn current_data() -> usize {
    let shape = Shape::of(Template::load());
    current_pointer() - shape.pointer + shape.data
}

pub(crate) fn current_pointer() -> usize {
    let pointer: usize;
    unsafe {
        #[cfg(target_arch = "x86_64")]
        core::arch::asm!("mov {}, fs:[0]", out(reg) pointer, options(nostack, readonly, preserves_flags));
        #[cfg(target_arch = "aarch64")]
        core::arch::asm!("mrs {}, tpidr_el0", out(reg) pointer, options(nostack, nomem, preserves_flags));
        #[cfg(target_arch = "riscv64")]
        core::arch::asm!("mv {}, tp", out(reg) pointer, options(nostack, nomem, preserves_flags));
    }
    pointer
}
