use core::mem::offset_of;
#[cfg(target_arch = "x86_64")]
use core::sync::atomic::{AtomicUsize, Ordering};

use super::Frame;

pub const FP_BYTES: usize = 544;

unsafe extern "C" {
    fn hxlibc_signal_trampoline();
}

pub fn entry() -> usize {
    hxlibc_signal_trampoline as *const () as usize
}

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".pushsection .text.hxlibc_signal_trampoline,\"ax\",@progbits",
    ".globl hxlibc_signal_trampoline",
    ".hidden hxlibc_signal_trampoline",
    "hxlibc_signal_trampoline:",
    "cld",
    "mov rbx, rsp",
    "mov rdi, rsp",
    "mov rcx, [rip + {vector_bytes}]",
    "test rcx, rcx",
    "jz 3f",
    "sub rsp, rcx",
    "and rsp, -64",
    "xor eax, eax",
    ".irp at,512,520,528,536,544,552,560,568",
    "mov [rsp + \\at], rax",
    ".endr",
    "mov eax, -1",
    "mov edx, -1",
    "xsave64 [rsp]",
    "call {dispatch}",
    "mov eax, -1",
    "mov edx, -1",
    "xrstor64 [rsp]",
    "mov rsp, rbx",
    "jmp 2f",
    "3:",
    "fxsave64 [rsp + {fp}]",
    "call {dispatch}",
    "fxrstor64 [rsp + {fp}]",
    "2:",
    "mov rax, [rsp + {number}]",
    "mov rdi, [rsp + {endpoint}]",
    "mov rsi, [rsp + {info}]",
    "mov rdx, rsp",
    "xor r12d, r12d",
    "syscall",
    "jmp 2b",
    ".popsection",
    fp = const offset_of!(Frame, fp),
    number = const offset_of!(Frame, call_number),
    endpoint = const offset_of!(Frame, endpoint),
    info = const offset_of!(Frame, info),
    dispatch = sym super::hxlibc_signal_dispatch,
    vector_bytes = sym VECTOR_BYTES,
);

#[cfg(target_arch = "x86_64")]
static VECTOR_BYTES: AtomicUsize = AtomicUsize::new(0);

#[cfg(target_arch = "x86_64")]
pub fn prepare() {
    use core::arch::x86_64::{__cpuid, __cpuid_count};
    const OS_SAVES_EXTENDED_STATE: u32 = 1 << 27;
    const EXTENDED_STATE_LEAF: u32 = 0xD;
    if __cpuid(1).ecx & OS_SAVES_EXTENDED_STATE != 0 {
        let enabled = __cpuid_count(EXTENDED_STATE_LEAF, 0).ebx as usize;
        VECTOR_BYTES.store(enabled, Ordering::Release);
    }
}

#[cfg(not(target_arch = "x86_64"))]
pub const fn prepare() {}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".pushsection .text.hxlibc_signal_trampoline,\"ax\",%progbits",
    ".globl hxlibc_signal_trampoline",
    ".hidden hxlibc_signal_trampoline",
    "hxlibc_signal_trampoline:",
    "mov x0, sp",
    "add x9, sp, #{fp}",
    "stp q0, q1, [x9, #0]",
    "stp q2, q3, [x9, #32]",
    "stp q4, q5, [x9, #64]",
    "stp q6, q7, [x9, #96]",
    "stp q8, q9, [x9, #128]",
    "stp q10, q11, [x9, #160]",
    "stp q12, q13, [x9, #192]",
    "stp q14, q15, [x9, #224]",
    "stp q16, q17, [x9, #256]",
    "stp q18, q19, [x9, #288]",
    "stp q20, q21, [x9, #320]",
    "stp q22, q23, [x9, #352]",
    "stp q24, q25, [x9, #384]",
    "stp q26, q27, [x9, #416]",
    "stp q28, q29, [x9, #448]",
    "stp q30, q31, [x9, #480]",
    "mrs x10, fpcr",
    "mrs x11, fpsr",
    "str x10, [x9, #512]",
    "str x11, [x9, #520]",
    "bl {dispatch}",
    "add x9, sp, #{fp}",
    "ldp q0, q1, [x9, #0]",
    "ldp q2, q3, [x9, #32]",
    "ldp q4, q5, [x9, #64]",
    "ldp q6, q7, [x9, #96]",
    "ldp q8, q9, [x9, #128]",
    "ldp q10, q11, [x9, #160]",
    "ldp q12, q13, [x9, #192]",
    "ldp q14, q15, [x9, #224]",
    "ldp q16, q17, [x9, #256]",
    "ldp q18, q19, [x9, #288]",
    "ldp q20, q21, [x9, #320]",
    "ldp q22, q23, [x9, #352]",
    "ldp q24, q25, [x9, #384]",
    "ldp q26, q27, [x9, #416]",
    "ldp q28, q29, [x9, #448]",
    "ldp q30, q31, [x9, #480]",
    "ldr x10, [x9, #512]",
    "ldr x11, [x9, #520]",
    "msr fpcr, x10",
    "msr fpsr, x11",
    "2:",
    "ldr x7, [sp, #{number}]",
    "ldr x0, [sp, #{endpoint}]",
    "ldr x1, [sp, #{info}]",
    "mov x2, sp",
    "mov x6, xzr",
    "svc #0",
    "b 2b",
    ".popsection",
    fp = const offset_of!(Frame, fp),
    number = const offset_of!(Frame, call_number),
    endpoint = const offset_of!(Frame, endpoint),
    info = const offset_of!(Frame, info),
    dispatch = sym super::hxlibc_signal_dispatch,
);

#[cfg(target_arch = "riscv64")]
core::arch::global_asm!(
    ".pushsection .text.hxlibc_signal_trampoline,\"ax\",@progbits",
    ".globl hxlibc_signal_trampoline",
    ".hidden hxlibc_signal_trampoline",
    "hxlibc_signal_trampoline:",
    "mv a0, sp",
    "addi t1, sp, {fp}",
    ".irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31",
    "fsd f\\n, (\\n * 8)(t1)",
    ".endr",
    "frcsr t0",
    "sd t0, 256(t1)",
    "call {dispatch}",
    "addi t1, sp, {fp}",
    ".irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31",
    "fld f\\n, (\\n * 8)(t1)",
    ".endr",
    "ld t0, 256(t1)",
    "fscsr t0",
    "2:",
    "ld a7, {number}(sp)",
    "ld a0, {endpoint}(sp)",
    "ld a1, {info}(sp)",
    "mv a2, sp",
    "li a6, 0",
    "ecall",
    "j 2b",
    ".popsection",
    fp = const offset_of!(Frame, fp),
    number = const offset_of!(Frame, call_number),
    endpoint = const offset_of!(Frame, endpoint),
    info = const offset_of!(Frame, info),
    dispatch = sym super::hxlibc_signal_dispatch,
);
