pub mod frames;
pub mod kspace;
pub mod paging;
pub mod ptable;

use core::sync::atomic::{AtomicUsize, Ordering};

use crate::arch::layout::{KERNEL_VBASE, PHYSMAP_BASE, kernel_window_phys};
use crate::boot::Region;

pub const PAGE_SIZE: usize = 4096;

unsafe extern "C" {
    static __kernel_start: u8;
    static __kernel_end: u8;
    static __rodata_start: u8;
    static __data_start: u8;
}

static PHYSMAP: AtomicUsize = AtomicUsize::new(PHYSMAP_BASE);

#[inline]
pub fn physmap_base() -> usize {
    PHYSMAP.load(Ordering::Relaxed)
}

pub fn move_physmap(base: usize) -> usize {
    PHYSMAP.swap(base, Ordering::Relaxed)
}

#[inline]
pub fn phys_to_virt(pa: usize) -> usize {
    pa + physmap_base()
}

#[inline]
pub fn virt_to_phys(va: usize) -> usize {
    if va >= KERNEL_VBASE {
        va - KERNEL_VBASE - crate::kaslr::slide() + kernel_window_phys()
    } else {
        va - physmap_base()
    }
}

#[inline]
pub fn phys_ptr<T>(pa: usize) -> *mut T {
    phys_to_virt(pa) as *mut T
}

pub const fn align_up(x: usize, a: usize) -> usize {
    (x + a - 1) & !(a - 1)
}

pub const fn align_down(x: usize, a: usize) -> usize {
    x & !(a - 1)
}

pub struct KernelImage {
    pub text: Region,
    pub rodata: Region,
    pub data: Region,
}

pub fn kernel_image() -> KernelImage {
    let s = &raw const __kernel_start as usize;
    let r = &raw const __rodata_start as usize;
    let d = &raw const __data_start as usize;
    let e = &raw const __kernel_end as usize;
    KernelImage {
        text: Region::new(s, r),
        rodata: Region::new(r, d),
        data: Region::new(d, e),
    }
}

pub fn kernel_phys_region() -> Region {
    let img = kernel_image();
    Region::new(virt_to_phys(img.text.start), virt_to_phys(img.data.end))
}
