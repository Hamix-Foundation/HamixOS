use crate::elf::{Image, PT_DYNAMIC};

const DT_NULL: usize = 0;
const DT_RELA: usize = 7;
const DT_RELASZ: usize = 8;
const DT_RELAENT: usize = 9;
const DT_REL: usize = 17;
const DT_RELR: usize = 36;
const RELA_SIZE: usize = 24;
const TYPE_MASK: usize = 0xffff_ffff;

#[cfg(target_arch = "x86_64")]
const R_RELATIVE: usize = 8;
#[cfg(target_arch = "aarch64")]
const R_RELATIVE: usize = 1027;
#[cfg(target_arch = "riscv64")]
const R_RELATIVE: usize = 3;

struct Table {
    start: usize,
    size: usize,
    entry: usize,
}

unsafe fn word(addr: usize) -> usize {
    unsafe { core::ptr::read(addr as *const usize) }
}

unsafe fn rela_table(dynamic: usize, bias: usize) -> Option<Table> {
    let mut table = Table {
        start: 0,
        size: 0,
        entry: RELA_SIZE,
    };
    let mut at = dynamic;
    loop {
        let (tag, value) = unsafe { (word(at), word(at.wrapping_add(8))) };
        match tag {
            DT_NULL => return Some(table),
            DT_RELA => table.start = bias.wrapping_add(value),
            DT_RELASZ => table.size = value,
            DT_RELAENT => table.entry = value,
            DT_REL | DT_RELR => return None,
            _ => {}
        }
        at = at.wrapping_add(16);
    }
}

pub unsafe extern "C" fn relocate(header: usize, dynamic: usize) {
    let image = unsafe { Image::at(header) };
    let Some(segment) = image.segment(PT_DYNAMIC) else {
        crate::trap()
    };
    let bias = dynamic.wrapping_sub(segment.vaddr);
    let Some(table) = (unsafe { rela_table(dynamic, bias) }) else {
        crate::trap()
    };
    if table.entry != RELA_SIZE {
        crate::trap()
    }
    let mut at = table.start;
    let end = table.start.wrapping_add(table.size);
    while at < end {
        let (offset, info, addend) = unsafe { (word(at), word(at.wrapping_add(8)), word(at.wrapping_add(16))) };
        if info & TYPE_MASK != R_RELATIVE {
            crate::trap()
        }
        let target = bias.wrapping_add(offset) as *mut usize;
        let value = bias.wrapping_add(addend);
        if unsafe { core::ptr::read(target) } != value {
            unsafe { core::ptr::write(target, value) };
        }
        at = at.wrapping_add(RELA_SIZE);
    }
}
