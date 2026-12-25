#[cfg(target_arch = "x86_64")]
mod string_moves {
    use core::arch::asm;
    use core::arch::x86_64::{__cpuid, __cpuid_count};
    use core::sync::atomic::{AtomicUsize, Ordering};

    const EXTENDED_FEATURES: u32 = 7;
    const ENHANCED_REP: u32 = 1 << 9;
    const PROFITABLE_BYTES: usize = 2048;

    static THRESHOLD: AtomicUsize = AtomicUsize::new(usize::MAX);

    pub fn select() {
        let supported =
            __cpuid(0).eax >= EXTENDED_FEATURES && __cpuid_count(EXTENDED_FEATURES, 0).ebx & ENHANCED_REP != 0;
        if supported {
            THRESHOLD.store(PROFITABLE_BYTES, Ordering::Relaxed);
        }
    }

    #[inline(always)]
    fn profitable(count: usize) -> bool {
        count >= PROFITABLE_BYTES && count >= THRESHOLD.load(Ordering::Relaxed)
    }

    #[inline(always)]
    pub unsafe fn copy_forward(to: *mut u8, from: *const u8, count: usize) -> bool {
        let overlapping = (to as usize).wrapping_sub(from as usize) < count
            || (from as usize).wrapping_sub(to as usize) < size_of::<[u64; 8]>();
        if overlapping || !profitable(count) {
            return false;
        }
        unsafe {
            asm!(
                "rep movsb",
                inout("rcx") count => _,
                inout("rdi") to => _,
                inout("rsi") from => _,
                options(nostack, preserves_flags),
            )
        };
        true
    }

    #[inline(always)]
    pub unsafe fn fill(to: *mut u8, byte: u8, count: usize) -> bool {
        if !profitable(count) {
            return false;
        }
        unsafe {
            asm!(
                "rep stosb",
                inout("rcx") count => _,
                inout("rdi") to => _,
                in("al") byte,
                options(nostack, preserves_flags),
            )
        };
        true
    }
}

#[cfg(not(target_arch = "x86_64"))]
mod string_moves {
    pub fn select() {}

    #[inline(always)]
    pub unsafe fn copy_forward(_: *mut u8, _: *const u8, _: usize) -> bool {
        false
    }

    #[inline(always)]
    pub unsafe fn fill(_: *mut u8, _: u8, _: usize) -> bool {
        false
    }
}

pub use string_moves::select;
pub(crate) use string_moves::{copy_forward, fill};
