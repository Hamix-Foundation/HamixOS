use core::arch::global_asm;

use super::{cpu, fpu, lapic, mmu, trap};
use crate::mem::{paging, phys_ptr};

global_asm!(include_str!("ap.S"), options(att_syntax));

const TRAMP: usize = 0x8000;
const TRAMP_PML4: usize = 0x9000;
const TRAMP_PDPT: usize = 0xa000;
const TRAMP_PD: usize = 0xb000;
const TRAMP_PML5: usize = 0xc000;
const SIPI_VECTOR: u32 = (TRAMP >> 12) as u32;

unsafe extern "C" {
    static x86_64_ap_start: u8;
    static x86_64_ap_end: u8;
    static x86_64_ap_cr3: u8;
    static x86_64_ap_cr4: u8;
    static x86_64_ap_stack: u8;
    static x86_64_ap_index: u8;
    static x86_64_ap_entry: u8;
}

pub fn cpu_id() -> usize {
    cpu::id()
}

pub fn send_ipi(cpu: usize) {
    lapic::send_ipi(crate::smp::hw_id(cpu) as u32);
}

fn param(sym: *const u8, value: usize) {
    let off = sym as usize - &raw const x86_64_ap_start as usize;
    unsafe { *phys_ptr::<usize>(TRAMP + off) = value };
}

fn prepare_trampoline() -> usize {
    let start = &raw const x86_64_ap_start;
    let len = &raw const x86_64_ap_end as usize - start as usize;
    unsafe { core::ptr::copy_nonoverlapping(start, phys_ptr::<u8>(TRAMP), len) };
    let pml4 = paging::table(TRAMP_PML4);
    let pdpt = paging::table(TRAMP_PDPT);
    let pd = paging::table(TRAMP_PD);
    pml4.fill(0);
    pdpt.fill(0);
    pd.fill(0);
    pd[0] = 0x83;
    pdpt[0] = TRAMP_PD as u64 | 3;
    pml4[0] = TRAMP_PDPT as u64 | 3;
    let kernel = paging::table(crate::mem::kspace::root());
    let root = if mmu::levels() == 5 {
        let pml5 = paging::table(TRAMP_PML5);
        pml5.fill(0);
        pml5[0] = TRAMP_PML4 as u64 | 3;
        pml5
    } else {
        pml4
    };
    root[mmu::KERNEL_ROOT_SPLIT..].copy_from_slice(&kernel[mmu::KERNEL_ROOT_SPLIT..]);
    if mmu::levels() == 5 { TRAMP_PML5 } else { TRAMP_PML4 }
}

pub fn start(index: usize, hw: usize) -> bool {
    let root = prepare_trampoline();
    param(&raw const x86_64_ap_cr3, root);
    param(&raw const x86_64_ap_cr4, if mmu::levels() == 5 { 0x10a0 } else { 0xa0 });
    param(&raw const x86_64_ap_stack, cpu::ap_stack_top(index));
    param(&raw const x86_64_ap_index, index);
    param(&raw const x86_64_ap_entry, x86_64_ap_main as *const () as usize);
    let dest = hw as u32;
    lapic::send_icr(dest, 0x4500);
    lapic::wait_10ms();
    for _ in 0..2 {
        lapic::send_icr(dest, 0x4600 | SIPI_VECTOR);
        lapic::wait_10ms();
    }
    true
}

extern "C" fn x86_64_ap_main(index: usize) -> ! {
    cpu::early(index);
    mmu::activate_kernel(crate::mem::kspace::root());
    cpu::init();
    trap::load();
    lapic::enable();
    lapic::start_timer();
    fpu::init();
    crate::smp::secondary_main()
}
