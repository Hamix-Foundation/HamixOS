use core::arch::asm;

use crate::mem::paging::Attr;

pub const KERNEL_ROOT_SPLIT: usize = 256;
const BOOT_LEVELS: usize = 3;
const KERNEL_ROOT_INDEX: usize = 510;

const V: u64 = 1 << 0;
const R: u64 = 1 << 1;
const W: u64 = 1 << 2;
const X: u64 = 1 << 3;
const U: u64 = 1 << 4;
const G: u64 = 1 << 5;
const A: u64 = 1 << 6;
const D: u64 = 1 << 7;
const PPN_MASK: u64 = 0x003f_ffff_ffff_fc00;
const SATP_MODE_SHIFT: usize = 60;
const SATP_ASID_SHIFT: usize = 44;

static mut TAGS: usize = 0;
static mut LEVELS: usize = BOOT_LEVELS;

#[repr(C, align(4096))]
struct Table([u64; 512]);

static PROBE: crate::sync::Global<[Table; 3]> = crate::sync::Global::new([const { Table([0; 512]) }; 3]);

unsafe extern "C" {
    static boot_root: u8;
}

pub fn root_entries() -> usize {
    512
}

pub fn levels() -> usize {
    unsafe { LEVELS }
}

pub fn name() -> &'static str {
    match levels() {
        5 => "sv57",
        4 => "sv48",
        _ => "sv39",
    }
}

fn satp_mode() -> usize {
    (levels() + 5) << SATP_MODE_SHIFT
}

fn try_mode(levels: usize, root: usize) -> bool {
    let new = (levels + 5) << SATP_MODE_SHIFT | (root >> 12);
    let back: usize;
    unsafe {
        asm!(
            "csrr {old}, satp",
            "csrw satp, {new}",
            "sfence.vma",
            "csrr {back}, satp",
            "csrw satp, {old}",
            "sfence.vma",
            old = out(reg) _,
            new = in(reg) new,
            back = lateout(reg) back,
            options(nostack)
        );
    }
    back >> SATP_MODE_SHIFT == levels + 5
}

pub fn select_final(_cmdline: &str) {
    let probe = PROBE.get();
    let pa = |t: &Table| crate::mem::virt_to_phys(t as *const Table as usize);
    let boot = unsafe { &*(&raw const boot_root as *const [u64; 512]) };
    probe[0].0[KERNEL_ROOT_INDEX] = boot[KERNEL_ROOT_INDEX];
    probe[1].0[511] = make_table(pa(&probe[0]), false);
    probe[2].0[511] = make_table(pa(&probe[1]), false);
    let roots = [(5, pa(&probe[2])), (4, pa(&probe[1]))];
    let chosen = roots
        .iter()
        .find(|&&(l, root)| try_mode(l, root))
        .map_or(BOOT_LEVELS, |&(l, _)| l);
    unsafe { LEVELS = chosen };
}

pub fn can_leaf(_level: usize) -> bool {
    true
}

pub fn is_valid(e: u64) -> bool {
    e & V != 0
}

pub fn is_table(e: u64, level: usize) -> bool {
    e & V != 0 && e & (R | W | X) == 0 && level < levels() - 1
}

pub fn entry_pa(e: u64) -> usize {
    (((e & PPN_MASK) >> 10) << 12) as usize
}

pub fn make_table(pa: usize, _user: bool) -> u64 {
    ((pa as u64 >> 12) << 10) | V
}

pub fn make_leaf(pa: usize, _level: usize, a: Attr) -> u64 {
    let mut e = ((pa as u64 >> 12) << 10) | V | R | A | D;
    if a.write {
        e |= W;
    }
    if a.exec {
        e |= X;
    }
    if a.user {
        e |= U;
    } else if a.global {
        e |= G;
    }
    e
}

pub fn leaf_attr(e: u64) -> (bool, bool) {
    (e & W != 0, e & X != 0)
}

pub fn tags() -> usize {
    unsafe { TAGS }
}

pub fn activate(root: usize, tag: usize, fresh: bool) {
    let value = satp_mode() | tag << SATP_ASID_SHIFT | (root >> 12);
    unsafe {
        if fresh {
            asm!("csrw satp, {}", "sfence.vma zero, {}", in(reg) value, in(reg) tag, options(nostack))
        } else {
            asm!("csrw satp, {}", in(reg) value, options(nostack))
        }
    }
}

pub fn activate_kernel(root: usize) {
    let probe = satp_mode() | 0xffff << SATP_ASID_SHIFT | (root >> 12);
    let back: usize;
    unsafe {
        asm!("csrw satp, {}", "csrr {}, satp", "sfence.vma", in(reg) probe, out(reg) back, options(nostack));
        asm!("csrw satp, {}", "sfence.vma", in(reg) satp_mode() | (root >> 12), options(nostack));
        TAGS = 1 << ((back >> SATP_ASID_SHIFT) & 0xffff).count_ones();
    }
}

pub fn flush_page(va: usize) {
    unsafe { asm!("sfence.vma {}, zero", in(reg) va, options(nostack)) }
}

pub fn flush_all() {
    unsafe { asm!("sfence.vma", options(nostack)) }
}

pub fn evict_cache(_va: usize, _len: usize) {}

pub fn init_user_root(root: usize, kernel_root: usize) {
    let dst = crate::mem::paging::table(root);
    let src = crate::mem::paging::table(kernel_root);
    dst[KERNEL_ROOT_SPLIT..].copy_from_slice(&src[KERNEL_ROOT_SPLIT..]);
}

pub fn alloc_kernel_root() -> Option<usize> {
    crate::mem::frames::alloc_page()
}
