use core::arch::{asm, global_asm};

use super::cpu;
use crate::fault::Fault;
use crate::sched;
use crate::sync::Global;

global_asm!(include_str!("trap.S"), options(att_syntax));

unsafe extern "C" {
    static x86_64_vector_base: u8;
    fn x86_64_restore_user(ctx: *mut usize) -> !;
    fn x86_64_sysret_user(ctx: *mut usize) -> !;
    fn x86_64_idle(stack: usize) -> !;
    fn x86_64_syscall_entry();
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Gate {
    off_lo: u16,
    sel: u16,
    ist: u8,
    attr: u8,
    off_mid: u16,
    off_hi: u32,
    zero: u32,
}

#[unsafe(link_section = ".entry.data")]
static IDT: Global<[Gate; 256]> = Global::new(
    [Gate {
        off_lo: 0,
        sel: 0,
        ist: 0,
        attr: 0,
        off_mid: 0,
        off_hi: 0,
        zero: 0,
    }; 256],
);

#[repr(C, packed)]
struct Pointer {
    limit: u16,
    base: u64,
}

pub fn syscall_entry() -> usize {
    x86_64_syscall_entry as *const () as usize
}

pub fn init() {
    build();
    load();
}

fn build() {
    let base = &raw const x86_64_vector_base as usize;
    for (i, g) in IDT.get().iter_mut().enumerate() {
        let h = base + i * 16;
        *g = Gate {
            off_lo: h as u16,
            sel: cpu::KERNEL_CS,
            ist: if matches!(i, 2 | 8 | 18) { 1 } else { 0 },
            attr: 0x8e,
            off_mid: (h >> 16) as u16,
            off_hi: (h >> 32) as u32,
            zero: 0,
        };
    }
}

pub fn load() {
    let ptr = Pointer {
        limit: (core::mem::size_of::<[Gate; 256]>() - 1) as u16,
        base: IDT.as_ptr() as u64,
    };
    unsafe { asm!("lidt [{}]", in(reg) &ptr, options(nostack)) };
}

#[repr(C)]
pub struct KernelFrame {
    pub regs: [usize; 15],
    pub vector: usize,
    pub error: usize,
    pub rip: usize,
    pub cs: usize,
    pub rflags: usize,
    pub rsp: usize,
    pub ss: usize,
}

#[unsafe(no_mangle)]
extern "C" fn x86_64_kernel_trap(f: &mut KernelFrame) {
    if f.vector == super::lapic::SPURIOUS_VECTOR {
        crate::entry::nothing();
    }
    if f.vector >= 32 {
        crate::entry::irq(f.vector - 32);
    }
    if matches!(f.vector, 1 | 3) && crate::gdb::trap(f, f.vector == 1) {
        return;
    }
    crate::backtrace::print(f.regs[8]);
    panic!(
        "kernel exception {} (error {:#x}) at {:#x}, cr2 {:#x}, rsp {:#x}",
        f.vector,
        f.error,
        f.rip,
        cpu::cr2(),
        f.rsp
    );
}

#[unsafe(no_mangle)]
extern "C" fn x86_64_user_trap() -> ! {
    debug_assert!(
        !cpu::user_access_open(),
        "a user trap left user memory open to the kernel"
    );
    let t = sched::current().expect("user trap without a current thread");
    let v = t.ctx.vector;
    let pc = t.ctx.rip;
    match v {
        14 => {
            let e = t.ctx.error;
            crate::entry::user_fault(Fault::Vm {
                addr: cpu::cr2(),
                pc,
                write: e & 2 != 0,
                exec: e & 16 != 0,
            })
        }
        7 => crate::entry::fpu_trap(Fault::Exception { code: v, pc, info: 0 }),
        0..=31 => crate::entry::user_fault(Fault::Exception {
            code: v,
            pc,
            info: t.ctx.error,
        }),
        super::lapic::SPURIOUS_VECTOR => crate::entry::nothing(),
        _ => crate::entry::irq(v - 32),
    }
}

#[unsafe(no_mangle)]
extern "C" fn x86_64_syscall() -> ! {
    let t = sched::current().expect("syscall without a current thread");
    crate::entry::syscall(t)
}

pub fn return_to_user(t: &mut crate::object::tcb::Tcb) -> ! {
    let ctx = &mut t.ctx;
    ctx.keep_pc_canonical();
    let end = ctx as *mut _ as usize + core::mem::size_of::<super::UserContext>();
    let p = cpu::this();
    if p.ctx_end != end {
        p.ctx_end = end;
        if !super::mmu::kpti() {
            cpu::tss().rsp[0] = end as u64;
        }
    }
    super::mmu::prepare_exit();
    cpu::wrmsr(cpu::MSR_FS_BASE, ctx.fs_base as u64);
    cpu::wrmsr(cpu::MSR_KERNEL_GS_BASE, ctx.gs_base as u64);
    if ctx.rcx == ctx.rip && ctx.r11 == ctx.rflags {
        unsafe { x86_64_sysret_user(&mut ctx.r15) }
    } else {
        unsafe { x86_64_restore_user(&mut ctx.r15) }
    }
}

pub fn idt_base() -> u64 {
    IDT.as_ptr() as u64
}

pub fn idle() -> ! {
    unsafe { x86_64_idle(cpu::kernel_stack_top()) }
}
