use core::arch::asm;

use crate::mem::paging::{self, Attr, MemKind};

static mut LEVELS: usize = 4;
static mut KPTI: bool = false;
static mut TRAMP: bool = false;

const TRAMP_OFFSET: usize = 0x1000;
const TCR_A1: usize = 1 << 22;

unsafe extern "C" {
    static __entry_text_start: u8;
    static __entry_text_end: u8;
}

pub fn levels() -> usize {
    unsafe { LEVELS }
}

pub fn detect() {
    let tcr: usize;
    unsafe {
        asm!("mrs {}, tcr_el1", out(reg) tcr, options(nostack, nomem));
        LEVELS = if tcr >> 59 & 1 != 0 { 5 } else { 4 };
    }
}

fn lpa2() -> bool {
    levels() == 5
}

pub fn root_entries() -> usize {
    if lpa2() { 16 } else { 512 }
}

fn encode(pa: usize) -> u64 {
    let pa = pa as u64;
    if lpa2() {
        (pa & ADDR_52) | ((pa >> 50) & 3) << 8
    } else {
        pa
    }
}

pub fn kpti() -> bool {
    unsafe { KPTI }
}

fn meltdown_prone() -> bool {
    const SAFE: [(usize, usize); 12] = [
        (0x41, 0xd03),
        (0x41, 0xd04),
        (0x41, 0xd05),
        (0x41, 0xd07),
        (0x41, 0xd08),
        (0x41, 0xd09),
        (0x41, 0xd46),
        (0x42, 0x100),
        (0x48, 0xd01),
        (0x51, 0x801),
        (0x51, 0x803),
        (0x51, 0x805),
    ];
    let (pfr0, midr): (usize, usize);
    unsafe {
        asm!("mrs {}, id_aa64pfr0_el1", out(reg) pfr0, options(nostack, nomem));
        asm!("mrs {}, midr_el1", out(reg) midr, options(nostack, nomem));
    }
    pfr0 >> 60 == 0 && !SAFE.contains(&((midr >> 24) & 0xff, (midr >> 4) & 0xfff))
}

pub fn select_final(cmdline: &str) {
    let on = match cmdline.split_whitespace().find_map(|a| a.strip_prefix("kpti=")) {
        Some("on") => true,
        Some("off") => false,
        _ => meltdown_prone(),
    };
    unsafe { KPTI = on };
}

pub fn alloc_kernel_root() -> Option<usize> {
    if kpti() {
        crate::mem::frames::alloc(2 * TRAMP_OFFSET, 2 * TRAMP_OFFSET)
    } else {
        crate::mem::frames::alloc_page()
    }
}

fn build_tramp(root: usize) {
    let tramp = root + TRAMP_OFFSET;
    let start = &raw const __entry_text_start as usize;
    let end = &raw const __entry_text_end as usize;
    paging::map_range(
        tramp,
        start,
        crate::mem::virt_to_phys(start),
        end - start,
        Attr::KERNEL_RX,
        &mut crate::mem::frames::alloc_page,
    )
    .expect("map the kpti trampoline");
    let kernel = crate::mem::kernel_image();
    assert!(
        paging::walk(tramp, start).is_some()
            && paging::walk(tramp, kernel.text.start).is_none()
            && paging::walk(tramp, kernel.rodata.start).is_none()
            && paging::walk(tramp, kernel.data.start).is_none()
            && paging::walk(tramp, crate::mem::phys_to_virt(root)).is_none()
            && paging::walk(tramp, crate::mem::kspace::device_window().start).is_none(),
        "kpti trampoline exposes the kernel"
    );
    crate::kprintln!(
        "kpti: ttbr1 at el0 maps only the {} KiB trampoline",
        (end - start) / 1024
    );
}

const VALID: u64 = 1 << 0;
const TABLE: u64 = 1 << 1;
const ATTR_NORMAL: u64 = 1 << 2;
const ATTR_NONCACHEABLE: u64 = 2 << 2;
const AP_EL0: u64 = 1 << 6;
const AP_RO: u64 = 1 << 7;
const SH_INNER: u64 = 3 << 8;
const AF: u64 = 1 << 10;
const NG: u64 = 1 << 11;
const PXN: u64 = 1 << 53;
const UXN: u64 = 1 << 54;
const ADDR: u64 = 0x0000_ffff_ffff_f000;
const ADDR_52: u64 = 0x0003_ffff_ffff_f000;

pub fn can_leaf(level: usize) -> bool {
    (levels() - 3..levels()).contains(&level)
}

pub fn is_valid(e: u64) -> bool {
    e & VALID != 0
}

pub fn is_table(e: u64, level: usize) -> bool {
    e & (VALID | TABLE) == (VALID | TABLE) && level < levels() - 1
}

pub fn entry_pa(e: u64) -> usize {
    if lpa2() {
        ((e & ADDR_52) | ((e >> 8) & 3) << 50) as usize
    } else {
        (e & ADDR) as usize
    }
}

pub fn make_table(pa: usize, _user: bool) -> u64 {
    encode(pa) | VALID | TABLE
}

pub fn make_leaf(pa: usize, level: usize, a: Attr) -> u64 {
    let mut e = encode(pa) | VALID | AF;
    if level == levels() - 1 {
        e |= TABLE;
    }
    match a.kind {
        MemKind::Normal if lpa2() => e |= ATTR_NORMAL,
        MemKind::Normal => e |= ATTR_NORMAL | SH_INNER,
        MemKind::WriteCombine => e |= ATTR_NONCACHEABLE,
        MemKind::Device => e |= PXN | UXN,
    }
    if !a.write {
        e |= AP_RO;
    }
    if a.user {
        e |= AP_EL0 | NG | PXN;
        if !a.exec {
            e |= UXN;
        }
    } else {
        if !a.global || kpti() {
            e |= NG;
        }
        e |= UXN;
        if !a.exec {
            e |= PXN;
        }
    }
    e
}

pub fn leaf_attr(e: u64) -> (bool, bool) {
    (e & AP_RO == 0, e & UXN == 0)
}

pub fn activate_kernel(root: usize) {
    unsafe {
        if KPTI {
            asm!(
                "mrs {t}, tcr_el1",
                "orr {t}, {t}, {a1}",
                "msr tcr_el1, {t}",
                "isb",
                t = out(reg) _,
                a1 = in(reg) TCR_A1,
                options(nostack)
            );
        }
        asm!(
            "dsb ishst",
            "msr ttbr1_el1, {}",
            "isb",
            "tlbi vmalle1",
            "dsb ish",
            "isb",
            in(reg) root,
            options(nostack)
        );
        if KPTI && !TRAMP {
            TRAMP = true;
            build_tramp(root);
        }
    }
}

pub fn tags() -> usize {
    let mmfr0: usize;
    unsafe { asm!("mrs {}, id_aa64mmfr0_el1", out(reg) mmfr0, options(nostack, nomem)) };
    let hw = if (mmfr0 >> 4) & 0xf == 2 { 1 << 16 } else { 1 << 8 };
    if kpti() { hw / 2 } else { hw }
}

fn activate_kpti(root: usize, tag: usize, fresh: bool) {
    let kernel = crate::mem::kspace::root() | (2 * tag) << 48;
    unsafe {
        asm!(
            "dsb ishst",
            "msr ttbr0_el1, {r}",
            "msr ttbr1_el1, {k}",
            "isb",
            r = in(reg) root,
            k = in(reg) kernel,
            options(nostack)
        );
        if fresh {
            asm!(
                "tlbi aside1, {a}",
                "tlbi aside1, {b}",
                "dsb nsh",
                "isb",
                a = in(reg) (2 * tag) << 48,
                b = in(reg) (2 * tag + 1) << 48,
                options(nostack)
            );
        }
    }
}

pub fn activate(root: usize, tag: usize, fresh: bool) {
    if kpti() {
        return activate_kpti(root, tag, fresh);
    }
    let value = root | tag << 48;
    unsafe {
        if fresh {
            asm!(
                "dsb ishst",
                "msr ttbr0_el1, {v}",
                "isb",
                "tlbi aside1, {a}",
                "dsb nsh",
                "isb",
                v = in(reg) value,
                a = in(reg) tag << 48,
                options(nostack)
            )
        } else {
            asm!("dsb ishst", "msr ttbr0_el1, {}", "isb", in(reg) value, options(nostack))
        }
    }
}

pub fn flush_page(va: usize) {
    unsafe {
        asm!("dsb ishst", "tlbi vaae1is, {}", "dsb ish", "isb", in(reg) (va >> 12) & 0xfff_ffff_ffff, options(nostack))
    }
}

pub fn flush_all() {
    unsafe { asm!("dsb ishst", "tlbi vmalle1is", "dsb ish", "isb", options(nostack)) }
}

pub const SMALLEST_CACHE_LINE: usize = 16;

pub fn evict_cache(va: usize, len: usize) {
    for line in (va..va + len).step_by(cache_line()) {
        unsafe { asm!("dc civac, {}", in(reg) line, options(nostack)) };
    }
    unsafe { asm!("dsb sy", options(nostack)) };
}

fn cache_line() -> usize {
    let types: usize;
    unsafe { asm!("mrs {}, ctr_el0", out(reg) types, options(nomem, nostack, preserves_flags)) };
    let words = 1 << (types >> 16 & 0xf);
    (words * size_of::<u32>()).max(SMALLEST_CACHE_LINE)
}

pub fn init_user_root(_root: usize, _kernel_root: usize) {}
