use super::{fpu, sbi, timer, trap};

unsafe extern "C" {
    static mut riscv_ap_stack: usize;
    fn riscv_secondary_entry();
}

pub fn cpu_id() -> usize {
    trap::cpu_id()
}

pub fn send_ipi(cpu: usize) {
    sbi::send_ipi(crate::smp::hw_id(cpu));
}

pub fn start(index: usize, hart: usize) -> bool {
    if !sbi::probe(sbi::EXT_HSM) {
        return false;
    }
    unsafe { riscv_ap_stack = trap::ap_stack_top(index) };
    let entry = crate::mem::virt_to_phys(riscv_secondary_entry as *const () as usize);
    sbi::call(sbi::EXT_HSM, 0, hart, entry, index).error == 0
}

#[unsafe(no_mangle)]
extern "C" fn riscv64_secondary(_hart: usize, index: usize) -> ! {
    super::mmu::activate_kernel(crate::mem::kspace::root());
    trap::early(index);
    trap::init();
    timer::start_local();
    fpu::init();
    crate::smp::secondary_main()
}
