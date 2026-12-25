use core::arch::{asm, global_asm};

use crate::fault::Fault;
use crate::object::tcb::Tcb;
use crate::sched;
use crate::sync::Global;

global_asm!(include_str!("trap.S"));

unsafe extern "C" {
    static boot_stack_top: u8;
    fn riscv_trap_entry();
    fn riscv_restore_user(ctx: *mut super::UserContext) -> !;
    fn riscv_idle(stack: usize) -> !;
}

const MAX: usize = crate::smp::MAX_CPUS;
const KSTACK_SIZE: usize = 32768;

#[repr(C)]
pub struct PerCpu {
    kstack_top: usize,
    id: usize,
}

static PERCPU: Global<[PerCpu; MAX]> = Global::new([const { PerCpu { kstack_top: 0, id: 0 } }; MAX]);

#[repr(C, align(16))]
struct Stack([u8; KSTACK_SIZE]);
static KERNEL_STACKS: Global<[Stack; MAX]> = Global::new([const { Stack([0; KSTACK_SIZE]) }; MAX]);

pub fn ap_stack_top(cpu: usize) -> usize {
    KERNEL_STACKS.as_ptr() as usize + (cpu + 1) * KSTACK_SIZE
}

fn this() -> *mut PerCpu {
    let p: usize;
    unsafe { asm!("mv {}, tp", out(reg) p, options(nostack, nomem, preserves_flags)) };
    p as *mut PerCpu
}

pub fn cpu_id() -> usize {
    unsafe { (*this()).id }
}

pub fn kernel_stack_top() -> usize {
    unsafe { (*this()).kstack_top }
}

pub fn early(cpu: usize) {
    let p = &mut PERCPU.get()[cpu];
    p.id = cpu;
    p.kstack_top = if cpu == 0 {
        &raw const boot_stack_top as usize
    } else {
        ap_stack_top(cpu)
    };
    unsafe { asm!("mv tp, {}", in(reg) p as *mut PerCpu as usize, options(nostack, nomem)) };
}

pub fn init() {
    unsafe {
        asm!(
            "csrw sscratch, zero",
            "csrs scounteren, {cnt}",
            "csrw stvec, {v}",
            "csrs sie, {mask}",
            v = in(reg) riscv_trap_entry as *const () as usize,
            mask = in(reg) (1usize << 1) | (1 << 5) | (1 << 9),
            cnt = in(reg) 7usize,
            options(nostack)
        );
    }
}

const INTERRUPT: usize = 1 << 63;
const IRQ_SOFT: usize = 1;
const IRQ_TIMER: usize = 5;
const IRQ_EXTERNAL: usize = 9;
const EXC_ILLEGAL: usize = 2;
const EXC_ECALL_U: usize = 8;
const EXC_INST_PAGE: usize = 12;
const EXC_LOAD_PAGE: usize = 13;
const EXC_STORE_PAGE: usize = 15;
const EXC_INST_ACCESS: usize = 1;
const EXC_LOAD_ACCESS: usize = 5;
const EXC_STORE_ACCESS: usize = 7;

fn interrupt(cause: usize) -> ! {
    match cause & !INTERRUPT {
        IRQ_SOFT => {
            unsafe { asm!("csrc sip, {}", in(reg) 1usize << IRQ_SOFT, options(nostack, nomem)) };
            crate::entry::irq(super::irq::IPI)
        }
        IRQ_TIMER => crate::entry::irq(super::timer::irq()),
        IRQ_EXTERNAL => super::irq::dispatch(),
        _ => crate::entry::nothing(),
    }
}

#[unsafe(no_mangle)]
extern "C" fn riscv_user_trap() -> ! {
    let t = sched::current().expect("user trap without a current thread");
    let cause = t.ctx.scause;
    if cause & INTERRUPT != 0 {
        interrupt(cause);
    }
    let (pc, addr) = (t.ctx.pc, t.ctx.stval);
    let vm = |write, exec| Fault::Vm { addr, pc, write, exec };
    match cause {
        EXC_ECALL_U => crate::entry::syscall(t),
        EXC_ILLEGAL if !super::fpu::is_open(&t.ctx) => crate::entry::fpu_trap(Fault::Exception {
            code: cause,
            pc,
            info: addr,
        }),
        EXC_ILLEGAL if !super::fpu::vector_open(&t.ctx) => crate::entry::vector_trap(Fault::Exception {
            code: cause,
            pc,
            info: addr,
        }),
        EXC_INST_PAGE | EXC_INST_ACCESS => crate::entry::user_fault(vm(false, true)),
        EXC_LOAD_PAGE | EXC_LOAD_ACCESS => crate::entry::user_fault(vm(false, false)),
        EXC_STORE_PAGE | EXC_STORE_ACCESS => crate::entry::user_fault(vm(true, false)),
        _ => crate::entry::user_fault(Fault::Exception {
            code: cause,
            pc,
            info: addr,
        }),
    }
}

#[repr(C)]
pub struct KernelFrame {
    pub x: [usize; 32],
    pub pc: usize,
    pub sstatus: usize,
}

const EXC_BREAKPOINT: usize = 3;

#[unsafe(no_mangle)]
extern "C" fn riscv_kernel_trap(f: &mut KernelFrame, cause: usize, tval: usize) {
    if cause & INTERRUPT != 0 {
        interrupt(cause);
    }
    if cause == EXC_BREAKPOINT && crate::gdb::trap(f, false) {
        return;
    }
    crate::backtrace::print(f.x[8]);
    panic!("kernel exception: scause {cause:#x} at {:#x}, stval {tval:#x}", f.pc);
}

pub fn return_to_user(t: &mut Tcb) -> ! {
    t.ctx.percpu = this() as usize;
    unsafe { riscv_restore_user(&mut t.ctx) }
}

pub fn idle() -> ! {
    unsafe { riscv_idle(kernel_stack_top()) }
}
