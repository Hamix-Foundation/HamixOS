.macro SAVE_USER
    stp x0, x1, [sp, #16 * 0]
    stp x2, x3, [sp, #16 * 1]
    stp x4, x5, [sp, #16 * 2]
    stp x6, x7, [sp, #16 * 3]
    stp x8, x9, [sp, #16 * 4]
    stp x10, x11, [sp, #16 * 5]
    stp x12, x13, [sp, #16 * 6]
    stp x14, x15, [sp, #16 * 7]
    stp x16, x17, [sp, #16 * 8]
    stp x18, x19, [sp, #16 * 9]
    stp x20, x21, [sp, #16 * 10]
    stp x22, x23, [sp, #16 * 11]
    stp x24, x25, [sp, #16 * 12]
    stp x26, x27, [sp, #16 * 13]
    stp x28, x29, [sp, #16 * 14]
    mrs x0, sp_el0
    stp x30, x0, [sp, #16 * 15]
    mrs x0, elr_el1
    mrs x1, spsr_el1
    stp x0, x1, [sp, #16 * 16]
    mrs x0, tpidr_el0
    mrs x1, esr_el1
    stp x0, x1, [sp, #16 * 17]
    mrs x0, far_el1
    str x0, [sp, #16 * 18]
    mrs x0, tpidr_el1
    ldr x0, [x0]
    mov sp, x0
    mov x29, xzr
.endm

.macro EL0_HARDEN
    mrs x0, tpidr_el1
    ldr x1, [x0, #24]
    cbz x1, 8f
    mov w0, #0x8000
    movk w0, #0x8000, lsl #16
    cmp x1, #1
    b.ne 7f
    hvc #0
    b 8f
7:
    smc #0
8:
    mrs x0, tpidr_el1
    ldr x0, [x0, #16]
    cbz x0, 9f
6:
    b 5f
5:
    subs x0, x0, #1
    b.ne 6b
    dsb nsh
    isb
9:
.endm

.pushsection .text
.balign 2048
.global aarch64_vectors
aarch64_vectors:
    .balign 128
    b el1_fatal
    .balign 128
    b el1_fatal
    .balign 128
    b el1_fatal
    .balign 128
    b el1_fatal

    .balign 128
    b el1_sync
    .balign 128
    b el1_irq
    .balign 128
    b el1_fatal
    .balign 128
    b el1_fatal

    .balign 128
    b el0_sync
    .balign 128
    b el0_irq
    .balign 128
    b el0_irq
    .balign 128
    b el0_serror

    .balign 128
    b el0_serror
    .balign 128
    b el0_serror
    .balign 128
    b el0_serror
    .balign 128
    b el0_serror

.macro TRAMP_ENTRY target
    .balign 128
    msr tpidrro_el0, x30
    mrs x30, ttbr1_el1
    bic x30, x30, #0x1000
    bic x30, x30, #0x1000000000000
    msr ttbr1_el1, x30
    isb
    mrs x30, tpidrro_el0
    msr tpidrro_el0, xzr
    b \target
.endm

.section .entry.text, "ax"
.balign 2048
.global aarch64_tramp_vectors
aarch64_tramp_vectors:
    .balign 128
    b el1_fatal
    .balign 128
    b el1_fatal
    .balign 128
    b el1_fatal
    .balign 128
    b el1_fatal

    .balign 128
    b el1_sync
    .balign 128
    b el1_irq
    .balign 128
    b el1_fatal
    .balign 128
    b el1_fatal

    TRAMP_ENTRY el0_sync
    TRAMP_ENTRY el0_irq
    TRAMP_ENTRY el0_irq
    TRAMP_ENTRY el0_serror

    TRAMP_ENTRY el0_serror
    TRAMP_ENTRY el0_serror
    TRAMP_ENTRY el0_serror
    TRAMP_ENTRY el0_serror

.balign 128
.global aarch64_tramp_exit
aarch64_tramp_exit:
    msr far_el1, x30
    mrs x30, ttbr1_el1
    orr x30, x30, #0x1000
    orr x30, x30, #0x1000000000000
    msr ttbr1_el1, x30
    isb
    mrs x30, far_el1
    eret

.section .text
el0_sync:
    SAVE_USER
    EL0_HARDEN
    bl aarch64_user_sync
    brk #1

el0_irq:
    SAVE_USER
    EL0_HARDEN
    bl aarch64_user_irq
    brk #1

el0_serror:
    SAVE_USER
    EL0_HARDEN
    bl aarch64_user_serror
    brk #1

el1_irq:
    mrs x0, tpidr_el1
    ldr x0, [x0]
    mov sp, x0
    mov x29, xzr
    bl aarch64_kernel_irq
    brk #1

el1_sync:
    sub sp, sp, #(34 * 8)
    stp x0, x1, [sp, #16 * 0]
    stp x2, x3, [sp, #16 * 1]
    stp x4, x5, [sp, #16 * 2]
    stp x6, x7, [sp, #16 * 3]
    stp x8, x9, [sp, #16 * 4]
    stp x10, x11, [sp, #16 * 5]
    stp x12, x13, [sp, #16 * 6]
    stp x14, x15, [sp, #16 * 7]
    stp x16, x17, [sp, #16 * 8]
    stp x18, x19, [sp, #16 * 9]
    stp x20, x21, [sp, #16 * 10]
    stp x22, x23, [sp, #16 * 11]
    stp x24, x25, [sp, #16 * 12]
    stp x26, x27, [sp, #16 * 13]
    stp x28, x29, [sp, #16 * 14]
    add x0, sp, #(34 * 8)
    stp x30, x0, [sp, #16 * 15]
    mrs x0, elr_el1
    mrs x1, spsr_el1
    stp x0, x1, [sp, #16 * 16]
    mov x0, sp
    bl aarch64_kernel_sync
    ldp x0, x1, [sp, #16 * 16]
    msr elr_el1, x0
    msr spsr_el1, x1
    ldp x2, x3, [sp, #16 * 1]
    ldp x4, x5, [sp, #16 * 2]
    ldp x6, x7, [sp, #16 * 3]
    ldp x8, x9, [sp, #16 * 4]
    ldp x10, x11, [sp, #16 * 5]
    ldp x12, x13, [sp, #16 * 6]
    ldp x14, x15, [sp, #16 * 7]
    ldp x16, x17, [sp, #16 * 8]
    ldp x18, x19, [sp, #16 * 9]
    ldp x20, x21, [sp, #16 * 10]
    ldp x22, x23, [sp, #16 * 11]
    ldp x24, x25, [sp, #16 * 12]
    ldp x26, x27, [sp, #16 * 13]
    ldp x28, x29, [sp, #16 * 14]
    ldr x30, [sp, #16 * 15]
    ldp x0, x1, [sp, #16 * 0]
    add sp, sp, #(34 * 8)
    eret

el1_fatal:
    mrs x0, esr_el1
    mrs x1, elr_el1
    mrs x2, far_el1
    mov x3, xzr
    bl aarch64_kernel_fault
    brk #1

.macro RESTORE_USER
    mov sp, x0
    ldp x0, x1, [sp, #16 * 16]
    msr elr_el1, x0
    msr spsr_el1, x1
    ldr x0, [sp, #16 * 17]
    msr tpidr_el0, x0
    ldp x30, x0, [sp, #16 * 15]
    msr sp_el0, x0
    ldp x2, x3, [sp, #16 * 1]
    ldp x4, x5, [sp, #16 * 2]
    ldp x6, x7, [sp, #16 * 3]
    ldp x8, x9, [sp, #16 * 4]
    ldp x10, x11, [sp, #16 * 5]
    ldp x12, x13, [sp, #16 * 6]
    ldp x14, x15, [sp, #16 * 7]
    ldp x16, x17, [sp, #16 * 8]
    ldp x18, x19, [sp, #16 * 9]
    ldp x20, x21, [sp, #16 * 10]
    ldp x22, x23, [sp, #16 * 11]
    ldp x24, x25, [sp, #16 * 12]
    ldp x26, x27, [sp, #16 * 13]
    ldp x28, x29, [sp, #16 * 14]
    ldp x0, x1, [sp, #16 * 0]
.endm

.global aarch64_restore_user
aarch64_restore_user:
    RESTORE_USER
    eret

.global aarch64_restore_user_kpti
aarch64_restore_user_kpti:
    RESTORE_USER
    b aarch64_tramp_exit

.global aarch64_idle
aarch64_idle:
    mov sp, x0
    mov x29, xzr
    bl microhx_idle_run
    brk #0

.arch_extension fp
.arch_extension simd

.global aarch64_fpu_save
aarch64_fpu_save:
    stp q0, q1, [x0, #32 * 0]
    stp q2, q3, [x0, #32 * 1]
    stp q4, q5, [x0, #32 * 2]
    stp q6, q7, [x0, #32 * 3]
    stp q8, q9, [x0, #32 * 4]
    stp q10, q11, [x0, #32 * 5]
    stp q12, q13, [x0, #32 * 6]
    stp q14, q15, [x0, #32 * 7]
    stp q16, q17, [x0, #32 * 8]
    stp q18, q19, [x0, #32 * 9]
    stp q20, q21, [x0, #32 * 10]
    stp q22, q23, [x0, #32 * 11]
    stp q24, q25, [x0, #32 * 12]
    stp q26, q27, [x0, #32 * 13]
    stp q28, q29, [x0, #32 * 14]
    stp q30, q31, [x0, #32 * 15]
    mrs x1, fpsr
    mrs x2, fpcr
    str w1, [x0, #512]
    str w2, [x0, #516]
    ret

.global aarch64_fpu_restore
aarch64_fpu_restore:
    ldp q0, q1, [x0, #32 * 0]
    ldp q2, q3, [x0, #32 * 1]
    ldp q4, q5, [x0, #32 * 2]
    ldp q6, q7, [x0, #32 * 3]
    ldp q8, q9, [x0, #32 * 4]
    ldp q10, q11, [x0, #32 * 5]
    ldp q12, q13, [x0, #32 * 6]
    ldp q14, q15, [x0, #32 * 7]
    ldp q16, q17, [x0, #32 * 8]
    ldp q18, q19, [x0, #32 * 9]
    ldp q20, q21, [x0, #32 * 10]
    ldp q22, q23, [x0, #32 * 11]
    ldp q24, q25, [x0, #32 * 12]
    ldp q26, q27, [x0, #32 * 13]
    ldp q28, q29, [x0, #32 * 14]
    ldp q30, q31, [x0, #32 * 15]
    ldr w1, [x0, #512]
    ldr w2, [x0, #516]
    msr fpsr, x1
    msr fpcr, x2
    ret

.arch_extension sve

.global aarch64_sve_vl
aarch64_sve_vl:
    rdvl x0, #1
    ret

.global aarch64_sve_save
aarch64_sve_save:
.irp n, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    str z\n, [x0, #\n, mul vl]
.endr
    addvl x1, x0, #16
    addvl x1, x1, #16
.irp n, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
    str p\n, [x1, #\n, mul vl]
.endr
    rdffr p0.b
    str p0, [x1, #16, mul vl]
    ldr p0, [x1, #0, mul vl]
    ret

.global aarch64_sve_restore
aarch64_sve_restore:
    addvl x1, x0, #16
    addvl x1, x1, #16
    ldr p0, [x1, #16, mul vl]
    wrffr p0.b
.irp n, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
    ldr p\n, [x1, #\n, mul vl]
.endr
.irp n, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    ldr z\n, [x0, #\n, mul vl]
.endr
    ret

.global aarch64_sve_zero_predicates
aarch64_sve_zero_predicates:
.irp n, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
    pfalse p\n\().b
.endr
    setffr
    ret
.popsection
