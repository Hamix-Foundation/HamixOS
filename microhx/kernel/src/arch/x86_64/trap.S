.set CTX_SS_OFFSET, 23 * 8

.macro PUSH_GPRS
    push %rax
    push %rbx
    push %rcx
    push %rdx
    push %rsi
    push %rdi
    push %rbp
    push %r8
    push %r9
    push %r10
    push %r11
    push %r12
    push %r13
    push %r14
    push %r15
.endm

.set PERCPU_CTX_END, 0
.set PERCPU_KSTACK, 8
.set PERCPU_SCRATCH, 16
.set PERCPU_KERNEL_CR3, 32
.set PERCPU_USER_CR3, 40
.set PERCPU_TRAMP_TOP, 48
.set PERCPU_EXIT_CR3, 56
.set PERCPU_MITIGATE, 64
.set PERCPU_SPEC_KERNEL, 72
.set PERCPU_SPEC_USER, 80
.set CTX_WORDS, 22
.set MSR_SPEC_CTRL, 0x48

.macro SPEC_CTRL_WRITE field
    testb $1, %gs:PERCPU_MITIGATE
    jz 9f
    mov $MSR_SPEC_CTRL, %ecx
    mov %gs:\field, %eax
    xor %edx, %edx
    wrmsr
9:
    lfence
.endm

.macro CLOSE_USER_ACCESS
    testb $4, %gs:PERCPU_MITIGATE
    jz 9f
    clac
9:
.endm

.macro CLEAR_BUFFERS
    testb $2, %gs:PERCPU_MITIGATE
    jz 9f
    verw x86_64_verw_sel(%rip)
9:
.endm

.macro KPTI_EXIT
    mov %gs:PERCPU_TRAMP_TOP, %rsp
    sub $(CTX_WORDS * 8), %rsp
    mov %rdi, %rsi
    mov %rsp, %rdi
    mov $CTX_WORDS, %ecx
    rep movsq
    mov %gs:PERCPU_EXIT_CR3, %rax
    mov %rax, %cr3
.endm

.pushsection .entry.text, "ax"
.balign 16
.global x86_64_vector_base
x86_64_vector_base:
.set vec, 0
.rept 256
    .balign 16
    .if (vec == 8) || ((vec >= 10) && (vec <= 14)) || (vec == 17) || (vec == 21) || (vec == 29) || (vec == 30)
    .else
    push $0
    .endif
    push $vec
    jmp trap_common
    .set vec, vec + 1
.endr

trap_common:
    testb $3, 24(%rsp)
    jz 1f
    swapgs
    lfence
    cmpq $0, %gs:PERCPU_KERNEL_CR3
    jne 2f
    PUSH_GPRS
    SPEC_CTRL_WRITE PERCPU_SPEC_KERNEL
    mov %gs:PERCPU_KSTACK, %rsp
    cld
    CLOSE_USER_ACCESS
    call x86_64_user_trap
    ud2
2:
    mov %rax, %gs:PERCPU_SCRATCH
    mov %gs:PERCPU_KERNEL_CR3, %rax
    mov %rax, %cr3
    mov %rsp, %rax
    mov %gs:PERCPU_CTX_END, %rsp
    pushq 48(%rax)
    pushq 40(%rax)
    pushq 32(%rax)
    pushq 24(%rax)
    pushq 16(%rax)
    pushq 8(%rax)
    pushq 0(%rax)
    mov %gs:PERCPU_SCRATCH, %rax
    PUSH_GPRS
    SPEC_CTRL_WRITE PERCPU_SPEC_KERNEL
    mov %gs:PERCPU_KSTACK, %rsp
    cld
    CLOSE_USER_ACCESS
    call x86_64_user_trap
    ud2
1:
    lfence
    PUSH_GPRS
    mov %rsp, %rdi
    cld
    call x86_64_kernel_trap
    pop %r15
    pop %r14
    pop %r13
    pop %r12
    pop %r11
    pop %r10
    pop %r9
    pop %r8
    pop %rbp
    pop %rdi
    pop %rsi
    pop %rdx
    pop %rcx
    pop %rbx
    pop %rax
    add $16, %rsp
    iretq

.global x86_64_syscall_entry
x86_64_syscall_entry:
    swapgs
    mov %rsp, %gs:PERCPU_SCRATCH
    mov %gs:PERCPU_KERNEL_CR3, %rsp
    test %rsp, %rsp
    jz 1f
    mov %rsp, %cr3
1:
    mov %gs:PERCPU_CTX_END, %rsp
    push $0x1b
    push %gs:PERCPU_SCRATCH
    push %r11
    push $0x23
    push %rcx
    push $0
    push $0x100
    PUSH_GPRS
    SPEC_CTRL_WRITE PERCPU_SPEC_KERNEL
    mov %gs:PERCPU_KSTACK, %rsp
    cld
    call x86_64_syscall
    ud2

.global x86_64_restore_user
x86_64_restore_user:
    SPEC_CTRL_WRITE PERCPU_SPEC_USER
    cmpq $0, %gs:PERCPU_KERNEL_CR3
    je 1f
    KPTI_EXIT
    jmp 2f
1:
    mov %rdi, %rsp
2:
    pop %r15
    pop %r14
    pop %r13
    pop %r12
    pop %r11
    pop %r10
    pop %r9
    pop %r8
    pop %rbp
    pop %rdi
    pop %rsi
    pop %rdx
    pop %rcx
    pop %rbx
    pop %rax
    add $16, %rsp
    CLEAR_BUFFERS
    swapgs
    iretq

.global x86_64_sysret_user
x86_64_sysret_user:
    mov $0x10, %eax
    mov %eax, %ss
    SPEC_CTRL_WRITE PERCPU_SPEC_USER
    cmpq $0, %gs:PERCPU_KERNEL_CR3
    je 1f
    KPTI_EXIT
    jmp 2f
1:
    mov %rdi, %rsp
2:
    pop %r15
    pop %r14
    pop %r13
    pop %r12
    pop %r11
    pop %r10
    pop %r9
    pop %r8
    pop %rbp
    pop %rdi
    pop %rsi
    pop %rdx
    pop %rcx
    pop %rbx
    pop %rax
    CLEAR_BUFFERS
    swapgs
    mov 40(%rsp), %rsp
    sysretq

.global x86_64_idle
x86_64_idle:
    mov %rdi, %rsp
    xor %ebp, %ebp
    call microhx_idle_run
    ud2
.popsection
