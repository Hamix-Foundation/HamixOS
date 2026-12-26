.set BLOCK_NORMAL, 0x0040000000000705
.set TCR_VALUE, 0x10b5103510
.set MAIR_VALUE, 0x44ff04
.set SCTLR_RES1, 0x30d00800

.pushsection .text.head, "ax"
.global _head
_head:
    b _start
    .long 0
    .quad 0
    .quad __image_size
    .quad 0xa
    .ascii "MHXPROT1"
    .quad 0
    .quad 0
    .ascii "ARM\x64"
    .long 0

.macro DROP_TO_EL1
    msr daifset, #0xf
    mrs x0, CurrentEL
    lsr x0, x0, #2
    cmp x0, #2
    b.ne 1f
    mov x0, #(1 << 31)
    msr hcr_el2, x0
    mov x0, #3
    msr cnthctl_el2, x0
    msr cntvoff_el2, xzr
    mov x0, #0x22ff
    msr cptr_el2, x0
    isb
    mrs x0, id_aa64pfr0_el1
    ubfx x0, x0, #32, #4
    cbz x0, 3f
    mov x0, #15
    msr s3_4_c1_c2_0, x0
3:
    msr hstr_el2, xzr
    adrp x0, hyp_host_vectors
    add x0, x0, :lo12:hyp_host_vectors
    msr vbar_el2, x0
    mrs x0, midr_el1
    msr vpidr_el2, x0
    mrs x0, mpidr_el1
    msr vmpidr_el2, x0
    msr vttbr_el2, xzr
    adrp x0, aarch64_boot_el2
    add x0, x0, :lo12:aarch64_boot_el2
    mov x1, #1
    str x1, [x0]
    dc civac, x0
    dsb sy
    ldr x0, =SCTLR_RES1
    msr sctlr_el1, x0
    mov x0, #0x3c5
    msr spsr_el2, x0
    adr x0, 1f
    msr elr_el2, x0
    eret
1:
    ldr x0, =SCTLR_RES1
    msr sctlr_el1, x0
    isb
.endm

.macro MMU_ON
    ldr x0, =MAIR_VALUE
    msr mair_el1, x0
    ldr x0, =TCR_VALUE
    mrs x1, id_aa64mmfr0_el1
    and x2, x1, #0xf0
    and x1, x1, #7
    bfi x0, x1, #32, #3
    cbnz x2, 8f
    bic x0, x0, #(1 << 36)
8:
    mrs x1, id_aa64mmfr0_el1
    ubfx x1, x1, #28, #4
    adrp x4, boot_l0_lo
    adrp x5, boot_l0_hi
    cmp x1, #1
    b.ne 9f
    bic x0, x0, #0x3f
    orr x0, x0, #12
    bic x0, x0, #(0x3f << 16)
    orr x0, x0, #(12 << 16)
    orr x0, x0, #(1 << 59)
    adrp x4, boot_lm1_lo
    adrp x5, boot_lm1_hi
9:
    msr tcr_el1, x0
    msr ttbr0_el1, x4
    msr ttbr1_el1, x5
    dsb ish
    tlbi vmalle1
    dsb ish
    isb
    mrs x0, sctlr_el1
    orr x0, x0, #(1 << 0)
    orr x0, x0, #(1 << 2)
    orr x0, x0, #(1 << 12)
    orr x0, x0, #(1 << 15)
    orr x0, x0, #(1 << 26)
    msr sctlr_el1, x0
    isb
    ic iallu
    dsb nsh
    isb
.endm

.macro EVICT_IMAGE
    adrp x0, _head
    adrp x1, __kernel_end
    mrs x2, ctr_el0
    ubfx x2, x2, #16, #4
    mov x3, #4
    lsl x2, x3, x2
2:
    dc civac, x0
    add x0, x0, x2
    cmp x0, x1
    b.lo 2b
    dsb sy
.endm

_start:
    mov x19, x0
    DROP_TO_EL1
    EVICT_IMAGE

    adrp x0, __bss_start
    add x0, x0, :lo12:__bss_start
    adrp x1, __bss_end
    add x1, x1, :lo12:__bss_end
2:
    cmp x0, x1
    b.hs 3f
    str xzr, [x0], #8
    b 2b
3:
    adrp x20, _head
    adrp x0, kernel_phys_base
    add x0, x0, :lo12:kernel_phys_base
    str x20, [x0]

    ldr x3, =BLOCK_NORMAL
    mrs x0, id_aa64mmfr0_el1
    ubfx x0, x0, #28, #4
    cmp x0, #1
    b.ne 1f
    bic x3, x3, #0x300
1:
    adrp x0, boot_lm1_lo
    adrp x1, boot_l0_lo
    orr x1, x1, #3
    str x1, [x0]
    adrp x0, boot_lm1_hi
    adrp x1, boot_l0_hi
    orr x1, x1, #3
    str x1, [x0, #(15 * 8)]

    adrp x0, boot_l2_kern
    mov x1, #0
4:
    lsl x2, x1, #21
    add x2, x2, x20
    orr x2, x2, x3
    str x2, [x0, x1, lsl #3]
    add x1, x1, #1
    cmp x1, #512
    b.lo 4b

    adrp x0, boot_l1_kern
    adrp x1, boot_l2_kern
    orr x1, x1, #3
    str x1, [x0, #(510 * 8)]

    adrp x0, boot_l0_hi
    adrp x1, boot_l1_kern
    orr x1, x1, #3
    str x1, [x0, #(511 * 8)]
    adrp x1, boot_l1_phys
    orr x1, x1, #3
    str x1, [x0]

    adrp x0, boot_l1_phys
    lsr x1, x20, #30
    lsl x2, x1, #30
    orr x2, x2, x3
    str x2, [x0, x1, lsl #3]
    cbz x19, 5f
    lsr x1, x19, #30
    lsl x2, x1, #30
    orr x2, x2, x3
    str x2, [x0, x1, lsl #3]
5:
    adrp x0, boot_l0_lo
    adrp x1, boot_l1_lo
    orr x1, x1, #3
    lsr x2, x20, #39
    str x1, [x0, x2, lsl #3]
    adrp x0, boot_l1_lo
    lsr x1, x20, #30
    lsl x2, x1, #30
    and x1, x1, #511
    orr x2, x2, x3
    str x2, [x0, x1, lsl #3]

    MMU_ON
    ldr x0, =high_entry
    br x0

.global aarch64_restart
aarch64_restart:
    mov x19, x0
    ldr x2, =high_entry
    br x2

high_entry:
    ldr x0, =boot_stack_top
    mov sp, x0
    mov x0, x19
    bl aarch64_boot
6:
    wfi
    b 6b

.global aarch64_secondary_entry
aarch64_secondary_entry:
    mov x19, x0
    DROP_TO_EL1
    MMU_ON
    ldr x0, =secondary_high
    br x0

secondary_high:
    ldr x0, =aarch64_ap_stack
    ldr x0, [x0]
    mov sp, x0
    mov x29, xzr
    mov x0, x19
    bl aarch64_secondary
7:
    wfi
    b 7b

.section .data
.balign 8
.global aarch64_boot_el2
aarch64_boot_el2:
    .quad 0
.global kernel_phys_base
kernel_phys_base:
    .quad 0
.global aarch64_ap_stack
aarch64_ap_stack:
    .quad 0

.section .bss.boot, "aw", %nobits
.balign 4096
boot_lm1_lo:
    .skip 4096
.global boot_lm1_hi
boot_lm1_hi:
    .skip 4096
boot_l0_lo:
    .skip 4096
boot_l1_lo:
    .skip 4096
.global boot_l0_hi
boot_l0_hi:
    .skip 4096
boot_l1_kern:
    .skip 4096
.global boot_l2_kern
boot_l2_kern:
    .skip 4096
boot_l1_phys:
    .skip 4096
.balign 16
.global boot_stack_bottom
boot_stack_bottom:
    .skip 65536
.global boot_stack_top
boot_stack_top:
.popsection
