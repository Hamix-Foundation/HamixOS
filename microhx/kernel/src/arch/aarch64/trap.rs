use core::arch::{asm, global_asm};

use crate::fault::Fault;
use crate::object::tcb::Tcb;
use crate::sched;
use crate::sync::Global;

global_asm!(include_str!("trap.S"));

unsafe extern "C" {
    static aarch64_vectors: u8;
    static aarch64_tramp_vectors: u8;
    static boot_stack_top: u8;
    fn aarch64_restore_user(ctx: *mut super::UserContext) -> !;
    fn aarch64_restore_user_kpti(ctx: *mut super::UserContext) -> !;
    fn aarch64_idle(stack: usize) -> !;
}

const MAX: usize = crate::smp::MAX_CPUS;
const KSTACK_SIZE: usize = 32768;

#[repr(C)]
pub struct PerCpu {
    kstack_top: usize,
    id: usize,
    bhb_loops: usize,
    bp_call: usize,
}

const _: () = {
    assert!(core::mem::offset_of!(PerCpu, bhb_loops) == 16);
    assert!(core::mem::offset_of!(PerCpu, bp_call) == 24);
};

static PERCPU: Global<[PerCpu; MAX]> = Global::new(
    [const {
        PerCpu {
            kstack_top: 0,
            id: 0,
            bhb_loops: 0,
            bp_call: 0,
        }
    }; MAX],
);

#[repr(C, align(16))]
struct Stack([u8; KSTACK_SIZE]);
static KERNEL_STACKS: Global<[Stack; MAX]> = Global::new([const { Stack([0; KSTACK_SIZE]) }; MAX]);

pub fn ap_stack_top(cpu: usize) -> usize {
    KERNEL_STACKS.as_ptr() as usize + (cpu + 1) * KSTACK_SIZE
}

fn this() -> &'static PerCpu {
    let p: usize;
    unsafe { asm!("mrs {}, tpidr_el1", out(reg) p, options(nostack, nomem, preserves_flags)) };
    unsafe { &*(p as *const PerCpu) }
}

pub fn cpu_id() -> usize {
    this().id
}

pub fn kernel_stack_top() -> usize {
    this().kstack_top
}

pub fn early(cpu: usize) {
    let p = &mut PERCPU.get()[cpu];
    p.id = cpu;
    p.kstack_top = if cpu == 0 {
        &raw const boot_stack_top as usize
    } else {
        ap_stack_top(cpu)
    };
    unsafe { asm!("msr tpidr_el1, {}", "isb", in(reg) p as *mut PerCpu as usize, options(nostack)) };
}

pub fn bhb_loops() -> usize {
    this().bhb_loops
}

const CNTKCTL_EL0PCTEN: usize = 1 << 0;
const CNTKCTL_EL0VCTEN: usize = 1 << 1;
const CNTKCTL_EL0VTEN: usize = 1 << 8;
const CNTKCTL_EL0PTEN: usize = 1 << 9;
const MDSCR_TDCC: usize = 1 << 12;
const PMU_ABSENT: usize = 0;
const PMU_IMPLEMENTATION_DEFINED: usize = 0xf;

fn close_user_controls() {
    let (mut counters, mut debug, features): (usize, usize, usize);
    unsafe {
        asm!("mrs {}, cntkctl_el1", out(reg) counters, options(nostack, nomem));
        asm!("mrs {}, mdscr_el1", out(reg) debug, options(nostack, nomem));
        asm!("mrs {}, id_aa64dfr0_el1", out(reg) features, options(nostack, nomem));
    }
    counters &= !(CNTKCTL_EL0PCTEN | CNTKCTL_EL0VTEN | CNTKCTL_EL0PTEN);
    counters |= CNTKCTL_EL0VCTEN;
    debug |= MDSCR_TDCC;
    unsafe {
        asm!("msr cntkctl_el1, {}", in(reg) counters, options(nostack));
        asm!("msr mdscr_el1, {}", in(reg) debug, options(nostack));
        if !matches!((features >> 8) & 0xf, PMU_ABSENT | PMU_IMPLEMENTATION_DEFINED) {
            asm!("msr pmuserenr_el0, xzr", options(nostack));
        }
    }
}

pub fn init() {
    close_user_controls();
    let (bhb, call) = super::spec::init_local();
    let me = &mut PERCPU.get()[cpu_id()];
    me.bhb_loops = bhb;
    me.bp_call = call;
    let vectors = if super::mmu::kpti() {
        &raw const aarch64_tramp_vectors
    } else {
        &raw const aarch64_vectors
    };
    unsafe {
        asm!(
            "msr vbar_el1, {v}",
            "isb",
            v = in(reg) vectors as usize,
            options(nostack)
        );
    }
}

const EC_FP_ACCESS: usize = 0x07;
const EC_SVC64: usize = 0x15;
const EC_SVE_ACCESS: usize = 0x19;
const EC_IABT_LOW: usize = 0x20;
const EC_DABT_LOW: usize = 0x24;

#[unsafe(no_mangle)]
extern "C" fn aarch64_user_sync() -> ! {
    let t = sched::current().expect("user trap without a current thread");
    let esr = t.ctx.esr;
    let (pc, far) = (t.ctx.pc, t.ctx.far);
    match esr >> 26 {
        EC_SVC64 => crate::entry::syscall(t),
        EC_FP_ACCESS => crate::entry::fpu_trap(Fault::Exception {
            code: EC_FP_ACCESS,
            pc,
            info: esr,
        }),
        EC_SVE_ACCESS => crate::entry::vector_trap(Fault::Exception {
            code: EC_SVE_ACCESS,
            pc,
            info: esr,
        }),
        EC_IABT_LOW => crate::entry::user_fault(Fault::Vm {
            addr: far,
            pc,
            write: false,
            exec: true,
        }),
        EC_DABT_LOW => crate::entry::user_fault(Fault::Vm {
            addr: far,
            pc,
            write: esr & (1 << 6) != 0,
            exec: false,
        }),
        ec => crate::entry::user_fault(Fault::Exception {
            code: ec,
            pc,
            info: esr,
        }),
    }
}

#[unsafe(no_mangle)]
extern "C" fn aarch64_user_irq() -> ! {
    super::irq::dispatch()
}

#[unsafe(no_mangle)]
extern "C" fn aarch64_kernel_irq() -> ! {
    super::irq::dispatch()
}

#[unsafe(no_mangle)]
extern "C" fn aarch64_user_serror() -> ! {
    let t = sched::current().expect("serror without a current thread");
    crate::entry::user_fault(Fault::Exception {
        code: 0x2f,
        pc: t.ctx.pc,
        info: t.ctx.esr,
    })
}

#[repr(C)]
pub struct KernelFrame {
    pub x: [usize; 31],
    pub sp: usize,
    pub pc: usize,
    pub spsr: usize,
}

const EC_BRK64: usize = 0x3c;
const EC_STEP_SAME_EL: usize = 0x33;

#[unsafe(no_mangle)]
extern "C" fn aarch64_kernel_sync(f: &mut KernelFrame) {
    let esr: usize;
    let far: usize;
    unsafe {
        asm!("mrs {}, esr_el1", out(reg) esr, options(nostack, nomem));
        asm!("mrs {}, far_el1", out(reg) far, options(nostack, nomem));
    }
    let ec = esr >> 26;
    if matches!(ec, EC_BRK64 | EC_STEP_SAME_EL) && crate::gdb::trap(f, ec == EC_STEP_SAME_EL) {
        return;
    }
    aarch64_kernel_fault(esr, f.pc, far, f.x[29]);
}

#[unsafe(no_mangle)]
extern "C" fn aarch64_kernel_fault(esr: usize, elr: usize, far: usize, fp: usize) -> ! {
    if fp != 0 {
        crate::backtrace::print(fp);
    }
    panic!(
        "kernel exception: esr {esr:#x} (class {:#x}) at {elr:#x}, far {far:#x}",
        esr >> 26
    );
}

pub fn return_to_user(t: &mut Tcb) -> ! {
    if super::mmu::kpti() {
        unsafe { aarch64_restore_user_kpti(&mut t.ctx) }
    } else {
        unsafe { aarch64_restore_user(&mut t.ctx) }
    }
}

pub fn idle() -> ! {
    unsafe { aarch64_idle(kernel_stack_top()) }
}
