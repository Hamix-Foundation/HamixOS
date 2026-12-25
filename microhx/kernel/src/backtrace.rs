use crate::arch::layout::KERNEL_VBASE;

pub fn print(mut fp: usize) {
    crate::kerror!("backtrace (link addresses):");
    for _ in 0..32 {
        if fp < KERNEL_VBASE || !fp.is_multiple_of(8) {
            break;
        }
        let (next, ret) = frame(fp);
        if ret == 0 {
            break;
        }
        crate::kerror!("  {:#x}", ret.wrapping_sub(crate::kaslr::slide()));
        fp = next;
    }
}

#[cfg(not(target_arch = "riscv64"))]
fn frame(fp: usize) -> (usize, usize) {
    unsafe { (*(fp as *const usize), *((fp + 8) as *const usize)) }
}

#[cfg(target_arch = "riscv64")]
fn frame(fp: usize) -> (usize, usize) {
    unsafe { (*((fp - 16) as *const usize), *((fp - 8) as *const usize)) }
}
