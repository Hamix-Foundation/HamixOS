use core::ffi::{c_int, c_long, c_void};
use core::ptr::{addr_of, addr_of_mut, null_mut};

use crate::errno::{self, EINVAL, Errno};
use crate::jump::{Entry, JumpBuffer, restore_mask, resume, save_mask, save_registers};
use crate::signal::StackT;

const STACK_ALIGN: usize = 16;

#[cfg(target_arch = "x86_64")]
const ARGUMENTS: usize = 6;
#[cfg(not(target_arch = "x86_64"))]
const ARGUMENTS: usize = 8;

#[repr(C)]
pub struct Context {
    saved: JumpBuffer,
    uc_stack: StackT,
    uc_link: *mut Context,
    flags: c_int,
    arguments: [c_long; ARGUMENTS],
}

const _: () = assert!(core::mem::offset_of!(Context, saved) == 0);
const _: () = assert!(size_of::<Context>() <= 48 * 8);

const UNUSABLE: c_int = 1;

unsafe extern "C" fn finish(context: *mut Context) -> ! {
    let next = unsafe { (*context).uc_link };
    if !next.is_null() {
        unsafe { setcontext(next) };
    }
    crate::pthread::pthread_exit(null_mut())
}

#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
unsafe extern "C" fn enter() -> ! {
    core::arch::naked_asm!(
        "mov rdi, [rbp]",
        "mov rsi, [rbp + 8]",
        "mov rdx, [rbp + 16]",
        "mov rcx, [rbp + 24]",
        "mov r8, [rbp + 32]",
        "mov r9, [rbp + 40]",
        "xor ebp, ebp",
        "call rbx",
        "mov rdi, r12",
        "call {finish}",
        finish = sym finish,
    )
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
unsafe extern "C" fn enter() -> ! {
    core::arch::naked_asm!(
        "ldp x0, x1, [x20]",
        "ldp x2, x3, [x20, #16]",
        "ldp x4, x5, [x20, #32]",
        "ldp x6, x7, [x20, #48]",
        "mov x29, #0",
        "blr x19",
        "mov x0, x21",
        "bl {finish}",
        finish = sym finish,
    )
}

#[cfg(target_arch = "riscv64")]
#[unsafe(naked)]
unsafe extern "C" fn enter() -> ! {
    core::arch::naked_asm!(
        "ld a0, 0(s2)",
        "ld a1, 8(s2)",
        "ld a2, 16(s2)",
        "ld a3, 24(s2)",
        "ld a4, 32(s2)",
        "ld a5, 40(s2)",
        "ld a6, 48(s2)",
        "ld a7, 56(s2)",
        "jalr s1",
        "mv a0, s3",
        "call {finish}",
        finish = sym finish,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn makecontext(context: *mut Context, function: *const c_void, count: c_int, mut args: ...) {
    let c = unsafe { &mut *context };
    let count = match usize::try_from(count) {
        Ok(count) if count <= ARGUMENTS => count,
        _ => {
            c.flags = UNUSABLE;
            return;
        }
    };
    for slot in &mut c.arguments[..count] {
        *slot = unsafe { args.next_arg::<c_long>() };
    }
    c.flags = 0;
    let top = (c.uc_stack.ss_sp as usize + c.uc_stack.ss_size) & !(STACK_ALIGN - 1);
    c.saved.enter_at(&Entry {
        start: enter as *const () as usize,
        stack: top,
        function: function as usize,
        arguments: c.arguments.as_ptr() as usize,
        context: context as usize,
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn setcontext(context: *const Context) -> c_int {
    if context.is_null() || unsafe { (*context).flags } != 0 {
        return errno::status(Err(Errno(EINVAL)));
    }
    unsafe {
        let saved = addr_of!((*context).saved);
        restore_mask(saved);
        resume(saved, 0)
    }
}

unsafe extern "C" fn finish_capture(context: *mut Context) -> c_int {
    unsafe {
        (*context).flags = 0;
        save_mask(addr_of_mut!((*context).saved), 1)
    }
}

unsafe extern "C" fn switch(current: *mut Context, next: *const Context) -> c_int {
    unsafe {
        finish_capture(current);
        setcontext(next)
    }
}

#[cfg(target_arch = "x86_64")]
macro_rules! tail_to {
    () => {
        "jmp {target}"
    };
}

#[cfg(target_arch = "aarch64")]
macro_rules! tail_to {
    () => {
        "b {target}"
    };
}

#[cfg(target_arch = "riscv64")]
macro_rules! tail_to {
    () => {
        "tail {target}"
    };
}

#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn getcontext(context: *mut Context) -> c_int {
    core::arch::naked_asm!(save_registers!(), tail_to!(), target = sym finish_capture)
}

#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn swapcontext(current: *mut Context, next: *const Context) -> c_int {
    core::arch::naked_asm!(save_registers!(), tail_to!(), target = sym switch)
}
