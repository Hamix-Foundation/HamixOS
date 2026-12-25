.set HYP_RUN, 0x4d480001
.set HYP_SYSREGS, 27
.set HYP_G_X, 0
.set HYP_G_SP, 248
.set HYP_G_PC, 256
.set HYP_G_PSTATE, 264
.set HYP_G_SYS, 272
.set HYP_H_SYS, 488
.set HYP_H_X, 704
.set HYP_H_SP, 816
.set HYP_H_ELR, 824
.set HYP_H_SPSR, 832
.set HYP_VTTBR, 840
.set HYP_VTCR, 848
.set HYP_HCR, 856
.set HYP_FLUSH, 864
.set HYP_ESR, 872
.set HYP_FAR, 880
.set HYP_HPFAR, 888
.set HYP_KIND, 896

.pushsection .text.hyp, "ax"
.balign 2048
.global hyp_host_vectors
hyp_host_vectors:
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b hyp_host_call
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .

.balign 2048
hyp_guest_vectors:
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    stp x0, x1, [sp, #-16]!
    mov x0, #1
    b hyp_guest_exit
.balign 128
    stp x0, x1, [sp, #-16]!
    mov x0, #2
    b hyp_guest_exit
.balign 128
    stp x0, x1, [sp, #-16]!
    mov x0, #3
    b hyp_guest_exit
.balign 128
    stp x0, x1, [sp, #-16]!
    mov x0, #4
    b hyp_guest_exit
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .
.balign 128
    b .

hyp_host_call:
    movz x2, #0x0001
    movk x2, #0x4d48, lsl #16
    cmp x0, x2
    b.eq hyp_run
    smc #0
    eret

hyp_run:
    add x2, x1, #4096
    mov sp, x2
    msr tpidr_el2, x1
    add x3, x1, #HYP_H_X
    stp x18, x19, [x3, #0]
    stp x20, x21, [x3, #16]
    stp x22, x23, [x3, #32]
    stp x24, x25, [x3, #48]
    stp x26, x27, [x3, #64]
    stp x28, x29, [x3, #80]
    str x30, [x3, #96]
    mrs x2, sp_el1
    str x2, [x1, #816]
    mrs x2, elr_el2
    str x2, [x1, #824]
    mrs x2, spsr_el2
    str x2, [x1, #832]
    mrs x2, sctlr_el1
    str x2, [x1, #488]
    mrs x2, ttbr0_el1
    str x2, [x1, #496]
    mrs x2, ttbr1_el1
    str x2, [x1, #504]
    mrs x2, tcr_el1
    str x2, [x1, #512]
    mrs x2, mair_el1
    str x2, [x1, #520]
    mrs x2, amair_el1
    str x2, [x1, #528]
    mrs x2, vbar_el1
    str x2, [x1, #536]
    mrs x2, contextidr_el1
    str x2, [x1, #544]
    mrs x2, cpacr_el1
    str x2, [x1, #552]
    mrs x2, elr_el1
    str x2, [x1, #560]
    mrs x2, spsr_el1
    str x2, [x1, #568]
    mrs x2, esr_el1
    str x2, [x1, #576]
    mrs x2, far_el1
    str x2, [x1, #584]
    mrs x2, afsr0_el1
    str x2, [x1, #592]
    mrs x2, afsr1_el1
    str x2, [x1, #600]
    mrs x2, tpidr_el1
    str x2, [x1, #608]
    mrs x2, tpidr_el0
    str x2, [x1, #616]
    mrs x2, tpidrro_el0
    str x2, [x1, #624]
    mrs x2, sp_el0
    str x2, [x1, #632]
    mrs x2, par_el1
    str x2, [x1, #640]
    mrs x2, cntkctl_el1
    str x2, [x1, #648]
    mrs x2, cntv_ctl_el0
    str x2, [x1, #656]
    mrs x2, cntv_cval_el0
    str x2, [x1, #664]
    mrs x2, cntp_ctl_el0
    str x2, [x1, #672]
    mrs x2, cntp_cval_el0
    str x2, [x1, #680]
    mrs x2, mdscr_el1
    str x2, [x1, #688]
    mrs x2, csselr_el1
    str x2, [x1, #696]
    mrs x2, cntv_ctl_el0
    tbz x2, #0, 1f
    tbnz x2, #1, 1f
    mrs x3, cntv_cval_el0
    msr cnthp_cval_el2, x3
    mov x3, #1
    msr cnthp_ctl_el2, x3
1:
    ldr x2, [x1, #272]
    msr sctlr_el1, x2
    ldr x2, [x1, #280]
    msr ttbr0_el1, x2
    ldr x2, [x1, #288]
    msr ttbr1_el1, x2
    ldr x2, [x1, #296]
    msr tcr_el1, x2
    ldr x2, [x1, #304]
    msr mair_el1, x2
    ldr x2, [x1, #312]
    msr amair_el1, x2
    ldr x2, [x1, #320]
    msr vbar_el1, x2
    ldr x2, [x1, #328]
    msr contextidr_el1, x2
    ldr x2, [x1, #336]
    msr cpacr_el1, x2
    ldr x2, [x1, #344]
    msr elr_el1, x2
    ldr x2, [x1, #352]
    msr spsr_el1, x2
    ldr x2, [x1, #360]
    msr esr_el1, x2
    ldr x2, [x1, #368]
    msr far_el1, x2
    ldr x2, [x1, #376]
    msr afsr0_el1, x2
    ldr x2, [x1, #384]
    msr afsr1_el1, x2
    ldr x2, [x1, #392]
    msr tpidr_el1, x2
    ldr x2, [x1, #400]
    msr tpidr_el0, x2
    ldr x2, [x1, #408]
    msr tpidrro_el0, x2
    ldr x2, [x1, #416]
    msr sp_el0, x2
    ldr x2, [x1, #424]
    msr par_el1, x2
    ldr x2, [x1, #432]
    msr cntkctl_el1, x2
    ldr x2, [x1, #440]
    msr cntv_ctl_el0, x2
    ldr x2, [x1, #448]
    msr cntv_cval_el0, x2
    ldr x2, [x1, #456]
    msr cntp_ctl_el0, x2
    ldr x2, [x1, #464]
    msr cntp_cval_el0, x2
    ldr x2, [x1, #472]
    msr mdscr_el1, x2
    ldr x2, [x1, #480]
    msr csselr_el1, x2
    ldr x2, [x1, #848]
    msr vtcr_el2, x2
    ldr x2, [x1, #840]
    msr vttbr_el2, x2
    isb
    ldr x2, [x1, #864]
    cbz x2, 2f
    tlbi vmalls12e1
    ic iallu
    dsb nsh
    isb
2:
    ldr x2, [x1, #856]
    msr hcr_el2, x2
    mrs x2, cptr_el2
    orr x2, x2, #(1 << 10)
    msr cptr_el2, x2
    ldr x2, [x1, #248]
    msr sp_el1, x2
    ldr x2, [x1, #256]
    msr elr_el2, x2
    ldr x2, [x1, #264]
    msr spsr_el2, x2
    adr x2, hyp_guest_vectors
    msr vbar_el2, x2
    isb
    ldp x2, x3, [x1, #16]
    ldp x4, x5, [x1, #32]
    ldp x6, x7, [x1, #48]
    ldp x8, x9, [x1, #64]
    ldp x10, x11, [x1, #80]
    ldp x12, x13, [x1, #96]
    ldp x14, x15, [x1, #112]
    ldp x16, x17, [x1, #128]
    ldp x18, x19, [x1, #144]
    ldp x20, x21, [x1, #160]
    ldp x22, x23, [x1, #176]
    ldp x24, x25, [x1, #192]
    ldp x26, x27, [x1, #208]
    ldp x28, x29, [x1, #224]
    ldr x30, [x1, #240]
    ldp x0, x1, [x1, #0]
    eret

hyp_guest_exit:
    mrs x1, tpidr_el2
    str x0, [x1, #896]
    stp x2, x3, [x1, #16]
    stp x4, x5, [x1, #32]
    stp x6, x7, [x1, #48]
    stp x8, x9, [x1, #64]
    stp x10, x11, [x1, #80]
    stp x12, x13, [x1, #96]
    stp x14, x15, [x1, #112]
    stp x16, x17, [x1, #128]
    stp x18, x19, [x1, #144]
    stp x20, x21, [x1, #160]
    stp x22, x23, [x1, #176]
    stp x24, x25, [x1, #192]
    stp x26, x27, [x1, #208]
    stp x28, x29, [x1, #224]
    str x30, [x1, #240]
    ldp x2, x3, [sp], #16
    stp x2, x3, [x1, #0]
    mrs x2, esr_el2
    str x2, [x1, #872]
    mrs x2, far_el2
    str x2, [x1, #880]
    mrs x2, hpfar_el2
    str x2, [x1, #888]
    mrs x2, elr_el2
    str x2, [x1, #256]
    mrs x2, spsr_el2
    str x2, [x1, #264]
    mrs x2, sp_el1
    str x2, [x1, #248]
    mrs x2, sctlr_el1
    str x2, [x1, #272]
    mrs x2, ttbr0_el1
    str x2, [x1, #280]
    mrs x2, ttbr1_el1
    str x2, [x1, #288]
    mrs x2, tcr_el1
    str x2, [x1, #296]
    mrs x2, mair_el1
    str x2, [x1, #304]
    mrs x2, amair_el1
    str x2, [x1, #312]
    mrs x2, vbar_el1
    str x2, [x1, #320]
    mrs x2, contextidr_el1
    str x2, [x1, #328]
    mrs x2, cpacr_el1
    str x2, [x1, #336]
    mrs x2, elr_el1
    str x2, [x1, #344]
    mrs x2, spsr_el1
    str x2, [x1, #352]
    mrs x2, esr_el1
    str x2, [x1, #360]
    mrs x2, far_el1
    str x2, [x1, #368]
    mrs x2, afsr0_el1
    str x2, [x1, #376]
    mrs x2, afsr1_el1
    str x2, [x1, #384]
    mrs x2, tpidr_el1
    str x2, [x1, #392]
    mrs x2, tpidr_el0
    str x2, [x1, #400]
    mrs x2, tpidrro_el0
    str x2, [x1, #408]
    mrs x2, sp_el0
    str x2, [x1, #416]
    mrs x2, par_el1
    str x2, [x1, #424]
    mrs x2, cntkctl_el1
    str x2, [x1, #432]
    mrs x2, cntv_ctl_el0
    str x2, [x1, #440]
    mrs x2, cntv_cval_el0
    str x2, [x1, #448]
    mrs x2, cntp_ctl_el0
    str x2, [x1, #456]
    mrs x2, cntp_cval_el0
    str x2, [x1, #464]
    mrs x2, mdscr_el1
    str x2, [x1, #472]
    mrs x2, csselr_el1
    str x2, [x1, #480]
    ldr x2, [x1, #488]
    msr sctlr_el1, x2
    ldr x2, [x1, #496]
    msr ttbr0_el1, x2
    ldr x2, [x1, #504]
    msr ttbr1_el1, x2
    ldr x2, [x1, #512]
    msr tcr_el1, x2
    ldr x2, [x1, #520]
    msr mair_el1, x2
    ldr x2, [x1, #528]
    msr amair_el1, x2
    ldr x2, [x1, #536]
    msr vbar_el1, x2
    ldr x2, [x1, #544]
    msr contextidr_el1, x2
    ldr x2, [x1, #552]
    msr cpacr_el1, x2
    ldr x2, [x1, #560]
    msr elr_el1, x2
    ldr x2, [x1, #568]
    msr spsr_el1, x2
    ldr x2, [x1, #576]
    msr esr_el1, x2
    ldr x2, [x1, #584]
    msr far_el1, x2
    ldr x2, [x1, #592]
    msr afsr0_el1, x2
    ldr x2, [x1, #600]
    msr afsr1_el1, x2
    ldr x2, [x1, #608]
    msr tpidr_el1, x2
    ldr x2, [x1, #616]
    msr tpidr_el0, x2
    ldr x2, [x1, #624]
    msr tpidrro_el0, x2
    ldr x2, [x1, #632]
    msr sp_el0, x2
    ldr x2, [x1, #640]
    msr par_el1, x2
    ldr x2, [x1, #648]
    msr cntkctl_el1, x2
    ldr x2, [x1, #656]
    msr cntv_ctl_el0, x2
    ldr x2, [x1, #664]
    msr cntv_cval_el0, x2
    ldr x2, [x1, #672]
    msr cntp_ctl_el0, x2
    ldr x2, [x1, #680]
    msr cntp_cval_el0, x2
    ldr x2, [x1, #688]
    msr mdscr_el1, x2
    ldr x2, [x1, #696]
    msr csselr_el1, x2
    msr cnthp_ctl_el2, xzr
    mov x2, #(1 << 31)
    msr hcr_el2, x2
    msr vttbr_el2, xzr
    mrs x2, cptr_el2
    bic x2, x2, #(1 << 10)
    msr cptr_el2, x2
    adr x2, hyp_host_vectors
    msr vbar_el2, x2
    msr tpidr_el2, xzr
    ldr x2, [x1, #816]
    msr sp_el1, x2
    ldr x2, [x1, #824]
    msr elr_el2, x2
    ldr x2, [x1, #832]
    msr spsr_el2, x2
    add x3, x1, #HYP_H_X
    ldp x18, x19, [x3, #0]
    ldp x20, x21, [x3, #16]
    ldp x22, x23, [x3, #32]
    ldp x24, x25, [x3, #48]
    ldp x26, x27, [x3, #64]
    ldp x28, x29, [x3, #80]
    ldr x30, [x3, #96]
    mov x0, xzr
    isb
    eret
.popsection
