use core::arch::asm;

use crate::mem::paging::{Attr, MemKind};

static mut LEVELS: usize = 4;

pub fn root_entries() -> usize {
    512
}

pub fn levels() -> usize {
    unsafe { LEVELS }
}

static mut KPTI: bool = false;
const NOFLUSH: usize = 1 << 63;
const KERNEL_PCID: usize = 4095;
static mut SKIM: usize = 0;

unsafe extern "C" {
    static __entry_text_start: u8;
    static __entry_text_end: u8;
    static __entry_data_start: u8;
    static __entry_data_end: u8;
}

pub fn kpti() -> bool {
    unsafe { KPTI }
}

fn meltdown_prone() -> bool {
    let v = core::arch::x86_64::__cpuid(0);
    let intel = v.ebx == 0x756e_6547 && v.edx == 0x4965_6e69 && v.ecx == 0x6c65_746e;
    if !intel {
        return false;
    }
    if core::arch::x86_64::__cpuid_count(7, 0).edx & (1 << 29) == 0 {
        return true;
    }
    super::cpu::rdmsr(0x10a) & 1 == 0
}

pub fn select_final(cmdline: &str) {
    let on = match cmdline.split_whitespace().find_map(|a| a.strip_prefix("kpti=")) {
        Some("on") => true,
        Some("off") => false,
        _ => meltdown_prone(),
    };
    unsafe { KPTI = on };
}

fn build_skim() -> usize {
    use crate::mem::paging;
    let root = crate::mem::frames::alloc_page().expect("kpti root");
    let windows = [
        (
            &raw const __entry_text_start,
            &raw const __entry_text_end,
            Attr::KERNEL_RX,
        ),
        (
            &raw const __entry_data_start,
            &raw const __entry_data_end,
            Attr::KERNEL_RW,
        ),
    ];
    for (start, end, attr) in windows {
        let (start, end) = (start as usize, end as usize);
        paging::map_range(
            root,
            start,
            crate::mem::virt_to_phys(start),
            end - start,
            attr,
            &mut crate::mem::frames::alloc_page,
        )
        .expect("map the kpti entry window");
    }
    let entry = super::trap::syscall_entry();
    let kernel = crate::mem::kernel_image();
    assert!(
        paging::walk(root, entry).is_some()
            && paging::walk(root, crate::mem::physmap_base() + crate::mem::virt_to_phys(entry)).is_none()
            && paging::walk(root, kernel.rodata.start).is_none()
            && paging::walk(root, crate::mem::kspace::root() + crate::mem::physmap_base()).is_none(),
        "kpti entry window exposes the kernel"
    );
    let bytes = (&raw const __entry_text_end as usize - &raw const __entry_text_start as usize)
        + (&raw const __entry_data_end as usize - &raw const __entry_data_start as usize);
    crate::kprintln!("kpti: user page tables map only the {} KiB entry window", bytes / 1024);
    root
}
pub const KERNEL_ROOT_SPLIT: usize = 256;

const P: u64 = 1 << 0;
const W: u64 = 1 << 1;
const U: u64 = 1 << 2;
const PWT: u64 = 1 << 3;
const PCD: u64 = 1 << 4;
const PS: u64 = 1 << 7;
const G: u64 = 1 << 8;
const NX: u64 = 1 << 63;
const ADDR: u64 = 0x000f_ffff_ffff_f000;

static mut HUGE_1G: bool = false;
static mut TAGS: usize = 0;

pub fn detect() {
    let r = core::arch::x86_64::__cpuid(0x8000_0001);
    let cr4: usize;
    unsafe {
        asm!("mov {}, cr4", out(reg) cr4, options(nostack, nomem));
        HUGE_1G = r.edx & (1 << 26) != 0;
        LEVELS = if cr4 & 1 << 12 != 0 { 5 } else { 4 };
    }
}

pub fn can_leaf(level: usize) -> bool {
    match (level + 4).wrapping_sub(levels()) {
        1 => unsafe { HUGE_1G },
        2 | 3 => true,
        _ => false,
    }
}

pub fn is_valid(e: u64) -> bool {
    e & P != 0
}

pub fn is_table(e: u64, level: usize) -> bool {
    e & P != 0 && (level + 3 < levels() || e & PS == 0) && level < levels() - 1
}

pub fn entry_pa(e: u64) -> usize {
    (e & ADDR) as usize
}

pub fn make_table(pa: usize, _user: bool) -> u64 {
    pa as u64 | P | W | U
}

pub fn make_leaf(pa: usize, level: usize, a: Attr) -> u64 {
    let mut e = pa as u64 | P;
    if level < levels() - 1 {
        e |= PS;
    }
    if a.write {
        e |= W;
    }
    if a.user {
        e |= U;
    }
    if a.global && !a.user && !kpti() {
        e |= G;
    }
    if !a.exec {
        e |= NX;
    }
    match a.kind {
        MemKind::Device => e |= PCD | PWT,
        MemKind::WriteCombine => e |= PWT,
        MemKind::Normal => {}
    }
    e
}

pub fn leaf_attr(e: u64) -> (bool, bool) {
    (e & W != 0, e & NX == 0)
}

pub fn tags() -> usize {
    unsafe { TAGS }
}

pub fn activate(root: usize, tag: usize, fresh: bool) {
    super::spec::address_space_switch();
    if kpti() {
        super::cpu::this().user_cr3 = if tags() > 1 {
            root | tag | if fresh { 0 } else { NOFLUSH }
        } else {
            root
        };
        return;
    }
    let keep = if fresh { 0 } else { 1 << 63 };
    unsafe { asm!("mov cr3, {}", in(reg) root | tag | keep, options(nostack)) }
}

pub fn current_root() -> usize {
    let v: usize;
    unsafe { asm!("mov {}, cr3", out(reg) v, options(nostack, nomem)) };
    v & ADDR as usize
}

pub fn activate_kernel(root: usize) {
    unsafe { asm!("mov cr3, {}", in(reg) root, options(nostack)) };
    flush_all();
    let pcid = core::arch::x86_64::__cpuid(1).ecx & (1 << 17) != 0;
    if pcid {
        unsafe {
            let cr4: usize;
            asm!("mov {}, cr4", out(reg) cr4, options(nostack, nomem));
            asm!("mov cr4, {}", in(reg) cr4 | 1 << 17, options(nostack));
            TAGS = 4096;
        }
    }
    if kpti() {
        unsafe {
            if SKIM == 0 {
                SKIM = build_skim();
            }
        }
        let p = super::cpu::this();
        p.kernel_cr3 = if pcid { root | KERNEL_PCID | NOFLUSH } else { root };
        p.user_cr3 = p.kernel_cr3;
        if pcid {
            unsafe { asm!("mov cr3, {}", in(reg) root | KERNEL_PCID, options(nostack)) };
            flush_all();
        }
    }
}

pub fn prepare_exit() {
    if kpti() {
        let p = super::cpu::this();
        p.exit_cr3 = p.user_cr3;
        if tags() > 1 {
            p.user_cr3 |= NOFLUSH;
        }
    }
}

pub fn flush_page(va: usize) {
    if kpti() && tags() > 1 {
        super::cpu::this().user_cr3 &= !NOFLUSH;
    }
    unsafe { asm!("invlpg [{}]", in(reg) va, options(nostack)) }
}

pub fn flush_all() {
    unsafe {
        let cr4: usize;
        asm!("mov {}, cr4", out(reg) cr4, options(nostack, nomem));
        asm!("mov cr4, {}", in(reg) cr4 & !(1 << 7), options(nostack));
        asm!("mov cr4, {}", in(reg) cr4, options(nostack));
    }
}

pub fn evict_cache(_va: usize, _len: usize) {}

pub fn init_user_root(root: usize, kernel_root: usize) {
    let dst = crate::mem::paging::table(root);
    let src = crate::mem::paging::table(if kpti() { unsafe { SKIM } } else { kernel_root });
    dst[KERNEL_ROOT_SPLIT..].copy_from_slice(&src[KERNEL_ROOT_SPLIT..]);
}

pub fn alloc_kernel_root() -> Option<usize> {
    crate::mem::frames::alloc_page()
}
