use core::alloc::Layout;
use core::cell::RefCell;
use core::ffi::c_void;

use alloc::vec::Vec;

use super::elf::{Problem, Region, Segment};

pub const PROGRAM_MODULE: usize = 1;
pub const FIRST_LOADED_MODULE: usize = 2;
pub const MAX_MODULE: usize = (1 << MODULE_BITS) - 1;
pub const OFFSET_BIAS: usize = if cfg!(target_arch = "riscv64") { 0x800 } else { 0 };

const MODULE_BITS: u32 = 16;
const OFFSET_BITS: u32 = usize::BITS - MODULE_BITS;
const MIN_ALIGN: usize = 16;
const MAX_ALIGN: u64 = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Variable {
    pub module: usize,
    pub offset: usize,
}

impl Variable {
    #[cfg(target_arch = "aarch64")]
    pub const fn pack(self) -> usize {
        self.module << OFFSET_BITS | self.offset & ((1 << OFFSET_BITS) - 1)
    }

    #[cfg(target_arch = "aarch64")]
    const fn unpack(packed: usize) -> Self {
        Self {
            module: packed >> OFFSET_BITS,
            offset: packed & ((1 << OFFSET_BITS) - 1),
        }
    }

    pub fn address(self) -> usize {
        block_of(self.module).wrapping_add(self.offset)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Template {
    image: usize,
    file_bytes: usize,
    layout: Layout,
}

impl Template {
    pub fn parse(segment: &Segment, region: Region, bias: usize) -> Result<Self, Problem> {
        let image = bias.wrapping_add(segment.vaddr as usize);
        let file_bytes = segment.file_bytes as usize;
        let bytes = segment.memory_bytes as usize;
        if segment.file_bytes > segment.memory_bytes
            || segment.memory_bytes >> OFFSET_BITS != 0
            || segment.align > MAX_ALIGN
            || !region.contains(image, file_bytes)
        {
            return Err(Problem::BadLayout);
        }
        let layout = Layout::from_size_align(bytes.max(1), (segment.align as usize).max(MIN_ALIGN))
            .map_err(|_| Problem::BadLayout)?;
        Ok(Self {
            image,
            file_bytes,
            layout,
        })
    }
}

impl Template {
    pub fn static_data(&self) -> hxrt::tls::StaticData {
        hxrt::tls::StaticData {
            image: self.image,
            filesz: self.file_bytes,
            memsz: self.layout.size(),
            align: self.layout.align(),
        }
    }
}

struct Block {
    memory: *mut u8,
    layout: Layout,
}

impl Block {
    fn new(template: &Template) -> Option<Self> {
        let memory = unsafe { alloc::alloc::alloc_zeroed(template.layout) };
        if memory.is_null() {
            return None;
        }
        unsafe { core::ptr::copy_nonoverlapping(template.image as *const u8, memory, template.file_bytes) };
        Some(Self {
            memory,
            layout: template.layout,
        })
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        unsafe { alloc::alloc::dealloc(self.memory, self.layout) };
    }
}

#[thread_local]
static BLOCKS: RefCell<Vec<Option<Block>>> = RefCell::new(Vec::new());

fn known_block(slot: usize) -> Option<usize> {
    let blocks = BLOCKS.borrow();
    blocks.get(slot)?.as_ref().map(|b| b.memory as usize)
}

fn create_block(slot: usize) -> Option<usize> {
    let block = Block::new(&super::thread_template(slot)?)?;
    let address = block.memory as usize;
    let mut blocks = BLOCKS.borrow_mut();
    if blocks.len() <= slot {
        let missing = slot + 1 - blocks.len();
        blocks.try_reserve(missing).ok()?;
        blocks.resize_with(slot + 1, || None);
    }
    blocks[slot] = Some(block);
    Some(address)
}

fn block_of(module: usize) -> usize {
    let Some(slot) = module.checked_sub(FIRST_LOADED_MODULE) else {
        return hxrt::tls::current_data();
    };
    match known_block(slot).or_else(|| create_block(slot)) {
        Some(address) => address,
        None => crate::stdlib::abort(),
    }
}

pub fn release() {
    drop(BLOCKS.take());
}

#[repr(C)]
pub struct TlsIndex {
    module: usize,
    offset: usize,
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn __tls_get_addr(index: *const TlsIndex) -> *mut c_void {
    let TlsIndex { module, offset } = unsafe { index.read() };
    block_of(module).wrapping_add(offset).wrapping_add(OFFSET_BIAS) as *mut c_void
}

#[cfg(target_arch = "aarch64")]
extern "C" fn described_address(packed: usize) -> usize {
    Variable::unpack(packed).address()
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
pub extern "C" fn describe() {
    core::arch::naked_asm!(
        "sub sp, sp, #672",
        "stp x29, x30, [sp]",
        "stp x1, x2, [sp, #16]",
        "stp x3, x4, [sp, #32]",
        "stp x5, x6, [sp, #48]",
        "stp x7, x8, [sp, #64]",
        "stp x9, x10, [sp, #80]",
        "stp x11, x12, [sp, #96]",
        "stp x13, x14, [sp, #112]",
        "stp x15, x16, [sp, #128]",
        "stp x17, x18, [sp, #144]",
        "stp q0, q1, [sp, #160]",
        "stp q2, q3, [sp, #192]",
        "stp q4, q5, [sp, #224]",
        "stp q6, q7, [sp, #256]",
        "stp q8, q9, [sp, #288]",
        "stp q10, q11, [sp, #320]",
        "stp q12, q13, [sp, #352]",
        "stp q14, q15, [sp, #384]",
        "stp q16, q17, [sp, #416]",
        "stp q18, q19, [sp, #448]",
        "stp q20, q21, [sp, #480]",
        "stp q22, q23, [sp, #512]",
        "stp q24, q25, [sp, #544]",
        "stp q26, q27, [sp, #576]",
        "stp q28, q29, [sp, #608]",
        "stp q30, q31, [sp, #640]",
        "mov x29, sp",
        "ldr x0, [x0, #8]",
        "bl {resolve}",
        "mrs x1, tpidr_el0",
        "sub x0, x0, x1",
        "ldp q0, q1, [sp, #160]",
        "ldp q2, q3, [sp, #192]",
        "ldp q4, q5, [sp, #224]",
        "ldp q6, q7, [sp, #256]",
        "ldp q8, q9, [sp, #288]",
        "ldp q10, q11, [sp, #320]",
        "ldp q12, q13, [sp, #352]",
        "ldp q14, q15, [sp, #384]",
        "ldp q16, q17, [sp, #416]",
        "ldp q18, q19, [sp, #448]",
        "ldp q20, q21, [sp, #480]",
        "ldp q22, q23, [sp, #512]",
        "ldp q24, q25, [sp, #544]",
        "ldp q26, q27, [sp, #576]",
        "ldp q28, q29, [sp, #608]",
        "ldp q30, q31, [sp, #640]",
        "ldp x1, x2, [sp, #16]",
        "ldp x3, x4, [sp, #32]",
        "ldp x5, x6, [sp, #48]",
        "ldp x7, x8, [sp, #64]",
        "ldp x9, x10, [sp, #80]",
        "ldp x11, x12, [sp, #96]",
        "ldp x13, x14, [sp, #112]",
        "ldp x15, x16, [sp, #128]",
        "ldp x17, x18, [sp, #144]",
        "ldp x29, x30, [sp]",
        "add sp, sp, #672",
        "ret",
        resolve = sym described_address,
    )
}
