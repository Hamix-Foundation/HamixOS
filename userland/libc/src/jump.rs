use core::ffi::c_int;
use core::mem::offset_of;
use core::ptr::{addr_of, addr_of_mut, null, null_mut};

use crate::signal::{SIG_BLOCK, SIG_SETMASK, SigSet, sigprocmask};

const SAVED_REGISTERS: usize = 26;

#[repr(C)]
pub struct JumpBuffer {
    registers: [u64; SAVED_REGISTERS],
    mask_saved: u64,
    mask: SigSet,
    spare: [u64; 3],
}

const _: () = assert!(size_of::<JumpBuffer>() == 32 * 8);

const MASK_SAVED: usize = offset_of!(JumpBuffer, mask_saved);

pub unsafe extern "C" fn save_mask(buffer: *mut JumpBuffer, save: c_int) -> c_int {
    let saved = save != 0 && unsafe { sigprocmask(SIG_BLOCK, null(), addr_of_mut!((*buffer).mask)) } == 0;
    unsafe { (*buffer).mask_saved = u64::from(saved) };
    0
}

const fn nonzero(value: c_int) -> c_int {
    if value == 0 { 1 } else { value }
}

pub unsafe fn restore_mask(buffer: *const JumpBuffer) {
    if unsafe { (*buffer).mask_saved } != 0 {
        unsafe { sigprocmask(SIG_SETMASK, addr_of!((*buffer).mask), null_mut()) };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn longjmp(buffer: *mut JumpBuffer, value: c_int) -> ! {
    unsafe {
        restore_mask(buffer);
        resume(buffer, nonzero(value))
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn siglongjmp(buffer: *mut JumpBuffer, value: c_int) -> ! {
    unsafe { longjmp(buffer, value) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn _longjmp(buffer: *mut JumpBuffer, value: c_int) -> ! {
    unsafe { resume(buffer, nonzero(value)) }
}

pub struct Entry {
    pub start: usize,
    pub stack: usize,
    pub function: usize,
    pub arguments: usize,
    pub context: usize,
}

#[cfg(target_arch = "x86_64")]
mod slot {
    pub const START: usize = 7;
    pub const STACK: usize = 6;
    pub const FUNCTION: usize = 0;
    pub const ARGUMENTS: usize = 1;
    pub const CONTEXT: usize = 2;
}

#[cfg(target_arch = "aarch64")]
mod slot {
    pub const START: usize = 11;
    pub const STACK: usize = 12;
    pub const FUNCTION: usize = 0;
    pub const ARGUMENTS: usize = 1;
    pub const CONTEXT: usize = 2;
}

#[cfg(target_arch = "riscv64")]
mod slot {
    pub const START: usize = 0;
    pub const STACK: usize = 1;
    pub const FUNCTION: usize = 3;
    pub const ARGUMENTS: usize = 4;
    pub const CONTEXT: usize = 5;
}

impl JumpBuffer {
    pub fn enter_at(&mut self, entry: &Entry) {
        self.registers = [0; SAVED_REGISTERS];
        self.registers[slot::START] = entry.start as u64;
        self.registers[slot::STACK] = entry.stack as u64;
        self.registers[slot::FUNCTION] = entry.function as u64;
        self.registers[slot::ARGUMENTS] = entry.arguments as u64;
        self.registers[slot::CONTEXT] = entry.context as u64;
    }
}

#[cfg(target_arch = "x86_64")]
macro_rules! save_registers {
    () => {
        "mov [rdi], rbx
        mov [rdi + 8], rbp
        mov [rdi + 16], r12
        mov [rdi + 24], r13
        mov [rdi + 32], r14
        mov [rdi + 40], r15
        lea rdx, [rsp + 8]
        mov [rdi + 48], rdx
        mov rdx, [rsp]
        mov [rdi + 56], rdx"
    };
}

#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn setjmp(buffer: *mut JumpBuffer) -> c_int {
    core::arch::naked_asm!(save_registers!(), "mov esi, 1", "jmp {save}", save = sym save_mask)
}

#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigsetjmp(buffer: *mut JumpBuffer, save: c_int) -> c_int {
    core::arch::naked_asm!(save_registers!(), "jmp {save}", save = sym save_mask)
}

#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _setjmp(buffer: *mut JumpBuffer) -> c_int {
    core::arch::naked_asm!(
        save_registers!(),
        "mov qword ptr [rdi + {saved}], 0",
        "xor eax, eax",
        "ret",
        saved = const MASK_SAVED,
    )
}

#[cfg(target_arch = "x86_64")]
#[unsafe(naked)]
pub unsafe extern "C" fn resume(buffer: *const JumpBuffer, value: c_int) -> ! {
    core::arch::naked_asm!(
        "mov eax, esi",
        "mov rbx, [rdi]",
        "mov rbp, [rdi + 8]",
        "mov r12, [rdi + 16]",
        "mov r13, [rdi + 24]",
        "mov r14, [rdi + 32]",
        "mov r15, [rdi + 40]",
        "mov rsp, [rdi + 48]",
        "jmp qword ptr [rdi + 56]",
    )
}

#[cfg(target_arch = "aarch64")]
macro_rules! save_registers {
    () => {
        "stp x19, x20, [x0, #0]
        stp x21, x22, [x0, #16]
        stp x23, x24, [x0, #32]
        stp x25, x26, [x0, #48]
        stp x27, x28, [x0, #64]
        stp x29, x30, [x0, #80]
        mov x2, sp
        str x2, [x0, #96]
        stp d8, d9, [x0, #104]
        stp d10, d11, [x0, #120]
        stp d12, d13, [x0, #136]
        stp d14, d15, [x0, #152]"
    };
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn setjmp(buffer: *mut JumpBuffer) -> c_int {
    core::arch::naked_asm!(save_registers!(), "mov w1, #1", "b {save}", save = sym save_mask)
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigsetjmp(buffer: *mut JumpBuffer, save: c_int) -> c_int {
    core::arch::naked_asm!(save_registers!(), "b {save}", save = sym save_mask)
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _setjmp(buffer: *mut JumpBuffer) -> c_int {
    core::arch::naked_asm!(
        save_registers!(),
        "str xzr, [x0, #{saved}]",
        "mov w0, #0",
        "ret",
        saved = const MASK_SAVED,
    )
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
pub unsafe extern "C" fn resume(buffer: *const JumpBuffer, value: c_int) -> ! {
    core::arch::naked_asm!(
        "ldp x19, x20, [x0, #0]",
        "ldp x21, x22, [x0, #16]",
        "ldp x23, x24, [x0, #32]",
        "ldp x25, x26, [x0, #48]",
        "ldp x27, x28, [x0, #64]",
        "ldp x29, x30, [x0, #80]",
        "ldr x2, [x0, #96]",
        "mov sp, x2",
        "ldp d8, d9, [x0, #104]",
        "ldp d10, d11, [x0, #120]",
        "ldp d12, d13, [x0, #136]",
        "ldp d14, d15, [x0, #152]",
        "mov w0, w1",
        "ret",
    )
}

#[cfg(target_arch = "riscv64")]
macro_rules! save_registers {
    () => {
        "sd ra, 0(a0)
        sd sp, 8(a0)
        sd s0, 16(a0)
        sd s1, 24(a0)
        sd s2, 32(a0)
        sd s3, 40(a0)
        sd s4, 48(a0)
        sd s5, 56(a0)
        sd s6, 64(a0)
        sd s7, 72(a0)
        sd s8, 80(a0)
        sd s9, 88(a0)
        sd s10, 96(a0)
        sd s11, 104(a0)
        fsd fs0, 112(a0)
        fsd fs1, 120(a0)
        fsd fs2, 128(a0)
        fsd fs3, 136(a0)
        fsd fs4, 144(a0)
        fsd fs5, 152(a0)
        fsd fs6, 160(a0)
        fsd fs7, 168(a0)
        fsd fs8, 176(a0)
        fsd fs9, 184(a0)
        fsd fs10, 192(a0)
        fsd fs11, 200(a0)"
    };
}

#[cfg(target_arch = "riscv64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn setjmp(buffer: *mut JumpBuffer) -> c_int {
    core::arch::naked_asm!(save_registers!(), "li a1, 1", "tail {save}", save = sym save_mask)
}

#[cfg(target_arch = "riscv64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigsetjmp(buffer: *mut JumpBuffer, save: c_int) -> c_int {
    core::arch::naked_asm!(save_registers!(), "tail {save}", save = sym save_mask)
}

#[cfg(target_arch = "riscv64")]
#[unsafe(naked)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn _setjmp(buffer: *mut JumpBuffer) -> c_int {
    core::arch::naked_asm!(
        save_registers!(),
        "sd zero, {saved}(a0)",
        "li a0, 0",
        "ret",
        saved = const MASK_SAVED,
    )
}

#[cfg(target_arch = "riscv64")]
#[unsafe(naked)]
pub unsafe extern "C" fn resume(buffer: *const JumpBuffer, value: c_int) -> ! {
    core::arch::naked_asm!(
        "ld ra, 0(a0)",
        "ld sp, 8(a0)",
        "ld s0, 16(a0)",
        "ld s1, 24(a0)",
        "ld s2, 32(a0)",
        "ld s3, 40(a0)",
        "ld s4, 48(a0)",
        "ld s5, 56(a0)",
        "ld s6, 64(a0)",
        "ld s7, 72(a0)",
        "ld s8, 80(a0)",
        "ld s9, 88(a0)",
        "ld s10, 96(a0)",
        "ld s11, 104(a0)",
        "fld fs0, 112(a0)",
        "fld fs1, 120(a0)",
        "fld fs2, 128(a0)",
        "fld fs3, 136(a0)",
        "fld fs4, 144(a0)",
        "fld fs5, 152(a0)",
        "fld fs6, 160(a0)",
        "fld fs7, 168(a0)",
        "fld fs8, 176(a0)",
        "fld fs9, 184(a0)",
        "fld fs10, 192(a0)",
        "fld fs11, 200(a0)",
        "mv a0, a1",
        "ret",
    )
}

pub(crate) use save_registers;
